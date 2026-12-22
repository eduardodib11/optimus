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

/// Enumeração `ConfigError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigError(pub u8);

impl ConfigError {
    /// Variante `Busy`.
    pub const Busy: ConfigError = ConfigError(0);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<ConfigError> {
        match v {
            0 => Some(ConfigError(v)),
            _ => None,
        }
    }
}

/// Struct `NetStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NetStatus {
    /// Campo `mac`.
    pub mac: u64,
    /// Campo `ip`.
    pub ip: u32,
    /// Campo `mask`.
    pub mask: u32,
    /// Campo `gateway`.
    pub gateway: u32,
    /// Campo `dns`.
    pub dns: u32,
}

fn enc_net_status(w: &mut Writer<'_>, v: &NetStatus, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u64(v.mac)?;
    w.seek(base + 8);
    w.u32(v.ip)?;
    w.seek(base + 12);
    w.u32(v.mask)?;
    w.seek(base + 16);
    w.u32(v.gateway)?;
    w.seek(base + 20);
    w.u32(v.dns)?;
    Ok(())
}

/// Cliente da interface `Config` (T-345).
pub struct ConfigCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
}

impl ConfigCliente {
    /// Cliente para `ep`.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep }
    }
    /// Método `status` (ordinal 0).
    pub fn status(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<NetStatus, ConfigError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_config_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 24];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xA18CCC6400010000,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_config_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_config_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `dns_mode` (ordinal 1).
    pub fn dns_mode(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<u8, ConfigError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_config_1(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xA18CCC6400010001,
            &pedido[..n],
            &mut saida,
            0,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_config_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_config_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_config_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_config_0(corpo: &[u8]) -> Result<NetStatus, Error> {
    let mut r = Reader::new(corpo, 24)?;
    let v = NetStatus {
        mac: r.u64()?,
        ip: r.u32()?,
        mask: r.u32()?,
        gateway: r.u32()?,
        dns: r.u32()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_config_0(corpo: &[u8]) -> Result<ConfigError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = ConfigError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_config_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_config_1(corpo: &[u8]) -> Result<u8, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = r.u8()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_config_1(corpo: &[u8]) -> Result<ConfigError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = ConfigError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
