//! O serviço `ai-memory` (T-848; ADR 0087): `optimus.memory.Memory@1` para o
//! `ai-exec` e `optimus.ai.Recall@1` para o planejador. A lógica está na
//! biblioteca ([`ai_memory`]); aqui ficam o IPC, o `optfs` ([`pasta`]), o
//! resgate no `policyd`, o relógio e o codificador ([`codificador`]).
//!
//! Uma thread. A memória abre no primeiro pedido com o volume destrancado: até
//! lá, `Memory@1` responde `Locked` e `Recall@1`, `Unavailable`. O índice de
//! significado é feito aos poucos, um item por volta do laço (T-849).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod codificador;
#[path = "../../../services/fscli/src/fs_cliente.rs"]
mod fs_cliente;
mod pasta;
#[path = "../../../services/polcli/src/policy_cliente.rs"]
mod policy_cliente;

use ai_memory::fio::{Despacho, Entrada, ID_MEMORY};
use ai_memory::hnsw::Vetor;
use ai_memory::vetores::CANARIO;
use ai_memory::{Erro, Memoria, Passo, servico};
use alloc::string::ToString;
use oai::servidor::{self as ai, AiError};
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

use codificador::{CONSULTA_NS, Codificador, FUNDO_NS, SemVetor};
use pasta::Pasta;
use policy_cliente::RedeemCliente;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Ordinal de `forget`, o que leva autorização.
const FORGET: u64 = 3;
/// Maior corpo de um pedido (`record`, 3984 bytes).
const BODY: usize = 4096;
/// Prazo já vencido: o `recv` só pega o que está na fila.
const POLL: u64 = 1;
/// Quanto esperar no `Memory@1` antes de olhar o `Recall@1`.
const IDLE_NS: u64 = 50_000_000;
/// E entre um trabalho do índice e outro: a prioridade é alta, e o trabalho
/// não pode tomar a CPU dos outros serviços da IA.
const INDICE_NS: u64 = 5_000_000;
/// Quanto esperar o `svcmgr` e o `policyd` num resgate.
const REDEEM_NS: u64 = 10_000_000_000;
/// Onde o destino do `Recall@1` é mapeado.
const DESTINO_VA: u64 = 0x31_0000_0000;
/// Maior resposta do `Recall@1`.
const MAX_LEMBRANCAS: u32 = 64 * 1024;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn apaga(c: u64) {
    if let Ok(c) = u32::try_from(c) {
        let _ = ostd::cap::delete(Handle::from_raw(c));
    }
}

/// A hora de agora, em ns desde 1970; 0 sem o relógio.
fn agora() -> i64 {
    match ostd::time::boot_wall() {
        Ok(Some((wall, at))) => {
            let desde = ostd::time::now_ns().saturating_sub(at);
            wall.saturating_add(desde.cast_signed())
        }
        _ => 0,
    }
}

/// A memória, aberta ou à espera do volume.
enum Estado {
    Fechada(Pasta),
    Aberta(Memoria<Pasta>),
}

impl Estado {
    fn sessao(&mut self) -> &mut Session {
        match self {
            Self::Fechada(p) => &mut p.sessao,
            Self::Aberta(m) => &mut m.disco().sessao,
        }
    }

    /// Tenta abrir; devolve o estado novo e o motivo de continuar fechada.
    fn abre(self) -> (Self, Option<Erro>) {
        let pasta = match self {
            Self::Aberta(m) => return (Self::Aberta(m), None),
            Self::Fechada(p) => p,
        };
        match Memoria::abre(pasta, agora()) {
            Ok(m) => (Self::Aberta(m), None),
            Err((e, pasta)) => (Self::Fechada(pasta), Some(e)),
        }
    }
}

/// O `policyd` aceita a autorização deste `forget`? Sem ele, não.
fn resgata(s: &mut Session, corpo: &[u8], badge: u64) -> Option<u64> {
    let auth = u64::from_le_bytes(*corpo.first_chunk()?);
    let digest = policyd::args_hash(corpo)?;
    let until = ostd::time::now_ns().saturating_add(REDEEM_NS);
    let ep = s
        .connect_svc_until(hash(b"optimus.policy.Redeem@1"), 0, until)
        .ok()?
        .ok()?;
    let cliente = RedeemCliente { ep, prazo: until };
    let ok = cliente.redeem(&mut s.buffer, auth, "memory.forget", &digest, badge) == Ok(Ok(()));
    let _ = ostd::cap::delete(ep);
    ok.then_some(auth)
}

/// O vetor de uma consulta, se o codificador está em dia.
fn vetor_da_consulta(
    memoria: &mut Memoria<Pasta>,
    cod: &mut Codificador,
    consulta: &str,
) -> Option<Vetor> {
    cod.querido = true;
    if !memoria.conferido() || !cod.pode() {
        return None;
    }
    cod.vetor(&mut memoria.disco().sessao, consulta, CONSULTA_NS)
        .ok()
}

/// Um passo do índice de significado; `false` se não houve o que fazer.
fn indexa(estado: &mut Estado, cod: &mut Codificador) -> bool {
    let Estado::Aberta(memoria) = estado else {
        return false;
    };
    if !cod.querido || !cod.pode() {
        return false;
    }
    if !memoria.conferido() {
        // Sem o canário ou sem onde gravar o cabeçalho, só mais tarde.
        let v = cod.vetor(&mut memoria.disco().sessao, CANARIO, FUNDO_NS);
        if !v.is_ok_and(|v| memoria.confere(&v).is_ok()) {
            cod.falhou();
        }
        return true;
    }
    let (id, texto) = match memoria.passo() {
        Passo::Nada => return false,
        Passo::Ligado => return true,
        Passo::Codificar(id, texto) => (id, texto.to_string()),
    };
    match cod.vetor(&mut memoria.disco().sessao, &texto, FUNDO_NS) {
        Ok(v) => memoria.indexa(id, &v),
        Err(SemVetor::Texto) => memoria.recusa(id),
        Err(SemVetor::Codificador) => {}
    }
    true
}

/// Os itens do `Recall@1` no objeto do planejador.
struct Lembrar<'m> {
    estado: &'m mut Estado,
    cod: &'m mut Codificador,
}

impl ai::Recall for Lembrar<'_> {
    fn lembrar(
        &mut self,
        _: &ai::Contexto,
        consulta: &str,
        maximo: u8,
        destino: u64,
        capacidade: u32,
    ) -> Result<ai::Achados, AiError> {
        let Estado::Aberta(memoria) = self.estado else {
            return Err(AiError::Unavailable);
        };
        let _ = memoria.expira(agora());
        let capacidade = capacidade.min(MAX_LEMBRANCAS);
        let vetor = vetor_da_consulta(memoria, self.cod, consulta);
        let (bytes, itens, externos) = servico::lembra(
            memoria,
            consulta,
            vetor.as_ref(),
            maximo,
            capacidade as usize,
        );
        if !bytes.is_empty() {
            let len = (bytes.len() as u64).next_multiple_of(4096);
            let objeto = Handle::from_raw(u32::try_from(destino).map_err(|_| AiError::BadRequest)?);
            let mut map = Mapping::new(SELF, objeto, DESTINO_VA, len, ostd::kabi::vm::WRITE)
                .map_err(|_| AiError::BadRequest)?;
            let alvo = map.bytes_mut().and_then(|b| b.get_mut(..bytes.len()));
            alvo.ok_or(AiError::BadRequest)?.copy_from_slice(&bytes);
        }
        Ok(ai::Achados {
            itens,
            externos,
            bytes: u32::try_from(bytes.len()).map_err(|_| AiError::Limit)?,
        })
    }
}

/// O contrato de cada endpoint.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Contrato {
    Memory,
    Recall,
}

/// Atende um pedido de `ep`, se houver até `until`.
fn turno(
    estado: Estado,
    cod: &mut Codificador,
    contrato: Contrato,
    ep: Handle,
    reply: Handle,
    until: u64,
) -> Result<(Estado, bool), Error> {
    let mut estado = estado;
    let rec = match ipc::recv(ep, reply, until) {
        Ok(rec) => rec,
        Err(Error::TimedOut | Error::PeerClosed) => return Ok((estado, false)),
        Err(e) => return Err(e),
    };
    let recebidas = estado.sessao().buffer.get().caps;
    let n = usize::from(rec.msg.info.caps).min(recebidas.len());
    let mut caps = [0u64; 4];
    for (d, c) in caps.iter_mut().zip(recebidas).take(n) {
        *d = u64::from(c);
    }
    let mut corpo = [0; BODY];
    let lido = ipc::copia(&mut estado.sessao().buffer, &rec.msg, &mut corpo);
    let mut saida = [0; BODY];
    let feito = match lido {
        Ok(len) => {
            let corpo = &corpo[..len];
            let chamada = (rec.msg.label, rec.badge, corpo, &caps[..n.min(4)]);
            let (novo, feito) = responde(estado, cod, contrato, chamada, &mut saida);
            estado = novo;
            feito
        }
        Err(_) => None,
    };
    let msg = match feito {
        Some((rotulo, len)) => ipc::monta(&mut estado.sessao().buffer, rotulo, &saida[..len])?,
        None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
    };
    let _ = ipc::send(reply, &msg, 0);
    for &c in &caps[..n.min(4)] {
        apaga(c);
    }
    Ok((estado, true))
}

type Chamada<'a> = (u64, u64, &'a [u8], &'a [u64]);

/// O rótulo e o tamanho da resposta a uma chamada.
fn responde(
    estado: Estado,
    cod: &mut Codificador,
    contrato: Contrato,
    (rotulo, badge, corpo, caps): Chamada<'_>,
    saida: &mut [u8],
) -> (Estado, Option<(u64, usize)>) {
    let (mut estado, motivo) = estado.abre();
    let feito = match contrato {
        Contrato::Recall => {
            let e = ai::Entrada {
                rotulo,
                badge,
                corpo,
                caps,
            };
            let mut s = Lembrar {
                estado: &mut estado,
                cod,
            };
            ai::despacha_recall(&mut s, 2, &e, saida, &mut []).map(|d| (d.rotulo, d.corpo))
        }
        Contrato::Memory => {
            let e = Entrada {
                rotulo,
                badge,
                corpo,
                caps: &[],
            };
            let resgatada = (rotulo >> 32 == u64::from(ID_MEMORY)
                && rotulo & 0xFFFF == FORGET
                && matches!(estado, Estado::Aberta(_)))
            .then(|| resgata(estado.sessao(), corpo, badge))
            .flatten();
            let d: Option<Despacho> = match &mut estado {
                Estado::Aberta(m) => {
                    let vetor = servico::consulta(&e).and_then(|q| vetor_da_consulta(m, cod, &q));
                    servico::atende(m, agora(), resgatada, vetor.as_ref(), &e, saida)
                }
                Estado::Fechada(_) => servico::recusa(motivo.unwrap_or(Erro::Io), &e, saida),
            };
            d.map(|d| (d.rotulo, d.corpo))
        }
    };
    (estado, feito)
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
    let provided = |id: &[u8]| s.boot.provided(hash(id)).map(Handle::from_raw);
    let (Some(memory), Some(recall), Some(dir)) = (
        provided(b"optimus.memory.Memory@1"),
        provided(b"optimus.ai.Recall@1"),
        s.boot.folder(hash(b"/data/ai")).map(Handle::from_raw),
    ) else {
        ostd::debug::print("ai-memory: falhou: descritor sem os endpoints ou a pasta");
        ostd::thread::exit()
    };
    let Some(mut pasta) = Pasta::nova(s, dir, quota) else {
        ostd::debug::print("ai-memory: falhou: cota");
        ostd::thread::exit()
    };
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let ready = pasta.sessao.ready().is_ok();
    let (Ok(reply), true) = (reply, ready) else {
        ostd::debug::print("ai-memory: não partiu");
        ostd::thread::exit()
    };
    let mut estado = Estado::Fechada(pasta);
    let mut cod = Codificador::novo(quota);
    let mut indexando = false;
    loop {
        let r = turno(estado, &mut cod, Contrato::Recall, recall, reply, POLL);
        let Ok((novo, ocupado)) = r else {
            ostd::thread::exit()
        };
        let until = if ocupado {
            POLL
        } else {
            let espera = if indexando { INDICE_NS } else { IDLE_NS };
            ostd::time::now_ns().saturating_add(espera)
        };
        let r = turno(novo, &mut cod, Contrato::Memory, memory, reply, until);
        let Ok((novo, _)) = r else {
            ostd::thread::exit()
        };
        estado = novo;
        indexando = indexa(&mut estado, &mut cod);
    }
}
