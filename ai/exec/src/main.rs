//! O serviço `ai-exec` (T-841; ADR 0081): `optimus.ai.Exec@1` para o
//! `ai-router`. Uma thread atende o endpoint ([`frente`]) e a inicial conduz um
//! pedido por vez pela biblioteca ([`ai_exec`]) sobre os serviços do sistema
//! ([`servicos`]).
//!
//! O estado de um pedido só existe aqui: se o processo cai no meio de um plano,
//! o que reinicia não o retoma nem repete um passo (ADR 0081, item 8).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

#[path = "../../../services/policyd/src/audit_cliente.rs"]
mod audit_cliente;
#[path = "../../../services/auditd/src/envio.rs"]
mod envio;
mod frente;
#[path = "../../../services/polcli/src/policy_cliente.rs"]
mod policy_cliente;
mod servicos;

use alloc::sync::Arc;
use alloc::vec::Vec;

use ai_exec::ciclo::Condutor;
use ai_exec::mundo::Mundo;
use ai_exec::painel;
use oai::servidor::AiError;
use ostd::ipc::Buffer;
use ostd::kabi::{Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::sync::Mutex;
use ostd::thread;
use ostd::vm::{Mapping, SELF};

use frente::Caixa;
use servicos::Servicos;

ostd::entry!(main);

const PAGINA: u64 = 4096;
/// O buffer de IPC da thread que atende.
const BUFFER_VA: u64 = 0x35_0000_0000;
/// A mesma do manifesto.
const PRIORIDADE: u8 = 130;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// De quanto em quanto tempo tentar gravar um registro que ficou para trás.
const VOLTA_NS: u64 = 1_000_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn apaga(caps: &[Handle]) {
    for &c in caps {
        let _ = ostd::cap::delete(c);
    }
}

/// Copia os `len` primeiros bytes de `obj`, mapeado por um instante em `va`.
fn le_objeto(obj: Handle, va: u64, len: usize) -> Result<Vec<u8>, AiError> {
    if len == 0 {
        return Ok(Vec::new());
    }
    let paginas = (len as u64).next_multiple_of(PAGINA);
    let map = Mapping::new(SELF, obj, va, paginas, 0).map_err(|_| AiError::BadRequest)?;
    let bytes = map.bytes().get(..len).ok_or(AiError::BadRequest)?;
    Ok(Vec::from(bytes))
}

/// Põe a thread do `Exec@1` no ar.
fn atende(s: &Session, quota: Handle, caixa: Arc<Mutex<Caixa>>, sinal: Handle) -> Option<()> {
    let ep = Handle::from_raw(s.boot.provided(hash(b"optimus.ai.Exec@1"))?);
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0).ok()?;
    let builder = thread::Builder::new().priority(PRIORIDADE);
    let nova = builder.spawn(move || {
        if let Ok(mut buffer) = Buffer::new(quota, SELF, Handle::from_raw(0), BUFFER_VA) {
            frente::atende(ep, reply, &mut buffer, caixa, sinal);
        }
        // Sem o endpoint o serviço acabou, com ou sem pedido em curso.
        thread::exit_group(0)
    });
    nova.ok().map(drop)
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        thread::exit()
    };
    let caps = s.boot.caps();
    if let Some(c) = caps
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let caixa = Arc::new(Mutex::new(Caixa::default()));
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0);
    let timer = ostd::cap::create(quota, ObjectType::Timer, 0);
    let (Ok(ntfy), Ok(timer)) = (ntfy, timer) else {
        ostd::debug::print("ai-exec: não partiu: cota");
        thread::exit()
    };
    let vida = s.badge().map_or(1, |b| u32::try_from(b >> 32).unwrap_or(1));
    let reiniciou = vida > 1;
    let partiu = atende(&s, quota, caixa.clone(), ntfy).is_some() && s.ready().is_ok();
    if !partiu {
        ostd::debug::print("ai-exec: não partiu");
        let _ = thread::exit_group(1);
    }
    let mut servicos = Servicos::novo(s, quota, caixa.clone(), ntfy, timer);
    if reiniciou {
        ostd::debug::print("ai-exec: reiniciou, sem retomar pedido");
        servicos.mostra(&painel::aviso(
            "ai-exec",
            "Assistente reiniciado",
            "O assistente parou e voltou. Se havia um pedido em curso, ele não terminou e não \
             será repetido: confira o que já foi feito antes de pedir de novo.",
        ));
    }
    let mut condutor = Condutor::da_vida(vida);
    loop {
        let proximo = caixa.lock().proximo();
        if let Some(pedido) = proximo {
            servicos.comeca();
            condutor.atende(&mut servicos, &pedido);
            caixa.lock().terminou();
        } else if servicos.deve_registro() {
            servicos.dorme(VOLTA_NS);
            servicos.descarrega();
        } else if !servicos.espera() {
            let _ = thread::exit_group(0);
        }
    }
}
