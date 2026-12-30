//! O serviço `oie` (T-827; ADR 0084): o motor de [`oied`] atrás de
//! `optimus.ai.Infer@1` e de `optimus.ai.Embed@1` (T-828), sobre os pesos que
//! o `modeld` entrega em páginas grandes. Cada modelo é pedido no primeiro
//! uso: um `oie` que volta mapeia o mesmo objeto, sem ler o disco.
//!
//! O laço atende no máximo uma mensagem e passa um token, alternando os dois
//! endpoints, então `cancelar` vale em até dois tokens. Um vetor é calculado
//! inteiro antes de a geração seguir.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;

use oai::anel;
use oai::cliente::{ModelCliente, ModelInfo};
use oai::servidor::{
    AiError, Contexto, Embed, Entrada, Infer, Papel, despacha_embed, despacha_infer,
};
use oie::{Crew, Decoder, EmbedModel, Kernels, Model, Park, Workers};
use oied::{CONTEXTO_MAX, Codificador, EMBED_TEXTO, Memoria, Modelo, Motor, Saida, Texto, gira};
use ostd::ipc;
use ostd::kabi::vm::WRITE;
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType};
use ostd::ring::Producer;
use ostd::rt::Start;
use ostd::svc::{Session, SvcError};
use ostd::sync::{Condvar, Mutex};
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

/// Onde os pesos do decodificador e os do codificador ficam mapeados.
const PESOS_VA: u64 = 0x40_0000_0000;
const EMBED_VA: u64 = 0x48_0000_0000;
/// Onde mapear os anéis, um por sessão.
const ANEL_VA: u64 = 0x30_0000_0000;
const PASSO_VA: u64 = 0x10_0000;
/// Onde mapear o objeto de um cliente (gramática ou texto) enquanto é
/// copiado.
const COPIA_VA: u64 = 0x31_0000_0000;
/// Maior gramática (ADR 0084, item 11).
const GRAMATICA: u32 = 64 * 1024;
/// Onde mapear os caches KV, um a cada GiB.
const CACHE_VA: u64 = 0x50_0000_0000;
const CACHE_PASSO: u64 = 1 << 30;
/// Página grande (ADR 0082).
const PAGINA_GRANDE: u64 = 2 << 20;
/// Prioridade da IA em primeiro plano (ADR 0081, item 9).
const PRIORIDADE: u8 = 100;
/// Quanto dormir num endpoint antes de olhar o outro: não há espera em dois.
const RONDA_NS: u64 = 10_000_000;
/// Threads de cálculo, contando a principal (ADR 0084, item 3).
const THREADS: usize = 4;
/// Quanto esperar o `modeld` subir.
const ESPERA_NS: u64 = 30_000_000_000;
const CHAMADA_NS: u64 = 200_000_000;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

/// Os caches ocupados, um bit por faixa de endereços.
static FAIXAS: AtomicU32 = AtomicU32::new(0);

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// A espera das threads de cálculo.
#[derive(Default)]
struct Espera {
    trava: Mutex<()>,
    sinal: Condvar,
}

impl Park for Espera {
    fn wait(&self, word: &AtomicU32, seen: u32) {
        if gira(word, seen, ostd::time::now_ns) {
            return;
        }
        let mut guarda = self.trava.lock();
        while word.load(Ordering::Acquire) == seen {
            guarda = self.sinal.wait(guarda);
        }
    }

    fn wake(&self, _: &AtomicU32) {
        // Quem ia dormir já está no `wait` quando a trava solta.
        drop(self.trava.lock());
        self.sinal.notify_all();
    }
}

type Equipe = &'static Crew<Espera>;

/// O anel de uma sessão e as capabilities que ele usa.
struct Anel {
    producer: Producer,
    caps: [Handle; 2],
}

impl Saida for Anel {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.producer.push(kind, carga).is_ok()
    }

    fn cabe(&mut self, len: usize) -> bool {
        self.producer.fits(len)
    }
}

impl Drop for Anel {
    fn drop(&mut self) {
        for c in self.caps {
            let _ = ostd::cap::delete(c);
        }
    }
}

/// O cache KV de uma sessão, em páginas grandes.
struct Area {
    mapa: Option<Mapping>,
    objeto: Handle,
    faixa: u32,
}

impl AsRef<[u8]> for Area {
    fn as_ref(&self) -> &[u8] {
        self.mapa.as_ref().map_or(&[], Mapping::bytes)
    }
}

impl AsMut<[u8]> for Area {
    fn as_mut(&mut self) -> &mut [u8] {
        let bytes = self.mapa.as_mut().and_then(Mapping::bytes_mut);
        bytes.unwrap_or(&mut [])
    }
}

impl Drop for Area {
    fn drop(&mut self) {
        self.mapa = None;
        let _ = ostd::cap::delete(self.objeto);
        FAIXAS.fetch_and(!(1 << self.faixa), Ordering::Relaxed);
    }
}

/// A cota de páginas grandes.
struct Paginas(Handle);

impl Memoria for Paginas {
    type Cache = Area;

    fn cache(&mut self, bytes: usize) -> Option<Area> {
        let bytes = u64::try_from(bytes).ok()?;
        let bytes = bytes.checked_next_multiple_of(PAGINA_GRANDE)?;
        let faixa = FAIXAS.load(Ordering::Relaxed).trailing_ones();
        if faixa >= 32 || bytes > CACHE_PASSO {
            return None;
        }
        let objeto = ostd::cap::create(self.0, ObjectType::MemoryObject, bytes).ok()?;
        let va = CACHE_VA + u64::from(faixa) * CACHE_PASSO;
        let Ok(mapa) = Mapping::new(SELF, objeto, va, bytes, WRITE) else {
            let _ = ostd::cap::delete(objeto);
            return None;
        };
        FAIXAS.fetch_or(1 << faixa, Ordering::Relaxed);
        // O `cargo xtask bench-ai` (T-866) soma as páginas grandes em uso.
        ostd::debug::print_fmt(format_args!("oie: cache {} KiB", bytes >> 10));
        Some(Area {
            mapa: Some(mapa),
            objeto,
            faixa,
        })
    }
}

type Motor1 = Motor<'static, Equipe, Area, Anel>;

struct Servico {
    s: Session,
    paginas: Option<Paginas>,
    equipe: Equipe,
    motor: Option<Motor1>,
    codificador: Option<Codificador<'static, Equipe>>,
    /// O vetor da última resposta do `embed`.
    vetor: Vec<u8>,
    /// O pedido em curso ficou com as capabilities recebidas.
    ficou: bool,
}

fn handle(c: u64) -> Result<Handle, AiError> {
    u32::try_from(c)
        .map(Handle::from_raw)
        .map_err(|_| AiError::BadRequest)
}

/// O endpoint do `modeld`, esperando ele partir.
fn modeld(s: &mut Session) -> Option<Handle> {
    let iid = hash(b"optimus.ai.Model@1");
    let ate = ostd::time::now_ns().saturating_add(ESPERA_NS);
    while ostd::time::now_ns() < ate {
        let prazo = ostd::time::now_ns().saturating_add(CHAMADA_NS);
        match s.connect_svc_until(iid, 0, prazo) {
            Ok(Ok(h)) => return Some(h),
            Ok(Err(SvcError::NotInManifest)) => return None,
            Err(Error::TimedOut) | Ok(Err(_)) => {}
            Err(_) => return None,
        }
        ostd::time::sleep(Duration::from_millis(10));
    }
    None
}

/// Mapeia os pesos em `va` e apaga o handle: o mapeamento vive até o
/// processo acabar.
fn mapeia(info: ModelInfo, objeto: Handle, va: u64) -> Result<&'static [u8], &'static str> {
    let mapa = Mapping::new(SELF, objeto, va, info.objeto, 0);
    let _ = ostd::cap::delete(objeto);
    let mapa: &'static Mapping = Box::leak(Box::new(mapa.map_err(|_| "pesos não mapeados")?));
    let len = usize::try_from(info.gguf).map_err(|_| "tamanho")?;
    mapa.bytes().get(..len).ok_or("tamanho")
}

/// Pede os pesos ao `modeld` e monta o motor sobre eles.
fn carrega(s: &mut Session, equipe: Equipe) -> Result<Motor1, &'static str> {
    let ep = modeld(s).ok_or("sem o modeld")?;
    let cliente = ModelCliente::new(ep);
    let info = cliente.info(&mut s.buffer);
    let info = info.ok().and_then(Result::ok).ok_or("sem modelo")?;
    let nome = cliente.nome(&mut s.buffer);
    let nome = nome.ok().and_then(Result::ok).ok_or("sem nome")?;
    let nome = core::str::from_utf8(nome.as_slice()).map_err(|_| "nome inválido")?;
    let objeto = cliente.obter(&mut s.buffer);
    let objeto = objeto.ok().and_then(Result::ok).ok_or("sem os pesos")?;
    let _ = ostd::cap::delete(ep);
    let bytes = mapeia(info, objeto, PESOS_VA)?;
    let gguf = ogguf::Gguf::parse(bytes).map_err(|_| "GGUF recusado")?;
    let model = Model::load(&gguf).map_err(|_| "modelo recusado")?;
    let model = Box::leak(Box::new(model));
    let modelo = Modelo::new(nome, &gguf).map_err(|_| "tokenizador recusado")?;
    let modelo = Box::leak(Box::new(modelo));
    let decoder = Decoder::new(model, Kernels::detect(), equipe, CONTEXTO_MAX);
    ostd::debug::print_fmt(format_args!("oie: modelo {nome} mapeado"));
    Ok(Motor::new(model, modelo, decoder))
}

/// O mesmo para o codificador de embeddings.
fn carrega_codificador(
    s: &mut Session,
    equipe: Equipe,
) -> Result<Codificador<'static, Equipe>, &'static str> {
    let ep = modeld(s).ok_or("sem o modeld")?;
    let cliente = ModelCliente::new(ep);
    let info = cliente.info_embed(&mut s.buffer);
    let info = info.ok().and_then(Result::ok).ok_or("sem codificador")?;
    let objeto = cliente.obter_embed(&mut s.buffer);
    let objeto = objeto.ok().and_then(Result::ok).ok_or("sem os pesos")?;
    let _ = ostd::cap::delete(ep);
    let bytes = mapeia(info, objeto, EMBED_VA)?;
    let gguf = ogguf::Gguf::parse(bytes).map_err(|_| "GGUF recusado")?;
    let model = EmbedModel::load(&gguf).map_err(|_| "codificador recusado")?;
    let model = Box::leak(Box::new(model));
    let texto = Texto::new(&gguf).map_err(|_| "tokenizador recusado")?;
    let codificador = Codificador::new(model, texto, Kernels::detect(), equipe);
    let codificador = codificador.ok_or("vetor grande demais")?;
    ostd::debug::print("oie: codificador mapeado");
    Ok(codificador)
}

/// Os kernels deixam dados nos registradores de cada thread (ADR 0084, item
/// 3).
fn limpa(equipe: Equipe) {
    let mut todas = [(); THREADS];
    let n = equipe.count().min(todas.len());
    equipe.each(&mut todas[..n], |()| ostd::arch::simd_reset());
}

impl Servico {
    fn motor(&mut self) -> Result<&mut Motor1, AiError> {
        if self.motor.is_none() {
            match carrega(&mut self.s, self.equipe) {
                Ok(m) => self.motor = Some(m),
                Err(e) => ostd::debug::print_fmt(format_args!("oie: {e}")),
            }
        }
        self.motor.as_mut().ok_or(AiError::Unavailable)
    }

    /// O motor de quem já abriu uma sessão.
    fn aberto(&mut self) -> Result<&mut Motor1, AiError> {
        self.motor.as_mut().ok_or(AiError::NoSession)
    }
}

/// Copia `len` bytes (mais que zero) de um objeto que o cliente ainda pode
/// escrever: leituras voláteis, e o resto trabalha sobre a cópia.
fn copia(objeto: Handle, len: u32) -> Option<Vec<u8>> {
    let paginas = u64::from(len).next_multiple_of(4096);
    let mapa = Mapping::new(SELF, objeto, COPIA_VA, paginas, 0).ok()?;
    (0..usize::try_from(len).ok()?)
        .map(|i| mapa.read8(i))
        .collect()
}

impl Infer for Servico {
    fn abrir(&mut self, ctx: &Contexto, modelo: &str, contexto: u32) -> Result<u32, AiError> {
        self.motor()?;
        let (Some(motor), Some(paginas)) = (self.motor.as_mut(), self.paginas.as_mut()) else {
            return Err(AiError::Limit);
        };
        let s = &mut self.s;
        motor.abrir(ctx.badge, modelo, contexto, paginas, |id| {
            let prazo = ostd::time::now_ns().saturating_add(CHAMADA_NS);
            s.instance_until(id, prazo).ok()
        })
    }

    fn anexar(&mut self, ctx: &Contexto, sessao: u32, obj: u64, sinal: u64) -> Result<(), AiError> {
        let motor = self.aberto()?;
        let vaga = motor.vaga(ctx.badge, sessao)?;
        let caps = [handle(obj)?, handle(sinal)?];
        // O anel velho sai antes: o novo vai no mesmo endereço.
        drop(motor.desanexar(ctx.badge, sessao)?);
        let va = ANEL_VA + vaga as u64 * PASSO_VA;
        let producer = Producer::open(caps[0], va, anel::BYTES, caps[1], anel::SINAL)
            .map_err(|_| AiError::BadRequest)?;
        motor.anexar(ctx.badge, sessao, Anel { producer, caps })?;
        self.ficou = true;
        Ok(())
    }

    fn acrescentar(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        self.aberto()?
            .acrescentar(ctx.badge, sessao, papel, fim, texto)
    }

    fn gramatica(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        texto: u64,
        len: u32,
    ) -> Result<(), AiError> {
        let motor = self.aberto()?;
        if len == 0 {
            return motor.gramatica(ctx.badge, sessao, None);
        }
        // A sessão é conferida antes de tocar no objeto do cliente.
        motor.vaga(ctx.badge, sessao)?;
        if len > GRAMATICA {
            return Err(AiError::BadGrammar);
        }
        let gramatica = copia(handle(texto)?, len).ok_or(AiError::BadGrammar)?;
        motor.gramatica(ctx.badge, sessao, Some(&gramatica))
    }

    fn gerar(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError> {
        self.aberto()?
            .gerar(ctx.badge, sessao, limite, temperatura, semente)
    }

    fn cancelar(&mut self, ctx: &Contexto, sessao: u32) -> Result<(), AiError> {
        self.aberto()?.cancelar(ctx.badge, sessao)
    }

    fn fechar(&mut self, ctx: &Contexto, sessao: u32) -> Result<(), AiError> {
        self.aberto()?.fechar(ctx.badge, sessao).map(drop)
    }
}

impl Embed for Servico {
    fn embed(&mut self, _: &Contexto, texto: u64, len: u32) -> Result<&[u8], AiError> {
        if len as usize > EMBED_TEXTO {
            return Err(AiError::Limit);
        }
        if self.codificador.is_none() {
            match carrega_codificador(&mut self.s, self.equipe) {
                Ok(c) => self.codificador = Some(c),
                Err(e) => ostd::debug::print_fmt(format_args!("oie: {e}")),
            }
        }
        let codificador = self.codificador.as_mut().ok_or(AiError::Unavailable)?;
        let texto = match len {
            0 => Vec::new(),
            _ => copia(handle(texto)?, len).ok_or(AiError::BadRequest)?,
        };
        let feito = codificador.embed(&texto, &mut self.vetor);
        limpa(self.equipe);
        feito.map(|()| self.vetor.as_slice())
    }
}

/// Atende `Infer` e `Embed` e gera até um endpoint ser revogado.
fn servir(ep: Handle, embed: Option<Handle>, reply: Handle, servico: &mut Servico) -> Error {
    let mut corpo = [0u8; 4032];
    let mut vez_do_embed = false;
    loop {
        let gerando = servico.motor.as_ref().is_some_and(Motor::ativo);
        let alvo = embed.filter(|_| vez_do_embed);
        vez_do_embed = !vez_do_embed;
        // Gerando, só olha se há mensagem; parado, dorme até chegar uma, ou
        // até a vez do outro endpoint.
        let prazo = match embed {
            _ if gerando => 1,
            Some(_) => ostd::time::now_ns().saturating_add(RONDA_NS),
            None => 0,
        };
        let de = alvo.unwrap_or(ep);
        match ipc::recv_corpo(de, reply, &mut servico.s.buffer, &mut corpo, prazo) {
            Ok(rec) => {
                let mut caps = [0u64; MSG_MAX_CAPS];
                let n = rec.caps.min(MSG_MAX_CAPS);
                for (d, c) in caps.iter_mut().zip(servico.s.buffer.get().caps).take(n) {
                    *d = u64::from(c);
                }
                servico.ficou = false;
                let entrada = Entrada {
                    rotulo: rec.rotulo,
                    badge: rec.badge,
                    corpo: &corpo[..rec.corpo],
                    caps: &caps[..n],
                };
                // Cabe um vetor do `Embed` e o cabeçalho dele.
                let mut saida = [0u8; 400];
                let r = if alvo.is_some() {
                    despacha_embed(servico, 2, &entrada, &mut saida, &mut [])
                } else {
                    despacha_infer(servico, 2, &entrada, &mut saida, &mut [])
                };
                if let Some(r) = r {
                    // Quem chamou pode ter desistido: a resposta se perde.
                    let corpo = &saida[..r.corpo];
                    let _ = ipc::responde_corpo(reply, &mut servico.s.buffer, r.rotulo, corpo, 0);
                }
                // O anel fica com as duas primeiras; o resto não se acumula.
                let usadas = if servico.ficou { 2 } else { 0 };
                let sobra = caps.iter().take(n).skip(usadas);
                for c in sobra.filter_map(|&c| u32::try_from(c).ok()) {
                    let _ = ostd::cap::delete(Handle::from_raw(c));
                }
            }
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(e) => return e,
        }
        if let Some(motor) = servico.motor.as_mut().filter(|m| m.ativo()) {
            motor.passo();
            limpa(servico.equipe);
            // Gerando, o laço não dorme: cede a vez a quem tem a mesma
            // prioridade, para o cliente poder cancelar.
            ostd::thread::yield_now();
        }
    }
}

/// Cria as threads de cálculo, uma por CPU além da que chama.
fn equipe() -> Option<Equipe> {
    let cpus = ostd::thread::cpus().map_or(1, |(online, _)| online);
    let cpus = usize::try_from(cpus).unwrap_or(THREADS);
    let ajudantes = u32::try_from(cpus.clamp(1, THREADS) - 1).ok()?;
    let equipe: Equipe = Box::leak(Box::new(Crew::new(Espera::default(), ajudantes)));
    for n in 1..=ajudantes {
        let thread = ostd::thread::Builder::new()
            .priority(PRIORIDADE)
            .spawn(move || equipe.serve(n))
            .ok()?;
        // As threads vivem o processo inteiro.
        core::mem::forget(thread);
    }
    Some(equipe)
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let paginas = s.boot.pages().map(|h| Paginas(Handle::from_raw(h)));
    let ep = s.boot.provided(hash(b"optimus.ai.Infer@1"));
    let embed = s.boot.provided(hash(b"optimus.ai.Embed@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply), Some(equipe)) = (ep.map(Handle::from_raw), reply, equipe()) else {
        ostd::debug::print("oie: sem endpoint ou sem threads");
        ostd::thread::exit()
    };
    if s.ready().is_err() {
        ostd::thread::exit()
    }
    let mut servico = Servico {
        s,
        paginas,
        equipe,
        motor: None,
        codificador: None,
        vetor: Vec::new(),
        ficou: false,
    };
    let e = servir(ep, embed.map(Handle::from_raw), reply, &mut servico);
    ostd::debug::print_fmt(format_args!("oie: fim {e:?}"));
    ostd::thread::exit()
}
