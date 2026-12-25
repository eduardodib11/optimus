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

/// Enumeração `FsError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsError(pub u8);

impl FsError {
    /// Variante `Locked`.
    pub const Locked: FsError = FsError(0);
    /// Variante `NotFound`.
    pub const NotFound: FsError = FsError(1);
    /// Variante `NotDir`.
    pub const NotDir: FsError = FsError(2);
    /// Variante `IsDir`.
    pub const IsDir: FsError = FsError(3);
    /// Variante `BadPath`.
    pub const BadPath: FsError = FsError(4);
    /// Variante `TooMany`.
    pub const TooMany: FsError = FsError(5);
    /// Variante `Io`.
    pub const Io: FsError = FsError(6);
    /// Variante `ReadOnly`.
    pub const ReadOnly: FsError = FsError(7);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<FsError> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 => Some(FsError(v)),
            _ => None,
        }
    }
}

/// Struct `Stat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// Campo `is_dir`.
    pub is_dir: bool,
    /// Campo `size`.
    pub size: u64,
}

fn enc_stat(w: &mut Writer<'_>, v: &Stat, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.bool(v.is_dir)?;
    w.seek(base + 8);
    w.u64(v.size)?;
    Ok(())
}

/// Cliente da interface `Directory` (T-345).
pub struct DirectoryCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl DirectoryCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `stat` (ordinal 0).
    pub fn stat(
        &self,
        buf: &mut ostd::ipc::Buffer,
        path: &str,
    ) -> Result<Result<Stat, FsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 1032];
        let n = codifica_directory_0(&mut pedido, &path).map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xA17CD8BB00000000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(
                decodifica_ok_directory_0(&saida[..m]).map_err(erro_oidl)?
            ))
        } else {
            Ok(Err(
                decodifica_err_directory_0(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `list` (ordinal 1).
    pub fn list(
        &self,
        buf: &mut ostd::ipc::Buffer,
        path: &str,
        start: u32,
    ) -> Result<Result<oidl_rt::Bytes<3072>, FsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 1040];
        let n = codifica_directory_1(&mut pedido, &path, &start).map_err(erro_oidl)?;
        let mut saida = [0u8; 3080];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xA17CD8BB00000001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(
                decodifica_ok_directory_1(&saida[..m]).map_err(erro_oidl)?
            ))
        } else {
            Ok(Err(
                decodifica_err_directory_1(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `open` (ordinal 2).
    pub fn open(
        &self,
        buf: &mut ostd::ipc::Buffer,
        path: &str,
    ) -> Result<Result<ostd::kabi::Handle, FsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 1032];
        let n = codifica_directory_2(&mut pedido, &path).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0xA17CD8BB00000002,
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
            Ok(Err(
                decodifica_err_directory_2(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }
}

fn codifica_directory_0(saida: &mut [u8], path: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.string((*path), 1024)?;
    Ok(w.finish())
}

fn decodifica_ok_directory_0(corpo: &[u8]) -> Result<Stat, Error> {
    let mut r = Reader::new(corpo, 16)?;
    let v = Stat {
        is_dir: r.bool()?,
        size: r.u64()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_directory_0(corpo: &[u8]) -> Result<FsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = FsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_directory_1(saida: &mut [u8], path: &&str, start: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.string((*path), 1024)?;
    w.seek(8);
    w.u32((*start))?;
    Ok(w.finish())
}

fn decodifica_ok_directory_1(corpo: &[u8]) -> Result<oidl_rt::Bytes<3072>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<3072>::from_slice(r.bytes(3072)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_directory_1(corpo: &[u8]) -> Result<FsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = FsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_directory_2(saida: &mut [u8], path: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.string((*path), 1024)?;
    Ok(w.finish())
}

fn decodifica_ok_directory_2(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_directory_2(corpo: &[u8]) -> Result<FsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = FsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `File` (T-345).
pub struct FileCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl FileCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `attach` (ordinal 0).
    pub fn attach(
        &self,
        buf: &mut ostd::ipc::Buffer,
        region: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<(), FsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_file_0(&mut pedido, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x7467284300000000,
            &pedido[..n],
            &[region],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_file_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_file_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `read` (ordinal 1).
    pub fn read(
        &self,
        buf: &mut ostd::ipc::Buffer,
        offset: u64,
        len: u32,
    ) -> Result<Result<u32, FsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 16];
        let n = codifica_file_1(&mut pedido, &offset, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x7467284300000001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_file_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_file_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `close` (ordinal 2).
    pub fn close(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<(), FsError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_file_2(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x7467284300000002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_file_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_file_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_file_0(saida: &mut [u8], len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_file_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_file_0(corpo: &[u8]) -> Result<FsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = FsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_file_1(saida: &mut [u8], offset: &u64, len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.u64((*offset))?;
    w.seek(8);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_file_1(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_file_1(corpo: &[u8]) -> Result<FsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = FsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_file_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_file_2(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_file_2(corpo: &[u8]) -> Result<FsError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = FsError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
