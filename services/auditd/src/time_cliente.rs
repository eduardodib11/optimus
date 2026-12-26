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

/// Enumeração `TimeError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeError(pub u8);

impl TimeError {
    /// Variante `Unavailable`.
    pub const Unavailable: TimeError = TimeError(0);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<TimeError> {
        match v {
            0 => Some(TimeError(v)),
            _ => None,
        }
    }
}

/// Struct `WallTime`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WallTime {
    /// Campo `utc`.
    pub utc: i64,
    /// Campo `mono_ns`.
    pub mono_ns: u64,
    /// Campo `uncertainty_ns`.
    pub uncertainty_ns: u64,
    /// Campo `synced`.
    pub synced: bool,
}

fn enc_wall_time(w: &mut Writer<'_>, v: &WallTime, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.i64(v.utc)?;
    w.seek(base + 8);
    w.u64(v.mono_ns)?;
    w.seek(base + 16);
    w.u64(v.uncertainty_ns)?;
    w.seek(base + 24);
    w.bool(v.synced)?;
    Ok(())
}

/// Cliente da interface `Clock` (T-345).
pub struct ClockCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl ClockCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `now` (ordinal 0).
    pub fn now(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<WallTime, TimeError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_clock_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 32];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x940B166500000000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_clock_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_clock_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_clock_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_clock_0(corpo: &[u8]) -> Result<WallTime, Error> {
    let mut r = Reader::new(corpo, 32)?;
    let v = WallTime {
        utc: r.i64()?,
        mono_ns: r.u64()?,
        uncertainty_ns: r.u64()?,
        synced: r.bool()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_clock_0(corpo: &[u8]) -> Result<TimeError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TimeError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
