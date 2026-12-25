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

/// Enumeração `TrustedError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustedError(pub u8);

impl TrustedError {
    /// Variante `BadRequest`.
    pub const BadRequest: TrustedError = TrustedError(0);
    /// Variante `Limit`.
    pub const Limit: TrustedError = TrustedError(1);
    /// Variante `NoDisplay`.
    pub const NoDisplay: TrustedError = TrustedError(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<TrustedError> {
        match v {
            0 | 1 | 2 => Some(TrustedError(v)),
            _ => None,
        }
    }
}

/// Enumeração `Kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kind(pub u8);

impl Kind {
    /// Variante `Confirm`.
    pub const Confirm: Kind = Kind(0);
    /// Variante `Password`.
    pub const Password: Kind = Kind(1);
    /// Variante `Alert`.
    pub const Alert: Kind = Kind(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Kind> {
        match v {
            0 | 1 | 2 => Some(Kind(v)),
            _ => None,
        }
    }
}

/// Enumeração `Answer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer(pub u8);

impl Answer {
    /// Variante `Pending`.
    pub const Pending: Answer = Answer(0);
    /// Variante `Accepted`.
    pub const Accepted: Answer = Answer(1);
    /// Variante `Refused`.
    pub const Refused: Answer = Answer(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Answer> {
        match v {
            0 | 1 | 2 => Some(Answer(v)),
            _ => None,
        }
    }
}

/// Cliente da interface `Trusted` (T-345).
pub struct TrustedCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl TrustedCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `set_notify` (ordinal 0).
    pub fn set_notify(
        &self,
        buf: &mut ostd::ipc::Buffer,
        notify: ostd::kabi::Handle,
    ) -> Result<Result<(), TrustedError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_trusted_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x108134D000010000,
            &pedido[..n],
            &[notify],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_trusted_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_trusted_0(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `confirm` (ordinal 1).
    pub fn confirm(
        &self,
        buf: &mut ostd::ipc::Buffer,
        kind: Kind,
        summary: &str,
    ) -> Result<Result<u32, TrustedError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 656];
        let n = codifica_trusted_1(&mut pedido, &kind, &summary).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x108134D000010001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_trusted_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_trusted_1(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `answer` (ordinal 2).
    pub fn answer(
        &self,
        buf: &mut ostd::ipc::Buffer,
        request: u32,
    ) -> Result<Result<Answer, TrustedError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_trusted_2(&mut pedido, &request).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x108134D000010002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_trusted_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_trusted_2(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `password` (ordinal 3).
    pub fn password(
        &self,
        buf: &mut ostd::ipc::Buffer,
        request: u32,
    ) -> Result<Result<oidl_rt::Bytes<64>, TrustedError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_trusted_3(&mut pedido, &request).map_err(erro_oidl)?;
        let mut saida = [0u8; 72];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x108134D000010003,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_trusted_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_trusted_3(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `withdraw` (ordinal 4).
    pub fn withdraw(
        &self,
        buf: &mut ostd::ipc::Buffer,
        kind: Kind,
    ) -> Result<Result<(), TrustedError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_trusted_4(&mut pedido, &kind).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x108134D000010004,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_trusted_4(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_trusted_4(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }
}

fn codifica_trusted_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_trusted_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_trusted_0(corpo: &[u8]) -> Result<TrustedError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TrustedError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_trusted_1(saida: &mut [u8], kind: &Kind, summary: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.u8((kind).0)?;
    w.seek(4);
    w.string((*summary), 640)?;
    Ok(w.finish())
}

fn decodifica_ok_trusted_1(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_trusted_1(corpo: &[u8]) -> Result<TrustedError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TrustedError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_trusted_2(saida: &mut [u8], request: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*request))?;
    Ok(w.finish())
}

fn decodifica_ok_trusted_2(corpo: &[u8]) -> Result<Answer, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = Answer::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_trusted_2(corpo: &[u8]) -> Result<TrustedError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TrustedError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_trusted_3(saida: &mut [u8], request: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*request))?;
    Ok(w.finish())
}

fn decodifica_ok_trusted_3(corpo: &[u8]) -> Result<oidl_rt::Bytes<64>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<64>::from_slice(r.bytes(64)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_trusted_3(corpo: &[u8]) -> Result<TrustedError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TrustedError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_trusted_4(saida: &mut [u8], kind: &Kind) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 1)?;
    w.seek(0);
    w.u8((kind).0)?;
    Ok(w.finish())
}

fn decodifica_ok_trusted_4(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_trusted_4(corpo: &[u8]) -> Result<TrustedError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = TrustedError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
