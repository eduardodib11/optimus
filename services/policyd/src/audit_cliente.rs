// Gerado pelo oidlc a partir do arquivo .oidl. Não edite à mão.
//
// Cliente de IPC (T-345): cada chamada usa `ostd::ipc::call_corpo`.

#![allow(
    unused_parens,
    unused_variables,
    dead_code,
    clippy::double_parens,
    clippy::unreadable_literal,
    clippy::many_single_char_names,
    clippy::doc_markdown,
    clippy::unnecessary_wraps,
    clippy::too_many_arguments,
    clippy::trivially_copy_pass_by_ref,
    clippy::manual_let_else,
    clippy::elidable_lifetime_names,
    clippy::needless_lifetimes,
    clippy::explicit_auto_deref,
    clippy::needless_pass_by_value,
    clippy::match_single_binding,
    clippy::manual_range_patterns,
    clippy::identity_op,
    non_upper_case_globals,
    reason = "código gerado: estilo e campos que um serviço pode não usar"
)]

use oidl_rt::{Error, Reader, Writer};

/// Erro de codificação ou decodificação vira erro de IPC.
fn erro_oidl(_: Error) -> ostd::kabi::Error {
    ostd::kabi::Error::InvalidArgument
}

/// Enumeração `Verdict`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict(pub u8);

impl Verdict {
    /// Variante `Free`.
    pub const Free: Verdict = Verdict(0);
    /// Variante `Asked`.
    pub const Asked: Verdict = Verdict(1);
    /// Variante `Granted`.
    pub const Granted: Verdict = Verdict(2);
    /// Variante `Denied`.
    pub const Denied: Verdict = Verdict(3);
    /// Variante `Misused`.
    pub const Misused: Verdict = Verdict(4);
    /// Variante `Done`.
    pub const Done: Verdict = Verdict(5);
    /// Variante `Failed`.
    pub const Failed: Verdict = Verdict(6);
    /// Variante `Unknown`.
    pub const Unknown: Verdict = Verdict(7);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Verdict> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 => Some(Verdict(v)),
            _ => None,
        }
    }
}

/// Enumeração `AuditError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditError(pub u8);

impl AuditError {
    /// Variante `Unavailable`.
    pub const Unavailable: AuditError = AuditError(0);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<AuditError> {
        match v {
            0 => Some(AuditError(v)),
            _ => None,
        }
    }
}

/// Cliente da interface `Audit` (T-345).
pub struct AuditCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl AuditCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `append` (ordinal 0).
    pub fn append(
        &self,
        buf: &mut ostd::ipc::Buffer,
        at: u64,
        caller: u64,
        request: u64,
        tool: &str,
        verdict: Verdict,
        reason: u8,
        labels: u8,
        hash: &[u8],
        summary: &str,
    ) -> Result<Result<u64, AuditError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 792];
        let n = codifica_audit_0(
            &mut pedido,
            &at,
            &caller,
            &request,
            &tool,
            &verdict,
            &reason,
            &labels,
            &hash,
            &summary,
        )
        .map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x55FE8EC100010000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_audit_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_audit_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_audit_0(
    saida: &mut [u8],
    at: &u64,
    caller: &u64,
    request: &u64,
    tool: &&str,
    verdict: &Verdict,
    reason: &u8,
    labels: &u8,
    hash: &&[u8],
    summary: &&str,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 56)?;
    w.seek(0);
    w.u64((*at))?;
    w.seek(8);
    w.u64((*caller))?;
    w.seek(16);
    w.u64((*request))?;
    w.seek(24);
    w.string((*tool), 63)?;
    w.seek(32);
    w.u8((verdict).0)?;
    w.seek(33);
    w.u8((*reason))?;
    w.seek(34);
    w.u8((*labels))?;
    let off1 = {
        w.seek(36);
        w.vec((*hash).len(), 1, 32)?
    };
    for (i1, el) in (*hash).iter().enumerate() {
        let at2 = off1 + i1 * 1;
        w.seek(at2);
        w.u8((*el))?;
    }
    w.seek(44);
    w.string((*summary), 640)?;
    Ok(w.finish())
}

fn decodifica_ok_audit_0(corpo: &[u8]) -> Result<u64, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = r.u64()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_audit_0(corpo: &[u8]) -> Result<AuditError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AuditError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
