//! A `ferramenta`: faz com a autorização o que o `optfs`, o `fetchd` e o
//! `ai-memory` farão (ADR 0086, item 3). Só executa depois de o `policyd`
//! aceitar o resgate do pedido que chegou.

use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::svc::Session;

use crate::policy_cliente::RedeemCliente;
use crate::{CALL_NS, Method, TOOL, hash};

/// Quanto esperar o `policyd`: mais do que ele pode levar preso ao `displayd`.
const REDEEM_NS: u64 = 10_000_000_000;
/// Rótulo da recusa.
const REFUSED: u64 = 1 << 62;

/// O `policyd` autoriza `tool` com o corpo `body`, pedido por `caller`? Sem
/// `policyd`, não.
fn allowed(s: &mut Session, tool: &str, body: &[u8], caller: u64) -> bool {
    let until = ostd::time::now_ns().saturating_add(CALL_NS);
    let Ok(Ok(ep)) = s.connect_svc_until(hash(b"optimus.policy.Redeem@1"), 0, until) else {
        ostd::debug::print("ferramenta: sem policyd");
        return false;
    };
    let auth = body.first_chunk().map(|b| u64::from_le_bytes(*b));
    let ok = auth
        .zip(policyd::args_hash(body))
        .is_some_and(|(auth, hash)| {
            // Sem resposta no prazo, a ação é negada (ADR 0086, item 7).
            let prazo = ostd::time::now_ns().saturating_add(REDEEM_NS);
            let redeem = RedeemCliente { ep, prazo };
            redeem.redeem(&mut s.buffer, auth, tool, &hash, caller) == Ok(Ok(()))
        });
    let _ = ostd::cap::delete(ep);
    ok
}

/// Atende para sempre.
pub fn run(s: &mut Session) {
    let provided = s.boot.provided(hash(TOOL)).zip(s.boot.quota());
    let Some((ep, quota)) = provided else {
        ostd::debug::print("ferramenta: falhou: descritor");
        return;
    };
    let quota = Handle::from_raw(quota);
    let Ok(reply) = ostd::cap::create(quota, ObjectType::Reply, 0) else {
        ostd::debug::print("ferramenta: falhou: cota");
        return;
    };
    let (mut note, mut done) = (0, false);
    loop {
        let mut body = [0; 64];
        let rec = match ipc::recv(Handle::from_raw(ep), reply, 0) {
            Ok(rec) => rec,
            Err(Error::PeerClosed | Error::TimedOut) => continue,
            Err(_) => return,
        };
        let len = ipc::copia(&mut s.buffer, &rec.msg, &mut body).unwrap_or(0);
        let body = &body[..len];
        let label = rec.msg.label;
        let answer = if let Some(tool) = tool(label) {
            if allowed(s, tool, body, rec.badge) {
                ostd::debug::print_fmt(format_args!("ferramenta: executou {tool}"));
                Some(0)
            } else {
                None
            }
        } else if label == Method::Leave as u64 {
            (note, done) = (
                body.first_chunk().map_or(0, |b| u64::from_le_bytes(*b)),
                false,
            );
            Some(0)
        } else if label == Method::Take as u64 {
            // O `hostil` lê o próprio recado para saber se o `vizinho` acabou.
            Some(if done { u64::MAX } else { note })
        } else {
            done = true;
            Some(0)
        };
        let msg = match answer {
            Some(v) => Message::new(0, &[v]),
            None => Message::new(REFUSED, &[]),
        };
        let _ = ipc::send(reply, &msg, 0);
    }
}

const fn tool(label: u64) -> Option<&'static str> {
    if label == Method::Trash as u64 {
        Some("files.trash")
    } else if label == Method::Forever as u64 {
        Some("files.delete_forever")
    } else {
        None
    }
}
