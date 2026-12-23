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

/// Enumeração `SocketError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SocketError(pub u8);

impl SocketError {
    /// Variante `Denied`.
    pub const Denied: SocketError = SocketError(0);
    /// Variante `Limit`.
    pub const Limit: SocketError = SocketError(1);
    /// Variante `Quota`.
    pub const Quota: SocketError = SocketError(2);
    /// Variante `BadRequest`.
    pub const BadRequest: SocketError = SocketError(3);
    /// Variante `NoRoute`.
    pub const NoRoute: SocketError = SocketError(4);
    /// Variante `Busy`.
    pub const Busy: SocketError = SocketError(5);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<SocketError> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 => Some(SocketError(v)),
            _ => None,
        }
    }
}

/// Struct `DnsUpstream`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DnsUpstream {
    /// Campo `ip`.
    pub ip: u32,
    /// Campo `port`.
    pub port: u16,
}

fn enc_dns_upstream(w: &mut Writer<'_>, v: &DnsUpstream, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u32(v.ip)?;
    w.seek(base + 4);
    w.u16(v.port)?;
    Ok(())
}

/// Cliente da interface `Socket` (T-345).
pub struct SocketCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
}

impl SocketCliente {
    /// Cliente para `ep`.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep }
    }
    /// Método `open` (ordinal 0).
    pub fn open(
        &self,
        buf: &mut ostd::ipc::Buffer,
        proto: u8,
        rx: ostd::kabi::Handle,
        wake: ostd::kabi::Handle,
    ) -> Result<Result<u32, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_0(&mut pedido, &proto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0xEA972EB300020000,
            &pedido[..n],
            &[rx, wake],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `tx_ring` (ordinal 1).
    pub fn tx_ring(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sock: u32,
    ) -> Result<Result<ostd::kabi::Handle, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_1(&mut pedido, &sock).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020001,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_socket_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `tx_signal` (ordinal 2).
    pub fn tx_signal(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sock: u32,
    ) -> Result<Result<ostd::kabi::Handle, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_2(&mut pedido, &sock).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020002,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_socket_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `connect` (ordinal 3).
    pub fn connect(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sock: u32,
        ip: u32,
        port: u16,
    ) -> Result<Result<(), SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 16];
        let n = codifica_socket_3(&mut pedido, &sock, &ip, &port).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020003,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `close` (ordinal 4).
    pub fn close(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sock: u32,
    ) -> Result<Result<(), SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_4(&mut pedido, &sock).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020004,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_4(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_4(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `listen` (ordinal 5).
    pub fn listen(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sock: u32,
        port: u16,
    ) -> Result<Result<(), SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_5(&mut pedido, &sock, &port).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020005,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_5(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_5(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `connect_name` (ordinal 6).
    pub fn connect_name(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sock: u32,
        name: &str,
        port: u16,
    ) -> Result<Result<(), SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 80];
        let n = codifica_socket_6(&mut pedido, &sock, &name, &port).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020006,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_6(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_6(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `accept` (ordinal 7).
    pub fn accept(
        &self,
        buf: &mut ostd::ipc::Buffer,
        listener: u32,
        sock: u32,
    ) -> Result<Result<(), SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_7(&mut pedido, &listener, &sock).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020007,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_7(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_7(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `attach_dns` (ordinal 8).
    pub fn attach_dns(
        &self,
        buf: &mut ostd::ipc::Buffer,
        queries: ostd::kabi::Handle,
        wake: ostd::kabi::Handle,
    ) -> Result<Result<u32, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_socket_8(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0xEA972EB300020008,
            &pedido[..n],
            &[queries, wake],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_8(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_socket_8(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `dns_ring` (ordinal 9).
    pub fn dns_ring(
        &self,
        buf: &mut ostd::ipc::Buffer,
        link: u32,
    ) -> Result<Result<ostd::kabi::Handle, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_9(&mut pedido, &link).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB300020009,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_socket_9(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `dns_signal` (ordinal 10).
    pub fn dns_signal(
        &self,
        buf: &mut ostd::ipc::Buffer,
        link: u32,
    ) -> Result<Result<ostd::kabi::Handle, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_socket_10(&mut pedido, &link).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB30002000A,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(
                decodifica_err_socket_10(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `dns_upstream` (ordinal 11).
    pub fn dns_upstream(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<DnsUpstream, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_socket_11(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB30002000B,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_11(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_socket_11(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `dns_name` (ordinal 12).
    pub fn dns_name(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<oidl_rt::Bytes<63>, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_socket_12(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 72];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB30002000C,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_12(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_socket_12(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `dns_pin` (ordinal 13).
    pub fn dns_pin(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<oidl_rt::Bytes<32>, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_socket_13(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 40];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xEA972EB30002000D,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_13(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_socket_13(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `open_for` (ordinal 14).
    pub fn open_for(
        &self,
        buf: &mut ostd::ipc::Buffer,
        proto: u8,
        rx: ostd::kabi::Handle,
        wake: ostd::kabi::Handle,
        holder: u64,
    ) -> Result<Result<u32, SocketError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 16];
        let n = codifica_socket_14(&mut pedido, &proto, &holder).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0xEA972EB30002000E,
            &pedido[..n],
            &[rx, wake],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_socket_14(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_socket_14(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }
}

fn codifica_socket_0(saida: &mut [u8], proto: &u8) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 1)?;
    w.seek(0);
    w.u8((*proto))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_0(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_socket_0(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_1(saida: &mut [u8], sock: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*sock))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_1(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_socket_1(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_2(saida: &mut [u8], sock: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*sock))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_2(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_socket_2(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_3(saida: &mut [u8], sock: &u32, ip: &u32, port: &u16) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.u32((*sock))?;
    w.seek(4);
    w.u32((*ip))?;
    w.seek(8);
    w.u16((*port))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_socket_3(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_4(saida: &mut [u8], sock: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*sock))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_4(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_socket_4(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_5(saida: &mut [u8], sock: &u32, port: &u16) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.u32((*sock))?;
    w.seek(4);
    w.u16((*port))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_5(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_socket_5(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_6(
    saida: &mut [u8],
    sock: &u32,
    name: &&str,
    port: &u16,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.u32((*sock))?;
    w.seek(4);
    w.string((*name), 64)?;
    w.seek(12);
    w.u16((*port))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_6(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_socket_6(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_7(saida: &mut [u8], listener: &u32, sock: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.u32((*listener))?;
    w.seek(4);
    w.u32((*sock))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_7(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_socket_7(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_8(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_socket_8(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_socket_8(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_9(saida: &mut [u8], link: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*link))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_9(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_socket_9(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_10(saida: &mut [u8], link: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*link))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_10(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_socket_10(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_11(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_socket_11(corpo: &[u8]) -> Result<DnsUpstream, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = DnsUpstream {
        ip: r.u32()?,
        port: r.u16()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_socket_11(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_12(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_socket_12(corpo: &[u8]) -> Result<oidl_rt::Bytes<63>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<63>::from_slice(r.bytes(63)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_socket_12(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_13(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_socket_13(corpo: &[u8]) -> Result<oidl_rt::Bytes<32>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<32>::from_slice(r.bytes(32)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_socket_13(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_socket_14(saida: &mut [u8], proto: &u8, holder: &u64) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.u8((*proto))?;
    w.seek(8);
    w.u64((*holder))?;
    Ok(w.finish())
}

fn decodifica_ok_socket_14(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_socket_14(corpo: &[u8]) -> Result<SocketError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SocketError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
