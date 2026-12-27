//! O caminho do `ai-exec` e do `fetchd` até o `auditd` (T-885), incluído pelos
//! dois binários. Quem inclui traz o `audit_cliente` na raiz da crate.

use auditd::acoes::{Acao, Resumo};
use ostd::svc::Session;

use crate::audit_cliente::{AuditCliente, Verdict};

/// Quanto esperar o `svcmgr` dar o endpoint.
const LIGA_NS: u64 = 200_000_000;
/// Quanto esperar o `auditd` confirmar. Folgado: sem resposta não se sabe se
/// ficou, e o registro é mandado de novo (sob emulação um `append` passa de
/// 3 s).
const GRAVA_NS: u64 = 10_000_000_000;

/// Grava `acao`; `true` só com o registro confirmado.
pub fn envia(s: &mut Session, acao: &Acao) -> bool {
    let h = optcrypt::blake3::hash(b"optimus.audit.Audit@1");
    let id = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
    let ate = ostd::time::now_ns().saturating_add(LIGA_NS);
    // O endpoint é pedido a cada vez: nunca é o de um `auditd` que já caiu.
    let Some(ep) = s.connect_svc_until(id, 0, ate).ok().and_then(Result::ok) else {
        return false;
    };
    let cliente = AuditCliente {
        ep,
        prazo: ostd::time::now_ns().saturating_add(GRAVA_NS),
    };
    let mut resumo = Resumo::default();
    let r = cliente.append(
        &mut s.buffer,
        acao.at,
        acao.caller,
        acao.request,
        acao.tool,
        Verdict(acao.verdict()),
        acao.reason(),
        acao.labels,
        &acao.hash,
        acao.resumo(&mut resumo),
    );
    let _ = ostd::cap::delete(ep);
    matches!(r, Ok(Ok(_)))
}
