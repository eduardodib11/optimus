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

/// Enumeração `HudError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HudError(pub u8);

impl HudError {
    /// Variante `BadSpec`.
    pub const BadSpec: HudError = HudError(0);
    /// Variante `BadToken`.
    pub const BadToken: HudError = HudError(1);
    /// Variante `Limit`.
    pub const Limit: HudError = HudError(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<HudError> {
        match v {
            0 | 1 | 2 => Some(HudError(v)),
            _ => None,
        }
    }
}

/// Cliente da interface `Feed` (T-345).
pub struct FeedCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl FeedCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `ler` (ordinal 0).
    pub fn ler(
        &self,
        buf: &mut ostd::ipc::Buffer,
        cursor: u64,
    ) -> Result<Result<oidl_rt::Bytes<4096>, HudError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_feed_0(&mut pedido, &cursor).map_err(erro_oidl)?;
        let mut saida = [0u8; 4104];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xBE133B8A00010000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_feed_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_feed_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_feed_0(saida: &mut [u8], cursor: &u64) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.u64((*cursor))?;
    Ok(w.finish())
}

fn decodifica_ok_feed_0(corpo: &[u8]) -> Result<oidl_rt::Bytes<4096>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<4096>::from_slice(r.bytes(4096)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_feed_0(corpo: &[u8]) -> Result<HudError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = HudError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Hud` (T-345).
pub struct HudCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl HudCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `instantaneo` (ordinal 0).
    pub fn instantaneo(
        &self,
        buf: &mut ostd::ipc::Buffer,
        nome: &str,
        dados: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<(), HudError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 80];
        let n = codifica_hud_0(&mut pedido, &nome, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x6AFB368300010000,
            &pedido[..n],
            &[dados],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_hud_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_hud_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `fluxo` (ordinal 1).
    pub fn fluxo(
        &self,
        buf: &mut ostd::ipc::Buffer,
        nome: &str,
        feed: ostd::kabi::Handle,
    ) -> Result<Result<(), HudError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 72];
        let n = codifica_hud_1(&mut pedido, &nome).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x6AFB368300010001,
            &pedido[..n],
            &[feed],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_hud_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_hud_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `mostrar` (ordinal 2).
    pub fn mostrar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        spec: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<(), HudError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_hud_2(&mut pedido, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x6AFB368300010002,
            &pedido[..n],
            &[spec],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_hud_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_hud_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `fechar` (ordinal 3).
    pub fn fechar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        id: &str,
    ) -> Result<Result<(), HudError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 264];
        let n = codifica_hud_3(&mut pedido, &id).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x6AFB368300010003,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_hud_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_hud_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `sugerir` (ordinal 4).
    pub fn sugerir(
        &self,
        buf: &mut ostd::ipc::Buffer,
        texto: &str,
    ) -> Result<Result<(), HudError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 328];
        let n = codifica_hud_4(&mut pedido, &texto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x6AFB368300010004,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_hud_4(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_hud_4(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_hud_0(saida: &mut [u8], nome: &&str, len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.string((*nome), 64)?;
    w.seek(8);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_hud_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_hud_0(corpo: &[u8]) -> Result<HudError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = HudError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_hud_1(saida: &mut [u8], nome: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.string((*nome), 64)?;
    Ok(w.finish())
}

fn decodifica_ok_hud_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_hud_1(corpo: &[u8]) -> Result<HudError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = HudError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_hud_2(saida: &mut [u8], len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_hud_2(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_hud_2(corpo: &[u8]) -> Result<HudError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = HudError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_hud_3(saida: &mut [u8], id: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.string((*id), 256)?;
    Ok(w.finish())
}

fn decodifica_ok_hud_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_hud_3(corpo: &[u8]) -> Result<HudError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = HudError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_hud_4(saida: &mut [u8], texto: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.string((*texto), 320)?;
    Ok(w.finish())
}

fn decodifica_ok_hud_4(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_hud_4(corpo: &[u8]) -> Result<HudError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = HudError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
