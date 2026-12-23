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

/// Enumeração `RegionKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionKind(pub u8);

impl RegionKind {
    /// Variante `Heap`.
    pub const Heap: RegionKind = RegionKind(0);
    /// Variante `Stack`.
    pub const Stack: RegionKind = RegionKind(1);
    /// Variante `Anon`.
    pub const Anon: RegionKind = RegionKind(2);
    /// Variante `Cache`.
    pub const Cache: RegionKind = RegionKind(3);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<RegionKind> {
        match v {
            0 | 1 | 2 | 3 => Some(RegionKind(v)),
            _ => None,
        }
    }
}

/// Enumeração `MemError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemError(pub u8);

impl MemError {
    /// Variante `AccessDenied`.
    pub const AccessDenied: MemError = MemError(0);
    /// Variante `InvalidArgument`.
    pub const InvalidArgument: MemError = MemError(1);
    /// Variante `TooMany`.
    pub const TooMany: MemError = MemError(2);
    /// Variante `Busy`.
    pub const Busy: MemError = MemError(3);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<MemError> {
        match v {
            0 | 1 | 2 | 3 => Some(MemError(v)),
            _ => None,
        }
    }
}

/// Cliente da interface `Mem` (T-345).
pub struct MemCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
}

impl MemCliente {
    /// Cliente para `ep`.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep }
    }
    /// Método `manage` (ordinal 0).
    pub fn manage(
        &self,
        buf: &mut ostd::ipc::Buffer,
        object: ostd::kabi::Handle,
        base: u64,
        len: u64,
        kind: RegionKind,
        max_compressed: u64,
    ) -> Result<Result<u32, MemError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 32];
        let n =
            codifica_mem_0(&mut pedido, &base, &len, &kind, &max_compressed).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0xAA50A92100000000,
            &pedido[..n],
            &[object],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_mem_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_mem_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `unmanage` (ordinal 1).
    pub fn unmanage(
        &self,
        buf: &mut ostd::ipc::Buffer,
        id: u32,
    ) -> Result<Result<(), MemError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_mem_1(&mut pedido, &id).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xAA50A92100000001,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_mem_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_mem_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_mem_0(
    saida: &mut [u8],
    base: &u64,
    len: &u64,
    kind: &RegionKind,
    max_compressed: &u64,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 32)?;
    w.seek(0);
    w.u64((*base))?;
    w.seek(8);
    w.u64((*len))?;
    w.seek(16);
    w.u8((kind).0)?;
    w.seek(24);
    w.u64((*max_compressed))?;
    Ok(w.finish())
}

fn decodifica_ok_mem_0(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_mem_0(corpo: &[u8]) -> Result<MemError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = MemError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_mem_1(saida: &mut [u8], id: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*id))?;
    Ok(w.finish())
}

fn decodifica_ok_mem_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_mem_1(corpo: &[u8]) -> Result<MemError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = MemError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
