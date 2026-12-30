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

/// Conjunto de bits `Origin`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin(pub u8);

impl Origin {
    /// Bit `User`.
    pub const User: Origin = Origin(1);
    /// Bit `System`.
    pub const System: Origin = Origin(2);
    /// Bit `Local`.
    pub const Local: Origin = Origin(4);
    /// Bit `External`.
    pub const External: Origin = Origin(8);
    /// Bit `Ai`.
    pub const Ai: Origin = Origin(16);
    /// Converte o valor de fio; `None` se houver bit não declarado.
    pub const fn from_raw(v: u8) -> Option<Origin> {
        if v as u64 & !31u64 == 0 {
            Some(Origin(v))
        } else {
            None
        }
    }
}

/// Enumeração `Denial`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Denial(pub u8);

impl Denial {
    /// Variante `UnknownTool`.
    pub const UnknownTool: Denial = Denial(0);
    /// Variante `BadArgs`.
    pub const BadArgs: Denial = Denial(1);
    /// Variante `Rule`.
    pub const Rule: Denial = Denial(2);
    /// Variante `User`.
    pub const User: Denial = Denial(3);
    /// Variante `Limit`.
    pub const Limit: Denial = Denial(4);
    /// Variante `NoDisplay`.
    pub const NoDisplay: Denial = Denial(5);
    /// Variante `NoAudit`.
    pub const NoAudit: Denial = Denial(6);
    /// Variante `Busy`.
    pub const Busy: Denial = Denial(7);
    /// Variante `BadRequest`.
    pub const BadRequest: Denial = Denial(8);
    /// Variante `NotSaved`.
    pub const NotSaved: Denial = Denial(9);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Denial> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 => Some(Denial(v)),
            _ => None,
        }
    }
}

/// Enumeração `RedeemError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RedeemError(pub u8);

impl RedeemError {
    /// Variante `Denied`.
    pub const Denied: RedeemError = RedeemError(0);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<RedeemError> {
        match v {
            0 => Some(RedeemError(v)),
            _ => None,
        }
    }
}

/// Struct `Ticket`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    /// Campo `auth`.
    pub auth: u64,
    /// Campo `waiting`.
    pub waiting: bool,
}

fn enc_ticket(w: &mut Writer<'_>, v: &Ticket, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u64(v.auth)?;
    w.seek(base + 8);
    w.bool(v.waiting)?;
    Ok(())
}

/// Identificador da interface `Policy` (ADR 0033, seção 2).
pub const ID_POLICY: u32 = 0x0FBD67F4;

/// Interface `Policy`: implemente para servir.
pub trait Policy {
    /// Método `authorize` (ordinal 0).
    fn authorize(
        &mut self,
        ctx: &Contexto,
        request: u64,
        tool: &str,
        args: &[u8],
        labels: &[u8],
        context: Origin,
    ) -> Result<Ticket, Denial>;
    /// Método `status` (ordinal 1).
    fn status(&mut self, ctx: &Contexto, auth: u64) -> Result<Ticket, Denial>;
    /// Método `propose` (ordinal 2).
    fn propose(
        &mut self,
        ctx: &Contexto,
        request: u64,
        rule: &str,
        context: Origin,
    ) -> Result<Ticket, Denial>;
}

fn pedido_policy_0<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u64, &'a str, &'a [u8], &'a [u8], Origin), Error> {
    let _ = caps;
    Ok((
        r.u64()?,
        r.string(63)?,
        r.bytes(3584)?,
        r.bytes(8)?,
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
    ))
}

fn resp_ok_policy_0(saida: &mut [u8], v: &Ticket) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_ticket(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_policy_0(saida: &mut [u8], v: &Denial) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_policy_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64,), Error> {
    let _ = caps;
    Ok((r.u64()?,))
}

fn resp_ok_policy_1(saida: &mut [u8], v: &Ticket) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_ticket(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_policy_1(saida: &mut [u8], v: &Denial) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_policy_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, &'a str, Origin), Error> {
    let _ = caps;
    Ok((
        r.u64()?,
        r.string(640)?,
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
    ))
}

fn resp_ok_policy_2(saida: &mut [u8], v: &Ticket) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_ticket(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_policy_2(saida: &mut [u8], v: &Denial) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Policy`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_policy<S: Policy>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_POLICY {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 3696 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 40) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_request, p_tool, p_args, p_labels, p_context) =
                match pedido_policy_0(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.authorize(&ctx, p_request, p_tool, p_args, p_labels, p_context) {
                Ok(x) => match resp_ok_policy_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_policy_0(saida, &x) {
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
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_auth,) = match pedido_policy_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.status(&ctx, p_auth) {
                Ok(x) => match resp_ok_policy_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_policy_1(saida, &x) {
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
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 664 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 24) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_request, p_rule, p_context) = match pedido_policy_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.propose(&ctx, p_request, p_rule, p_context) {
                Ok(x) => match resp_ok_policy_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_policy_2(saida, &x) {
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
pub fn despacha_policy_palavras<S: Policy>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_POLICY {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Redeem` (ADR 0033, seção 2).
pub const ID_REDEEM: u32 = 0x4C2B32E9;

/// Interface `Redeem`: implemente para servir.
pub trait Redeem {
    /// Método `redeem` (ordinal 0).
    fn redeem(
        &mut self,
        ctx: &Contexto,
        auth: u64,
        tool: &str,
        hash: &[u8],
        caller: u64,
    ) -> Result<(), RedeemError>;
}

fn pedido_redeem_0<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u64, &'a str, &'a [u8], u64), Error> {
    let _ = caps;
    Ok((r.u64()?, r.string(63)?, r.bytes(32)?, r.u64()?))
}

fn resp_ok_redeem_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_redeem_0(saida: &mut [u8], v: &RedeemError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Redeem`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_redeem<S: Redeem>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_REDEEM {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 128 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 32) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_auth, p_tool, p_hash, p_caller) = match pedido_redeem_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.redeem(&ctx, p_auth, p_tool, p_hash, p_caller) {
                Ok(()) => match resp_ok_redeem_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_redeem_0(saida, &x) {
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
pub fn despacha_redeem_palavras<S: Redeem>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_REDEEM {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
