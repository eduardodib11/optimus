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

/// Enumeração `TlsError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlsError(pub u8);

impl TlsError {
    /// Variante `Denied`.
    pub const Denied: TlsError = TlsError(0);
    /// Variante `Limit`.
    pub const Limit: TlsError = TlsError(1);
    /// Variante `Quota`.
    pub const Quota: TlsError = TlsError(2);
    /// Variante `BadRequest`.
    pub const BadRequest: TlsError = TlsError(3);
    /// Variante `NoRoute`.
    pub const NoRoute: TlsError = TlsError(4);
    /// Variante `Busy`.
    pub const Busy: TlsError = TlsError(5);
    /// Variante `ClockUnsynced`.
    pub const ClockUnsynced: TlsError = TlsError(6);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<TlsError> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 => Some(TlsError(v)),
            _ => None,
        }
    }
}

/// Cliente da interface `Tls` (T-345).
pub struct TlsCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl TlsCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `open` (ordinal 0).
    pub fn open(
        &self,
        buf: &mut ostd::ipc::Buffer,
        net: ostd::kabi::Handle,
        rx: ostd::kabi::Handle,
        wake: ostd::kabi::Handle,
        ip: u32,
        port: u16,
        name: &str,
        pin: &str,
    ) -> Result<Result<u32, TlsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 344];
        let n = codifica_tls_0(&mut pedido, &ip, &port, &name, &pin).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0xB493C25D00000000,
            &pedido[..n],
            &[net, rx, wake],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_tls_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_tls_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `tx_ring` (ordinal 1).
    pub fn tx_ring(
        &self,
        buf: &mut ostd::ipc::Buffer,
        conn: u32,
    ) -> Result<Result<ostd::kabi::Handle, TlsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_tls_1(&mut pedido, &conn).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xB493C25D00000001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_tls_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `tx_signal` (ordinal 2).
    pub fn tx_signal(
        &self,
        buf: &mut ostd::ipc::Buffer,
        conn: u32,
    ) -> Result<Result<ostd::kabi::Handle, TlsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_tls_2(&mut pedido, &conn).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xB493C25D00000002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_tls_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `close` (ordinal 3).
    pub fn close(
        &self,
        buf: &mut ostd::ipc::Buffer,
        conn: u32,
    ) -> Result<Result<(), TlsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_tls_3(&mut pedido, &conn).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xB493C25D00000003,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_tls_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_tls_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_tls_0(
    saida: &mut [u8],
    ip: &u32,
    port: &u16,
    name: &&str,
    pin: &&str,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 24)?;
    w.seek(0);
    w.u32((*ip))?;
    w.seek(4);
    w.u16((*port))?;
    w.seek(8);
    w.string((*name), 253)?;
    w.seek(16);
    w.string((*pin), 64)?;
    Ok(w.finish())
}

fn decodifica_ok_tls_0(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_tls_0(corpo: &[u8]) -> Result<TlsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TlsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_tls_1(saida: &mut [u8], conn: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*conn))?;
    Ok(w.finish())
}

fn decodifica_ok_tls_1(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_tls_1(corpo: &[u8]) -> Result<TlsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TlsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_tls_2(saida: &mut [u8], conn: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*conn))?;
    Ok(w.finish())
}

fn decodifica_ok_tls_2(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_tls_2(corpo: &[u8]) -> Result<TlsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TlsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_tls_3(saida: &mut [u8], conn: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*conn))?;
    Ok(w.finish())
}

fn decodifica_ok_tls_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_tls_3(corpo: &[u8]) -> Result<TlsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TlsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
