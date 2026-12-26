//! O serviço `ai-reader`: `optimus.ai.Leitor@1` sobre o `Infer@1`
//! ([`ai_reader::extrair`]).
//!
//! Uma thread só. `extrair` copia a origem, abre a sessão no `Infer` e
//! responde; o trabalho vem depois, e entre um olhar no anel do `Infer` e
//! outro o endpoint é atendido, para o `cancelar` valer.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ai_reader::{Falha, MAX_FONTE, Modelo, Pedido, extrair};
use oai::anel::{self, Fim, Motivo};
use oai::cliente::{AiError as ErroInfer, InferCliente, Papel};
use oai::servidor::{AiError, Contexto, Entrada, Esquema, Leitor, despacha_leitor};
use ostd::ipc;
use ostd::kabi::{Handle, MSG_MAX_CAPS, ObjectType, Rights, vm};
use ostd::ring::{Consumer, Producer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

/// Onde mapear: o anel do chamador, o do `Infer`, a origem e a gramática.
const SAIDA_VA: u64 = 0x30_0000_0000;
const INFER_VA: u64 = 0x31_0000_0000;
const FONTE_VA: u64 = 0x32_0000_0000;
const GRAMATICA_VA: u64 = 0x33_0000_0000;
/// `kind` das capabilities no descritor (ADR 0034).
const KIND_CONTROL: u8 = 0;
const KIND_SVC: u8 = 1;
const KIND_MEM: u8 = 2;
const KIND_KERNEL: u8 = 5;
const KIND_PROVIDE: u8 = 6;
/// Modelo, contexto e tokens de cada bloco (ADR 0088: o Lite usa 4.096).
const MODELO: &str = "granite";
const CONTEXTO: u32 = 4096;
const LIMITE: u32 = 1024;
/// Maior texto de uma geração.
const MAX_GERADO: usize = 32 * 1024;
/// Bytes por registro e por `acrescentar`.
const PEDACO: usize = 3968;
/// Bytes reservados para o `FIM` depois do texto.
const FOLGA: usize = 64;
/// De quanto em quanto tempo o anel é olhado enquanto o modelo gera.
const PASSO_NS: u64 = 2_000_000;
/// Prazo de uma geração (ADR 0081, item 6) e de o chamador esvaziar o anel.
const GERACAO_NS: u64 = 120_000_000_000;
const ESCOAR_NS: u64 = 5_000_000_000;
const LIGAR_NS: u64 = 500_000_000;
/// Prazo de cada chamada ao `Infer`: um `oie` preso não prende o leitor.
const CHAMADA_NS: u64 = 5_000_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn apaga(c: Handle) {
    let _ = ostd::cap::delete(c);
}

fn handle(c: u64) -> Result<Handle, AiError> {
    u32::try_from(c)
        .map(Handle::from_raw)
        .map_err(|_| AiError::BadRequest)
}

/// O `Infer@1` em `ep`, com o prazo de uma chamada.
fn infer_em(ep: Handle) -> InferCliente {
    let mut i = InferCliente::new(ep);
    i.prazo = ostd::time::now_ns().saturating_add(CHAMADA_NS);
    i
}

/// O anel do chamador.
struct Saida {
    dono: u64,
    producer: Producer,
    caps: [Handle; 2],
}

impl Drop for Saida {
    fn drop(&mut self) {
        for c in self.caps {
            apaga(c);
        }
    }
}

/// Um `extrair` aceito e ainda não feito.
struct Trabalho {
    dono: u64,
    ordem: usize,
    pergunta: String,
    fonte: String,
    /// Sessão já aberta, para o primeiro bloco.
    sessao: u32,
}

/// O lado servidor.
struct Porta {
    s: Session,
    ep: Handle,
    reply: Handle,
    quota: Handle,
    /// O endpoint do `Infer`, pedido na primeira extração.
    infer: Option<Handle>,
    saida: Option<Saida>,
    trabalho: Option<Trabalho>,
    /// O pedido em curso: dono e número.
    atual: Option<(u64, u32)>,
    cancelado: bool,
    /// O pedido atendido ficou com as capabilities recebidas.
    ficou: bool,
}

/// Copia a origem do objeto do chamador, que ele ainda pode escrever.
fn copia(objeto: Handle, len: usize) -> Result<String, AiError> {
    if len == 0 {
        return Ok(String::new());
    }
    let bytes = len.next_multiple_of(4096) as u64;
    let map = Mapping::new(SELF, objeto, FONTE_VA, bytes, 0).map_err(|_| AiError::BadRequest)?;
    let fonte: Option<Vec<u8>> = (0..len).map(|i| map.read8(i)).collect();
    String::from_utf8(fonte.ok_or(AiError::BadRequest)?).map_err(|_| AiError::BadRequest)
}

impl Porta {
    fn abrir(&mut self) -> Result<u32, AiError> {
        // A segunda volta cobre o `oie` reiniciado desde o último pedido.
        for _ in 0..2 {
            let ep = if let Some(ep) = self.infer {
                ep
            } else {
                let prazo = ostd::time::now_ns().saturating_add(LIGAR_NS);
                let ep = self
                    .s
                    .connect_svc_until(hash(b"optimus.ai.Infer@1"), 0, prazo)
                    .ok()
                    .and_then(Result::ok)
                    .ok_or(AiError::Unavailable)?;
                *self.infer.insert(ep)
            };
            let r = infer_em(ep).abrir(&mut self.s.buffer, MODELO, CONTEXTO);
            // O leitor não tem o que dizer ao chamador além disto.
            match r {
                Ok(r) => return r.map_err(|_| AiError::Unavailable),
                // `oie` vivo e lento: pedir de novo só abriria outra sessão.
                Err(ostd::kabi::Error::TimedOut) => return Err(AiError::Unavailable),
                Err(_) => {}
            }
            // O `oie` caiu: a capability velha não serve mais.
            apaga(ep);
            self.infer = None;
        }
        Err(AiError::Unavailable)
    }

    /// Atende um pedido do endpoint, se chegar até `prazo` (0: espera).
    fn atende(&mut self, prazo: u64) {
        // Do maior tamanho: um corpo que não coubesse prenderia o `reply`.
        let mut corpo = [0u8; 4032];
        let Ok(rec) = ipc::recv_corpo(self.ep, self.reply, &mut self.s.buffer, &mut corpo, prazo)
        else {
            return;
        };
        let mut caps = [0u64; MSG_MAX_CAPS];
        let n = rec.caps.min(MSG_MAX_CAPS);
        for (d, c) in caps.iter_mut().zip(self.s.buffer.get().caps).take(n) {
            *d = u64::from(c);
        }
        self.ficou = false;
        let entrada = Entrada {
            rotulo: rec.rotulo,
            badge: rec.badge,
            corpo: &corpo[..rec.corpo],
            caps: &caps[..n],
        };
        let mut saida = [0u8; 64];
        if let Some(r) = despacha_leitor(self, 0, &entrada, &mut saida, &mut []) {
            let corpo = &saida[..r.corpo];
            let _ = ipc::responde_corpo(self.reply, &mut self.s.buffer, r.rotulo, corpo, 0);
        }
        // O anel fica com as duas primeiras; o resto não se acumula.
        let usadas = if self.ficou { 2 } else { 0 };
        for c in caps
            .iter()
            .take(n)
            .skip(usadas)
            .filter_map(|&c| handle(c).ok())
        {
            apaga(c);
        }
    }

    /// Grava no anel de `dono`, esperando ele esvaziar; `false` se o anel
    /// mudou de dono ou não andou.
    fn grava(&mut self, dono: u64, kind: u16, carga: &[u8]) -> bool {
        let prazo = ostd::time::now_ns().saturating_add(ESCOAR_NS);
        loop {
            let Some(s) = self.saida.as_mut().filter(|s| s.dono == dono) else {
                return false;
            };
            // Depois do texto ainda tem de caber o `FIM`.
            let folga = if kind == anel::TEXTO { FOLGA } else { 0 };
            if s.producer.fits(carga.len() + folga) {
                return s.producer.push(kind, carga).is_ok();
            }
            let agora = ostd::time::now_ns();
            if agora >= prazo {
                return false;
            }
            self.atende(agora.saturating_add(PASSO_NS));
        }
    }
}

impl Leitor for Porta {
    fn anexar(&mut self, ctx: &Contexto, obj: u64, sinal: u64) -> Result<(), AiError> {
        match self.atual {
            Some((dono, _)) if dono == ctx.badge => return Err(AiError::Busy),
            // Um `ai-exec` novo: o pedido do que morreu não serve a ninguém.
            Some(_) => self.cancelado = true,
            None => {}
        }
        let caps = [handle(obj)?, handle(sinal)?];
        // O anel velho sai antes: o novo vai no mesmo endereço.
        self.saida = None;
        let producer = Producer::open(caps[0], SAIDA_VA, anel::BYTES, caps[1], anel::SINAL)
            .map_err(|_| AiError::BadRequest)?;
        self.ficou = true;
        self.saida = Some(Saida {
            dono: ctx.badge,
            producer,
            caps,
        });
        Ok(())
    }

    fn extrair(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        esquema: Esquema,
        fonte: u64,
        len: u32,
        pergunta: &str,
    ) -> Result<(), AiError> {
        if self.saida.as_ref().is_none_or(|s| s.dono != ctx.badge) {
            return Err(AiError::NoSession);
        }
        if self.atual.is_some() {
            return Err(AiError::Busy);
        }
        if len as usize > MAX_FONTE {
            return Err(AiError::Limit);
        }
        // Só a `Resposta` leva pergunta, e leva sempre.
        if (esquema == Esquema::Resposta) == pergunta.is_empty() {
            return Err(AiError::BadRequest);
        }
        let fonte = copia(handle(fonte)?, len as usize)?;
        let sessao = self.abrir()?;
        self.trabalho = Some(Trabalho {
            dono: ctx.badge,
            ordem: usize::from(esquema.0),
            pergunta: pergunta.into(),
            fonte,
            sessao,
        });
        self.atual = Some((ctx.badge, numero));
        self.cancelado = false;
        Ok(())
    }

    fn cancelar(&mut self, ctx: &Contexto, numero: u32) -> Result<(), AiError> {
        // Sem o pedido em curso, não há o que fazer.
        if self.atual == Some((ctx.badge, numero)) {
            self.cancelado = true;
        }
        Ok(())
    }
}

/// O anel em que o `Infer` escreve e o que é preciso para entregá-lo.
struct Entrega {
    consumer: Consumer,
    objeto: Handle,
    ntfy: Handle,
    /// O `Infer` escreveu lixo: o `ostd` não volta a ler este anel.
    quebrado: bool,
}

/// O `Infer@1` como [`Modelo`].
struct Infer<'a> {
    porta: &'a mut Porta,
    anel: &'a mut Entrega,
    sessao: Option<u32>,
    tokens: u32,
    pedidos: u64,
}

fn chamada<T>(r: Result<Result<T, ErroInfer>, ostd::kabi::Error>) -> Result<T, Falha> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(ErroInfer::ContextFull)) => Err(Falha::Contexto),
        _ => Err(Falha::Modelo),
    }
}

impl Infer<'_> {
    /// Manda `texto` em pedaços de até [`PEDACO`] bytes.
    fn acrescenta(
        &mut self,
        i: &InferCliente,
        s: u32,
        papel: Papel,
        texto: &str,
    ) -> Result<(), Falha> {
        let mut resto = texto;
        while !resto.is_empty() {
            let mut fim = resto.len().min(PEDACO);
            while !resto.is_char_boundary(fim) {
                fim -= 1;
            }
            let (pedaco, depois) = resto.split_at(fim);
            resto = depois;
            let buf = &mut self.porta.s.buffer;
            chamada(i.acrescentar(buf, s, papel, resto.is_empty(), pedaco))?;
        }
        Ok(())
    }

    fn gramatica(&mut self, i: &InferCliente, s: u32, texto: &str) -> Result<(), Falha> {
        let len = u32::try_from(texto.len()).map_err(|_| Falha::Modelo)?;
        let bytes = u64::from(len).next_multiple_of(4096);
        let obj = ostd::cap::create(self.porta.quota, ObjectType::MemoryObject, bytes)
            .map_err(|_| Falha::Modelo)?;
        let r = Mapping::new(SELF, obj, GRAMATICA_VA, bytes, vm::WRITE)
            .ok()
            .and_then(|mut m| {
                m.bytes_mut()?
                    .get_mut(..texto.len())?
                    .copy_from_slice(texto.as_bytes());
                Some(())
            })
            .and_then(|()| ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok())
            .ok_or(Falha::Modelo)
            .and_then(|envio| {
                let r = chamada(i.gramatica(&mut self.porta.s.buffer, s, envio, len));
                apaga(envio);
                r
            });
        apaga(obj);
        r
    }

    fn geracao(&mut self, s: u32, pedido: &Pedido<'_>) -> Result<String, Falha> {
        let ep = self.porta.infer.ok_or(Falha::Modelo)?;
        // O prazo vale para o preparo e o `gerar`, chamados em seguida.
        let i = &infer_em(ep);
        let rights = Rights::MAP | Rights::READ | Rights::WRITE;
        let envio =
            ostd::cap::mint(self.anel.objeto, rights, 0, None).map_err(|_| Falha::Modelo)?;
        let sinal = ostd::cap::mint(self.anel.ntfy, Rights::SIGNAL, 0, None);
        let ligado = sinal.map_err(|_| Falha::Modelo).and_then(|sinal| {
            let r = chamada(i.anexar(&mut self.porta.s.buffer, s, envio, sinal));
            apaga(sinal);
            r
        });
        apaga(envio);
        ligado?;
        self.gramatica(i, s, pedido.gramatica)?;
        self.acrescenta(i, s, Papel::Sistema, pedido.sistema)?;
        self.acrescenta(i, s, Papel::Usuario, pedido.pergunta)?;
        if !pedido.colunas.is_empty() {
            let colunas = format!("Use estas colunas: {}\n", pedido.colunas);
            self.acrescenta(i, s, Papel::Dado, &colunas)?;
        }
        self.acrescenta(i, s, Papel::Dado, pedido.dado)?;

        // Sobras de uma geração cancelada ou que falhou.
        let mut reg = [0u8; anel::BYTES as usize / 16];
        while matches!(self.anel.consumer.pop(&mut reg), Ok(Some(_))) {}
        self.pedidos += 1;
        let temperatura = if pedido.tentativa == 0 { 0 } else { 300 };
        chamada(i.gerar(
            &mut self.porta.s.buffer,
            s,
            LIMITE,
            temperatura,
            self.pedidos,
        ))?;
        let mut texto = Vec::new();
        let prazo = ostd::time::now_ns().saturating_add(GERACAO_NS);
        loop {
            while let Some((kind, len)) = self.anel.consumer.pop(&mut reg).map_err(|_| {
                self.anel.quebrado = true;
                Falha::Modelo
            })? {
                let carga = &reg[..len];
                match kind {
                    anel::TEXTO if texto.len() + len <= MAX_GERADO => {
                        texto.extend_from_slice(carga);
                    }
                    anel::FIM => {
                        let fim = Fim::decodifica(carga).ok_or(Falha::Modelo)?;
                        self.tokens = self.tokens.saturating_add(fim.tokens);
                        return match fim.motivo {
                            Motivo::Fim => String::from_utf8(texto).map_err(|_| Falha::Formato),
                            // A frase não fechou: não há registro pela metade,
                            // e um bloco menor dá uma resposta menor.
                            Motivo::Limite | Motivo::Incompleto => Err(Falha::Contexto),
                            _ => Err(Falha::Modelo),
                        };
                    }
                    _ => return Err(Falha::Modelo),
                }
            }
            let agora = ostd::time::now_ns();
            self.porta.atende(agora.saturating_add(PASSO_NS));
            if self.porta.cancelado || agora >= prazo {
                // Prazo novo: o do preparo já pode ter passado.
                let _ = infer_em(ep).cancelar(&mut self.porta.s.buffer, s);
                return Err(if self.porta.cancelado {
                    Falha::Cancelado
                } else {
                    Falha::Modelo
                });
            }
        }
    }

    fn fecha(&mut self, s: u32) {
        if let Some(ep) = self.porta.infer {
            let i = infer_em(ep);
            let _ = i.fechar(&mut self.porta.s.buffer, s);
        }
    }
}

impl Modelo for Infer<'_> {
    fn gerar(&mut self, pedido: &Pedido<'_>) -> Result<String, Falha> {
        // O `cancelar` pode ter chegado entre um bloco e outro.
        self.porta.atende(ostd::time::now_ns());
        if self.porta.cancelado {
            return Err(Falha::Cancelado);
        }
        let s = match self.sessao.take() {
            Some(s) => s,
            None => self.porta.abrir().map_err(|_| Falha::Modelo)?,
        };
        let r = self.geracao(s, pedido);
        self.fecha(s);
        r
    }
}

fn faz(porta: &mut Porta, anel: &mut Entrega, t: &Trabalho) {
    let mut modelo = Infer {
        porta,
        anel,
        sessao: Some(t.sessao),
        tokens: 0,
        pedidos: 0,
    };
    let registro = extrair(&mut modelo, t.ordem, &t.pergunta, &t.fonte);
    // Origem vazia: o modelo não foi chamado.
    if let Some(s) = modelo.sessao.take() {
        modelo.fecha(s);
    }
    let tokens = modelo.tokens;
    let motivo = match &registro {
        _ if porta.cancelado => Motivo::Cancelado,
        Ok(json) => {
            let coube = json
                .as_bytes()
                .chunks(PEDACO)
                .all(|p| porta.grava(t.dono, anel::TEXTO, p));
            if coube { Motivo::Fim } else { Motivo::Falha }
        }
        Err(Falha::Cancelado) => Motivo::Cancelado,
        Err(_) => Motivo::Falha,
    };
    porta.grava(t.dono, anel::FIM, &Fim::texto(motivo, tokens).codifica());
    porta.atual = None;
    porta.cancelado = false;
}

/// Quantas capabilities do descritor não são as que o leitor pode ter: o
/// canal de controle, a cota, o log, o `Infer@1` e o endpoint que ele provê.
fn a_mais(s: &Session) -> usize {
    s.boot
        .caps()
        .iter()
        .filter(|c| match c.kind {
            KIND_CONTROL | KIND_PROVIDE => false,
            KIND_SVC => c.name_hash != hash(b"optimus.ai.Infer@1"),
            KIND_MEM => s.boot.quota() != Some(c.handle),
            KIND_KERNEL => c.name_hash != hash(b"debug"),
            _ => true,
        })
        .count()
}

fn partida(start: &Start) -> Option<(Porta, Entrega)> {
    let mut s = Session::start(start.args).ok()?;
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    // Um manifesto que dê mais do que o `Infer@1` não parte.
    if a_mais(&s) != 0 {
        ostd::debug::print("ai-reader: capability a mais no descritor");
        return None;
    }
    let quota = Handle::from_raw(s.boot.quota()?);
    let ep = Handle::from_raw(s.boot.provided(hash(b"optimus.ai.Leitor@1"))?);
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0).ok()?;
    let objeto =
        ostd::cap::create(quota, ObjectType::MemoryObject, object_bytes(anel::BYTES)).ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let consumer = Consumer::create(objeto, INFER_VA, anel::BYTES, anel::KIND, ntfy).ok()?;
    s.ready().ok()?;
    let porta = Porta {
        s,
        ep,
        reply,
        quota,
        infer: None,
        saida: None,
        trabalho: None,
        atual: None,
        cancelado: false,
        ficou: false,
    };
    let entrega = Entrega {
        consumer,
        objeto,
        ntfy,
        quebrado: false,
    };
    Some((porta, entrega))
}

fn main(start: Start) -> ! {
    let Some((mut porta, mut entrega)) = partida(&start) else {
        ostd::thread::exit()
    };
    ostd::debug::print("ai-reader: capabilities: cota, log e Infer@1");
    loop {
        porta.atende(0);
        if let Some(t) = porta.trabalho.take() {
            faz(&mut porta, &mut entrega, &t);
            // O chamador já teve o `FIM`; o `svcmgr` parte outro leitor.
            assert!(!entrega.quebrado, "ai-reader: anel do Infer corrompido");
        }
    }
}
