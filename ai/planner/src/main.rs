//! O serviço `ai-planner`: `optimus.ai.Planner@1` para o `ai-exec`, sobre o
//! `Infer@1` do `oie` e, se houver, o `Recall@1` da memória. Um pedido por
//! vez: `planejar` volta assim que a geração começa, e o laço alterna entre o
//! anel do modelo e o endpoint, para `cancelar` valer no meio (ADR 0081).
//!
//! Ao partir, calcula o prefixo em segundo plano (ADR 0084, item 10; T-910):
//! isso carrega o modelo, e o primeiro pedido já acha o começo no cache.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;

use ai_planner::ciclo::{Geracao, Motor, Saida, preparar};
use ai_planner::{CONTEXTO, montagem};
use oai::anel;
use oai::cliente::{self, InferCliente, RecallCliente};
use oai::contexto::MAXIMO;
use oai::servidor::{AiError, Contexto, Entrada, Papel, Planner, despacha_planner};
use ostd::ipc::{self, Buffer};
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType, Rights};
use ostd::ring::{Consumer, Producer, object_bytes};
use ostd::rt::Start;
use ostd::svc::{Session, SvcError};
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

/// Nome do modelo do planejador; o `oie` o liga ao modelo do perfil (T-827).
const MODELO: &str = "planejador";
const EXEC_VA: u64 = 0x30_0000_0000;
const INFER_VA: u64 = 0x31_0000_0000;
const DADOS_VA: u64 = 0x32_0000_0000;
const PAGINA: u64 = 4096;
/// Lembranças pedidas e o espaço para elas.
const LEMBRANCAS: u8 = 5;
const MEMORIA: u32 = 8192;
/// De quanto em quanto tempo o anel do modelo é olhado.
const PASSO_NS: u64 = 1_000_000;
/// O mesmo durante o preparo do prefixo, que ninguém está esperando.
const PREPARO_NS: u64 = 100_000_000;
/// Quanto esperar o `oie` subir.
const ESPERA_NS: u64 = 10_000_000_000;
/// Sem texto por este tempo, confere se o `oie` ainda vive.
const SONDA_NS: u64 = 1_000_000_000;
const CHAMADA_NS: u64 = 200_000_000;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn apaga(caps: &[Handle]) {
    for &c in caps {
        let _ = ostd::cap::delete(c);
    }
}

/// O erro de uma chamada ao `oie`; o do kernel é o `oie` fora do ar.
fn resposta<T>(r: Result<Result<T, cliente::AiError>, Error>) -> Result<T, AiError> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(AiError::from_raw(e.0).unwrap_or(AiError::Unavailable)),
        Err(_) => Err(AiError::Unavailable),
    }
}

/// O endpoint de `interface`, esperando até `espera` ns o provedor subir (0:
/// uma tentativa); `None` se o manifesto não o pede ou ele não vem.
fn liga(s: &mut Session, interface: &[u8], espera: u64) -> Option<Handle> {
    let iid = hash(interface);
    let ate = ostd::time::now_ns().saturating_add(espera);
    loop {
        let prazo = ostd::time::now_ns().saturating_add(CHAMADA_NS);
        match s.connect_svc_until(iid, 0, prazo) {
            Ok(Ok(h)) => return Some(h),
            Ok(Err(SvcError::NotInManifest)) => return None,
            _ if ostd::time::now_ns() < ate => ostd::thread::yield_now(),
            _ => return None,
        }
    }
}

/// Cria um `MemoryObject` de pelo menos `len` bytes.
fn objeto(quota: Handle, len: u64) -> Result<Handle, AiError> {
    let len = len.next_multiple_of(PAGINA);
    ostd::cap::create(quota, ObjectType::MemoryObject, len).map_err(|_| AiError::Limit)
}

/// Copia os `len` primeiros bytes de `obj`.
fn le_objeto(obj: Handle, len: usize) -> Result<Vec<u8>, AiError> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let paginas = (len as u64).next_multiple_of(PAGINA);
    let map = Mapping::new(SELF, obj, DADOS_VA, paginas, 0).map_err(|_| AiError::BadRequest)?;
    let bytes = map.bytes().get(..len).ok_or(AiError::BadRequest)?;
    Ok(Vec::from(bytes))
}

/// O anel do `ai-exec`.
struct AnelExec {
    producer: Producer,
    caps: [Handle; 2],
}

impl Saida for AnelExec {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.producer.push(kind, carga).is_ok()
    }
}

impl Drop for AnelExec {
    fn drop(&mut self) {
        apaga(&self.caps);
    }
}

/// A sessão de `Infer@1` de um pedido e o anel por onde o texto vem.
struct Sessao {
    ep: Handle,
    id: u32,
    anel: Consumer,
    caps: [Handle; 2],
}

struct Modelo<'a> {
    buf: &'a mut Buffer,
    quota: Handle,
    ep: Handle,
    id: u32,
}

impl Motor for Modelo<'_> {
    fn acrescentar(&mut self, papel: Papel, fim: bool, texto: &str) -> Result<(), AiError> {
        let papel = cliente::Papel(papel.0);
        let cli = InferCliente::new(self.ep);
        resposta(cli.acrescentar(self.buf, self.id, papel, fim, texto))
    }

    fn gramatica(&mut self, texto: &str) -> Result<(), AiError> {
        let len = u32::try_from(texto.len()).map_err(|_| AiError::BadGrammar)?;
        let obj = objeto(self.quota, u64::from(len))?;
        let paginas = u64::from(len).next_multiple_of(PAGINA);
        let copiou = Mapping::new(SELF, obj, DADOS_VA, paginas, ostd::kabi::vm::WRITE)
            .ok()
            .and_then(|mut m| {
                m.bytes_mut()?
                    .get_mut(..texto.len())?
                    .copy_from_slice(texto.as_bytes());
                Some(())
            });
        let envio = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None);
        let r = match (copiou, envio) {
            (Some(()), Ok(envio)) => {
                let cli = InferCliente::new(self.ep);
                let r = resposta(cli.gramatica(self.buf, self.id, envio, len));
                apaga(&[envio]);
                r
            }
            _ => Err(AiError::Limit),
        };
        apaga(&[obj]);
        r
    }

    fn gerar(&mut self, limite: u32) -> Result<(), AiError> {
        let cli = InferCliente::new(self.ep);
        // Escolha gulosa: o mesmo pedido dá o mesmo plano.
        resposta(cli.gerar(self.buf, self.id, limite, 0, 0))
    }

    fn cancelar(&mut self) -> Result<(), AiError> {
        let cli = InferCliente::new(self.ep);
        resposta(cli.cancelar(self.buf, self.id))
    }
}

struct Pedido {
    /// Quem pediu (o badge).
    dono: u64,
    numero: u32,
    geracao: Geracao,
    sessao: Sessao,
    /// Quando conferir o `oie`, se não vier texto antes.
    sonda: u64,
}

/// O preparo do prefixo em curso.
struct Preparo {
    sessao: Sessao,
    /// Quando conferir o `oie`, se o `FIM` não vier antes.
    sonda: u64,
}

struct Servico {
    s: Session,
    quota: Handle,
    exec: Option<AnelExec>,
    infer: Option<Handle>,
    atual: Option<Pedido>,
    preparo: Option<Preparo>,
    /// O pedido em curso ficou com as capabilities recebidas.
    ficou: bool,
}

fn handle(c: u64) -> Result<Handle, AiError> {
    u32::try_from(c)
        .map(Handle::from_raw)
        .map_err(|_| AiError::BadRequest)
}

impl Servico {
    /// `abrir` e `anexar` no `oie`.
    fn abre(&mut self) -> Result<Sessao, AiError> {
        // A segunda volta cobre o `oie` reiniciado desde o último pedido, como
        // no `ai-reader` (T-862).
        let mut volta = 0;
        let (ep, id) = loop {
            if self.infer.is_none() {
                self.infer = liga(&mut self.s, b"optimus.ai.Infer@1", ESPERA_NS);
            }
            let ep = self.infer.ok_or(AiError::Unavailable)?;
            let cli = InferCliente::new(ep);
            let r = cli.abrir(&mut self.s.buffer, MODELO, CONTEXTO);
            // Um `oie` vivo e lento não ganha outra sessão.
            let caiu = matches!(r, Err(e) if e != Error::TimedOut);
            let id = resposta(r);
            if id == Err(AiError::Unavailable) {
                // O `oie` pode ter reiniciado: a ligação velha não serve mais.
                apaga(&[ep]);
                self.infer = None;
            }
            volta += 1;
            if !caiu || volta == 2 {
                break (ep, id);
            }
        };
        let cli = InferCliente::new(ep);
        let id = id?;
        let sessao = self.anexa(ep, id);
        if sessao.is_err() {
            let _ = cli.fechar(&mut self.s.buffer, id);
        }
        sessao
    }

    fn anexa(&mut self, ep: Handle, id: u32) -> Result<Sessao, AiError> {
        let obj = objeto(self.quota, object_bytes(anel::BYTES))?;
        let ntfy = ostd::cap::create(self.quota, ObjectType::Notification, 0);
        let Ok(ntfy) = ntfy else {
            apaga(&[obj]);
            return Err(AiError::Limit);
        };
        let consumer = Consumer::create(obj, INFER_VA, anel::BYTES, anel::KIND, ntfy);
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let envio = ostd::cap::mint(obj, rw, 0, None);
        let sinal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None);
        let r = match (consumer, envio, sinal) {
            (Ok(consumer), Ok(envio), Ok(sinal)) => {
                let cli = InferCliente::new(ep);
                let r = resposta(cli.anexar(&mut self.s.buffer, id, envio, sinal));
                apaga(&[envio, sinal]);
                r.map(|()| consumer)
            }
            _ => Err(AiError::Limit),
        };
        match r {
            Ok(anel) => Ok(Sessao {
                ep,
                id,
                anel,
                caps: [obj, ntfy],
            }),
            Err(e) => {
                apaga(&[obj, ntfy]);
                Err(e)
            }
        }
    }

    fn fecha(&mut self, sessao: Sessao) {
        let _ = InferCliente::new(sessao.ep).fechar(&mut self.s.buffer, sessao.id);
        drop(sessao.anel);
        apaga(&sessao.caps);
    }

    /// Começa o preparo do prefixo. Sem `oie` ou sem modelo, nada muda: o
    /// primeiro pedido calcula o que faltar.
    fn prepara(&mut self) {
        let Ok(sessao) = self.abre() else {
            return;
        };
        let mut m = Modelo {
            buf: &mut self.s.buffer,
            quota: self.quota,
            ep: sessao.ep,
            id: sessao.id,
        };
        match preparar(&mut m) {
            Ok(()) => {
                let sonda = ostd::time::now_ns().saturating_add(SONDA_NS);
                self.preparo = Some(Preparo { sessao, sonda });
            }
            Err(e) => {
                ostd::debug::print_fmt(format_args!("ai-planner: sem preparo: {e:?}"));
                self.fecha(sessao);
            }
        }
    }

    /// Fecha o preparo, pronto ou não: o `oie` guarda o que já calculou.
    fn encerra_preparo(&mut self) {
        if let Some(p) = self.preparo.take() {
            self.fecha(p.sessao);
        }
    }

    /// Espera o `FIM` do preparo.
    fn avanca_preparo(&mut self) {
        let Some(mut p) = self.preparo.take() else {
            return;
        };
        let mut reg = [0u8; 4096];
        let acabou = loop {
            match p.sessao.anel.pop(&mut reg) {
                Ok(Some((anel::FIM, len))) => {
                    let fim = anel::Fim::decodifica(&reg[..len]);
                    if fim.is_some_and(|f| f.motivo != anel::Motivo::Falha) {
                        ostd::debug::print("ai-planner: prefixo pronto");
                    }
                    break true;
                }
                Ok(Some(_)) => {}
                Ok(None) if ostd::time::now_ns() < p.sonda => break false,
                Ok(None) => {
                    p.sonda = ostd::time::now_ns().saturating_add(SONDA_NS);
                    break !self.vivo(&p.sessao);
                }
                Err(_) => break true,
            }
        };
        if acabou {
            self.fecha(p.sessao);
        } else {
            self.preparo = Some(p);
        }
    }

    /// `Recall.lembrar`: sem memória, ou com ela em erro, o pedido segue sem
    /// lembranças. Devolve os itens e quantos ficaram de fora.
    fn lembra(&mut self, consulta: &str) -> (Vec<u8>, u32) {
        let nada = (Vec::new(), 0);
        // A memória é opcional: uma tentativa só, sem segurar o pedido.
        let Some(ep) = liga(&mut self.s, b"optimus.ai.Recall@1", 0) else {
            return nada;
        };
        let Ok(obj) = objeto(self.quota, u64::from(MEMORIA)) else {
            apaga(&[ep]);
            return nada;
        };
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let mut r = nada;
        if let Ok(destino) = ostd::cap::mint(obj, rw, 0, None) {
            let cli = RecallCliente::new(ep);
            let buf = &mut self.s.buffer;
            if let Ok(Ok(a)) = cli.lembrar(buf, consulta, LEMBRANCAS, destino, MEMORIA) {
                let len = a.bytes.min(MEMORIA) as usize;
                r = (le_objeto(obj, len).unwrap_or_default(), a.externos);
            }
            apaga(&[destino]);
        }
        apaga(&[obj, ep]);
        r
    }

    /// O `oie` ainda tem a sessão? Um texto vazio não muda uma geração em
    /// curso (`Busy`); sem o processo, ou num processo novo, dá outro erro.
    fn vivo(&mut self, sessao: &Sessao) -> bool {
        let cli = InferCliente::new(sessao.ep);
        let buf = &mut self.s.buffer;
        let r = resposta(cli.acrescentar(buf, sessao.id, cliente::Papel::Dado, true, ""));
        let vivo = matches!(r, Ok(()) | Err(AiError::Busy));
        if !vivo && self.infer == Some(sessao.ep) {
            apaga(&[sessao.ep]);
            self.infer = None;
        }
        vivo
    }

    /// Lê o que o modelo já escreveu.
    fn avanca(&mut self) {
        let Some(mut p) = self.atual.take() else {
            return;
        };
        let Some(mut exec) = self.exec.take() else {
            return self.fecha(p.sessao);
        };
        let mut reg = [0u8; 4096];
        let agora = ostd::time::now_ns();
        let acabou = loop {
            match p.sessao.anel.pop(&mut reg) {
                Ok(Some((kind, len))) => {
                    p.sonda = agora.saturating_add(SONDA_NS);
                    let mut m = Modelo {
                        buf: &mut self.s.buffer,
                        quota: self.quota,
                        ep: p.sessao.ep,
                        id: p.sessao.id,
                    };
                    if p.geracao.registro(&mut m, &mut exec, kind, &reg[..len]) {
                        break true;
                    }
                }
                Ok(None) if agora < p.sonda => break false,
                Ok(None) => {
                    p.sonda = agora.saturating_add(SONDA_NS);
                    if self.vivo(&p.sessao) {
                        break false;
                    }
                    // Caiu no meio: o pedido falha (ADR 0081, item 8).
                    p.geracao.abandonar(&mut exec);
                    break true;
                }
                Err(_) => {
                    p.geracao.abandonar(&mut exec);
                    break true;
                }
            }
        };
        self.exec = Some(exec);
        if acabou {
            self.fecha(p.sessao);
        } else {
            self.atual = Some(p);
        }
    }
}

impl Planner for Servico {
    fn anexar(&mut self, ctx: &Contexto, obj: u64, sinal: u64) -> Result<(), AiError> {
        match self.atual.take() {
            Some(p) if p.dono == ctx.badge => {
                self.atual = Some(p);
                return Err(AiError::Busy);
            }
            // Um `ai-exec` novo: o pedido do que morreu não serve a ninguém.
            Some(p) => self.fecha(p.sessao),
            None => {}
        }
        let caps = [handle(obj)?, handle(sinal)?];
        // O anel velho sai antes: o novo vai no mesmo endereço.
        self.exec = None;
        let producer = Producer::open(caps[0], EXEC_VA, anel::BYTES, caps[1], anel::SINAL)
            .map_err(|_| AiError::BadRequest)?;
        self.ficou = true;
        self.exec = Some(AnelExec { producer, caps });
        Ok(())
    }

    fn planejar(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        contexto: u64,
        len: u32,
    ) -> Result<(), AiError> {
        if self.atual.is_some() {
            return Err(AiError::Busy);
        }
        let len = len as usize;
        if self.exec.is_none() || len > MAXIMO {
            return Err(AiError::BadRequest);
        }
        let dados = le_objeto(handle(contexto)?, len)?;
        let (memoria, externos) = self.lembra({
            let p = montagem::pedido(&dados)?;
            let mut fim = p.len().min(montagem::CONSULTA);
            while !p.is_char_boundary(fim) {
                fim -= 1;
            }
            &p[..fim]
        });
        let montagem = montagem::montar(&dados, &memoria, externos)?;
        // O pedido passa na frente; o anel dele vai no mesmo endereço.
        self.encerra_preparo();
        let sessao = self.abre()?;
        let mut m = Modelo {
            buf: &mut self.s.buffer,
            quota: self.quota,
            ep: sessao.ep,
            id: sessao.id,
        };
        match Geracao::iniciar(&mut m, &montagem) {
            Ok(geracao) => {
                self.atual = Some(Pedido {
                    dono: ctx.badge,
                    numero,
                    geracao,
                    sessao,
                    sonda: ostd::time::now_ns().saturating_add(SONDA_NS),
                });
                Ok(())
            }
            Err(e) => {
                self.fecha(sessao);
                Err(e)
            }
        }
    }

    fn cancelar(&mut self, _ctx: &Contexto, numero: u32) -> Result<(), AiError> {
        // Um pedido que já acabou não tem o que cancelar.
        let Some(mut p) = self.atual.take_if(|p| p.numero == numero) else {
            return Ok(());
        };
        let mut m = Modelo {
            buf: &mut self.s.buffer,
            quota: self.quota,
            ep: p.sessao.ep,
            id: p.sessao.id,
        };
        if p.geracao.cancelar(&mut m).is_ok() {
            self.atual = Some(p);
        } else {
            // O `oie` não responde: o `FIM` sai daqui.
            if let Some(exec) = self.exec.as_mut() {
                p.geracao.abandonar(exec);
            }
            self.fecha(p.sessao);
        }
        Ok(())
    }
}

fn main(start: Start) -> ! {
    let Ok(s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let caps = s.boot.caps();
    if let Some(c) = caps
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s.boot.provided(hash(b"optimus.ai.Planner@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let mut servico = Servico {
        s,
        quota,
        exec: None,
        infer: None,
        atual: None,
        preparo: None,
        ficou: false,
    };
    let (Some(ep), Ok(reply), Ok(())) = (ep.map(Handle::from_raw), reply, servico.s.ready()) else {
        ostd::debug::print("ai-planner: sem endpoint");
        ostd::thread::exit()
    };
    servico.prepara();
    // Do tamanho da maior mensagem: um corpo grande é recusado, não derruba.
    let mut corpo = [0u8; 4032];
    loop {
        let espera = match (&servico.atual, &servico.preparo) {
            (Some(_), _) => Some(PASSO_NS),
            (None, Some(_)) => Some(PREPARO_NS),
            (None, None) => None,
        };
        let prazo = espera.map_or(0, |e| ostd::time::now_ns().saturating_add(e));
        match ipc::recv_corpo(ep, reply, &mut servico.s.buffer, &mut corpo, prazo) {
            Ok(rec) => {
                let mut caps = [0u64; MSG_MAX_CAPS];
                let n = rec.caps.min(MSG_MAX_CAPS);
                let recebidas = servico.s.buffer.get().caps;
                for (d, c) in caps.iter_mut().zip(recebidas).take(n) {
                    *d = u64::from(c);
                }
                servico.ficou = false;
                let entrada = Entrada {
                    rotulo: rec.rotulo,
                    badge: rec.badge,
                    corpo: &corpo[..rec.corpo],
                    caps: &caps[..n],
                };
                let mut saida = [0u8; 16];
                if let Some(r) = despacha_planner(&mut servico, 2, &entrada, &mut saida, &mut []) {
                    let buf = &mut servico.s.buffer;
                    let _ = ipc::responde_corpo(reply, buf, r.rotulo, &saida[..r.corpo], 0);
                }
                // O anel fica com as duas primeiras; o resto não se acumula.
                let usadas = if servico.ficou { 2 } else { 0 };
                for c in caps.iter().take(n).skip(usadas) {
                    if let Ok(c) = handle(*c) {
                        apaga(&[c]);
                    }
                }
            }
            // Sem mensagem neste passo, ou o chamador desistiu: segue.
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(_) => break,
        }
        servico.avanca();
        servico.avanca_preparo();
    }
    ostd::thread::exit()
}
