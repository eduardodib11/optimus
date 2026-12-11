// Gerado pelo oidlc a partir do arquivo .oidl. Não edite à mão.
//
// Layout e formato de fio: ADR 0033. Usa só `oidl_rt` e `core`.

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
    unused_assignments,
    reason = "código gerado: estilo e campos que um serviço pode não usar"
)]

use oidl_rt::{Error, Reader, Writer};

/// Contexto de uma chamada: o badge do remetente (ADR 0027).
pub struct Contexto {
    /// Badge do endpoint que chamou.
    pub badge: u64,
}

/// Mensagem recebida.
pub struct Entrada<'a> {
    /// Rótulo de 64 bits (ADR 0033, seção 2).
    pub rotulo: u64,
    /// Badge do remetente.
    pub badge: u64,
    /// Corpo recebido.
    pub corpo: &'a [u8],
    /// Capabilities recebidas, na ordem dos `handle` dos parâmetros.
    pub caps: &'a [u64],
}

/// Resposta a ser enviada: rótulo, bytes do corpo e capabilities.
pub struct Despacho {
    /// Rótulo da resposta.
    pub rotulo: u64,
    /// Bytes escritos no buffer de saída.
    pub corpo: usize,
    /// Capabilities escritas em `caps_out`.
    pub caps: usize,
}

const fn rotulo_resposta(tipo: u8, codigo: u16) -> u64 {
    ((tipo as u64 & 0b11) << 62) | codigo as u64
}

/// Erro de protocolo (ADR 0033, seção 2): 1 UnknownInterface, 2 UnknownMethod,
/// 3 VersionTooOld, 4 BadMessage, 5 TooLarge.
fn protocolo(codigo: u16) -> Option<Despacho> {
    Some(Despacho {
        rotulo: rotulo_resposta(2, codigo),
        corpo: 0,
        caps: 0,
    })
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

/// Identificador da interface `Tls` (ADR 0033, seção 2).
pub const ID_TLS: u32 = 0xB493C25D;

/// Interface `Tls`: implemente para servir.
pub trait Tls {
    /// Método `open` (ordinal 0).
    fn open(
        &mut self,
        ctx: &Contexto,
        net: u64,
        rx: u64,
        wake: u64,
        ip: u32,
        port: u16,
        name: &str,
        pin: &str,
    ) -> Result<u32, TlsError>;
    /// Método `tx_ring` (ordinal 1).
    fn tx_ring(&mut self, ctx: &Contexto, conn: u32) -> Result<u64, TlsError>;
    /// Método `tx_signal` (ordinal 2).
    fn tx_signal(&mut self, ctx: &Contexto, conn: u32) -> Result<u64, TlsError>;
    /// Método `close` (ordinal 3).
    fn close(&mut self, ctx: &Contexto, conn: u32) -> Result<(), TlsError>;
}

fn pedido_tls_0<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u64, u64, u64, u32, u16, &'a str, &'a str), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
        r.u16()?,
        r.string(253)?,
        r.string(64)?,
    ))
}

fn resp_ok_tls_0(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_tls_0(saida: &mut [u8], v: &TlsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_tls_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_tls_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_tls_1(saida: &mut [u8], v: &TlsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_tls_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_tls_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_tls_2(saida: &mut [u8], v: &TlsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_tls_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_tls_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_tls_3(saida: &mut [u8], v: &TlsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Tls`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_tls<S: Tls>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_TLS {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if e.corpo.len() as u64 > 344 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 24) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_net, p_rx, p_wake, p_ip, p_port, p_name, p_pin) =
                match pedido_tls_0(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.open(&ctx, p_net, p_rx, p_wake, p_ip, p_port, p_name, p_pin) {
                Ok(x) => match resp_ok_tls_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_tls_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        1 => {
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_conn,) = match pedido_tls_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.tx_ring(&ctx, p_conn) {
                Ok(x) => {
                    if caps_out.is_empty() {
                        return protocolo(5);
                    }
                    caps_out[0] = x;
                    match resp_ok_tls_1(saida) {
                        Ok(n) => Some(Despacho {
                            rotulo: rotulo_resposta(0, 0),
                            corpo: n,
                            caps: 1,
                        }),
                        Err(_) => protocolo(5),
                    }
                }
                Err(x) => match resp_err_tls_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_conn,) = match pedido_tls_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.tx_signal(&ctx, p_conn) {
                Ok(x) => {
                    if caps_out.is_empty() {
                        return protocolo(5);
                    }
                    caps_out[0] = x;
                    match resp_ok_tls_2(saida) {
                        Ok(n) => Some(Despacho {
                            rotulo: rotulo_resposta(0, 0),
                            corpo: n,
                            caps: 1,
                        }),
                        Err(_) => protocolo(5),
                    }
                }
                Err(x) => match resp_err_tls_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        3 => {
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_conn,) = match pedido_tls_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.close(&ctx, p_conn) {
                Ok(()) => match resp_ok_tls_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_tls_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        _ => protocolo(2),
    }
}

/// Despacho pelo caminho de registradores (T-345 parte 3): atende os
/// métodos que cabem em seis palavras. Os outros devolvem `None` e vão pelo
/// despacho de bytes.
pub fn despacha_tls_palavras<S: Tls>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_TLS {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
