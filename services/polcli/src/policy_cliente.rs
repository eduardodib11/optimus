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

/// Cliente da interface `Policy` (T-345).
pub struct PolicyCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl PolicyCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `authorize` (ordinal 0).
    pub fn authorize(
        &self,
        buf: &mut ostd::ipc::Buffer,
        request: u64,
        tool: &str,
        args: &[u8],
        labels: &[u8],
        context: Origin,
    ) -> Result<Result<Ticket, Denial>, ostd::kabi::Error> {
        let mut pedido = [0u8; 3696];
        let n = codifica_policy_0(&mut pedido, &request, &tool, &args, &labels, &context)
            .map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x0FBD67F400010000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_policy_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_policy_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `status` (ordinal 1).
    pub fn status(
        &self,
        buf: &mut ostd::ipc::Buffer,
        auth: u64,
    ) -> Result<Result<Ticket, Denial>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_policy_1(&mut pedido, &auth).map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x0FBD67F400010001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_policy_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_policy_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `propose` (ordinal 2).
    pub fn propose(
        &self,
        buf: &mut ostd::ipc::Buffer,
        request: u64,
        rule: &str,
        context: Origin,
    ) -> Result<Result<Ticket, Denial>, ostd::kabi::Error> {
        let mut pedido = [0u8; 664];
        let n = codifica_policy_2(&mut pedido, &request, &rule, &context).map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x0FBD67F400010002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_policy_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_policy_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_policy_0(
    saida: &mut [u8],
    request: &u64,
    tool: &&str,
    args: &&[u8],
    labels: &&[u8],
    context: &Origin,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 40)?;
    w.seek(0);
    w.u64((*request))?;
    w.seek(8);
    w.string((*tool), 63)?;
    let off1 = {
        w.seek(16);
        w.vec((*args).len(), 1, 3584)?
    };
    for (i1, el) in (*args).iter().enumerate() {
        let at2 = off1 + i1 * 1;
        w.seek(at2);
        w.u8((*el))?;
    }
    let off2 = {
        w.seek(24);
        w.vec((*labels).len(), 1, 8)?
    };
    for (i2, el) in (*labels).iter().enumerate() {
        let at2 = off2 + i2 * 1;
        w.seek(at2);
        w.u8((*el))?;
    }
    w.seek(32);
    w.u8((context).0)?;
    Ok(w.finish())
}

fn decodifica_ok_policy_0(corpo: &[u8]) -> Result<Ticket, Error> {
    let mut r = Reader::new(corpo, 16)?;
    let v = Ticket {
        auth: r.u64()?,
        waiting: r.bool()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_policy_0(corpo: &[u8]) -> Result<Denial, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = Denial::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_policy_1(saida: &mut [u8], auth: &u64) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.u64((*auth))?;
    Ok(w.finish())
}

fn decodifica_ok_policy_1(corpo: &[u8]) -> Result<Ticket, Error> {
    let mut r = Reader::new(corpo, 16)?;
    let v = Ticket {
        auth: r.u64()?,
        waiting: r.bool()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_policy_1(corpo: &[u8]) -> Result<Denial, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = Denial::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_policy_2(
    saida: &mut [u8],
    request: &u64,
    rule: &&str,
    context: &Origin,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 24)?;
    w.seek(0);
    w.u64((*request))?;
    w.seek(8);
    w.string((*rule), 640)?;
    w.seek(16);
    w.u8((context).0)?;
    Ok(w.finish())
}

fn decodifica_ok_policy_2(corpo: &[u8]) -> Result<Ticket, Error> {
    let mut r = Reader::new(corpo, 16)?;
    let v = Ticket {
        auth: r.u64()?,
        waiting: r.bool()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_policy_2(corpo: &[u8]) -> Result<Denial, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = Denial::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Redeem` (T-345).
pub struct RedeemCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl RedeemCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `redeem` (ordinal 0).
    pub fn redeem(
        &self,
        buf: &mut ostd::ipc::Buffer,
        auth: u64,
        tool: &str,
        hash: &[u8],
        caller: u64,
    ) -> Result<Result<(), RedeemError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 128];
        let n = codifica_redeem_0(&mut pedido, &auth, &tool, &hash, &caller).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x4C2B32E900010000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_redeem_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_redeem_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_redeem_0(
    saida: &mut [u8],
    auth: &u64,
    tool: &&str,
    hash: &&[u8],
    caller: &u64,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 32)?;
    w.seek(0);
    w.u64((*auth))?;
    w.seek(8);
    w.string((*tool), 63)?;
    let off3 = {
        w.seek(16);
        w.vec((*hash).len(), 1, 32)?
    };
    for (i3, el) in (*hash).iter().enumerate() {
        let at2 = off3 + i3 * 1;
        w.seek(at2);
        w.u8((*el))?;
    }
    w.seek(24);
    w.u64((*caller))?;
    Ok(w.finish())
}

fn decodifica_ok_redeem_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_redeem_0(corpo: &[u8]) -> Result<RedeemError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = RedeemError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
