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
    /// Variante `NotEmpty`.
    pub const NotEmpty: FsError = FsError(8);
    /// Variante `Exists`.
    pub const Exists: FsError = FsError(9);
    /// Variante `NoSpace`.
    pub const NoSpace: FsError = FsError(10);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<FsError> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 => Some(FsError(v)),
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

/// Identificador da interface `Directory` (ADR 0033, seção 2).
pub const ID_DIRECTORY: u32 = 0xA17CD8BB;

/// Interface `Directory`: implemente para servir.
pub trait Directory {
    /// Método `stat` (ordinal 0).
    fn stat(&mut self, ctx: &Contexto, path: &str) -> Result<Stat, FsError>;
    /// Método `list` (ordinal 1).
    fn list(&mut self, ctx: &Contexto, path: &str, start: u32) -> Result<&[u8], FsError>;
    /// Método `open` (ordinal 2).
    fn open(&mut self, ctx: &Contexto, path: &str) -> Result<u64, FsError>;
    /// Método `create` (ordinal 3).
    fn create(&mut self, ctx: &Contexto, path: &str) -> Result<(), FsError>;
    /// Método `mkdir` (ordinal 4).
    fn mkdir(&mut self, ctx: &Contexto, path: &str) -> Result<(), FsError>;
    /// Método `rename` (ordinal 5).
    fn rename(&mut self, ctx: &Contexto, from: &str, to: &str) -> Result<(), FsError>;
    /// Método `remove` (ordinal 6).
    fn remove(&mut self, ctx: &Contexto, path: &str) -> Result<(), FsError>;
    /// Método `origin` (ordinal 7).
    fn origin(&mut self, ctx: &Contexto, path: &str) -> Result<Origin, FsError>;
    /// Método `create_labeled` (ordinal 8).
    fn create_labeled(&mut self, ctx: &Contexto, path: &str, labels: Origin)
    -> Result<(), FsError>;
    /// Método `mkdir_labeled` (ordinal 9).
    fn mkdir_labeled(&mut self, ctx: &Contexto, path: &str, labels: Origin) -> Result<(), FsError>;
    /// Método `drop_ai_snapshots` (ordinal 10).
    fn drop_ai_snapshots(&mut self, ctx: &Contexto) -> Result<(), FsError>;
}

fn pedido_directory_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(1024)?,))
}

fn resp_ok_directory_0(saida: &mut [u8], v: &Stat) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_stat(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_directory_0(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u32), Error> {
    let _ = caps;
    Ok((r.string(1024)?, r.u32()?))
}

fn resp_ok_directory_1(saida: &mut [u8], v: &&[u8]) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 8)?;
    {
        let w = &mut escritor;
        let off1 = {
            w.seek(0);
            w.vec((*v).len(), 1, 3072)?
        };
        for (i1, el) in (*v).iter().enumerate() {
            let at2 = off1 + i1 * 1;
            w.seek(at2);
            w.u8((*el))?;
        }
    }
    Ok(escritor.finish())
}

fn resp_err_directory_1(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(1024)?,))
}

fn resp_ok_directory_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_2(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(1024)?,))
}

fn resp_ok_directory_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_3(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(1024)?,))
}

fn resp_ok_directory_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_4(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_5<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, &'a str), Error> {
    let _ = caps;
    Ok((r.string(1024)?, r.string(1024)?))
}

fn resp_ok_directory_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_5(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_6<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(1024)?,))
}

fn resp_ok_directory_6(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_6(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_7<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(1024)?,))
}

fn resp_ok_directory_7(saida: &mut [u8], v: &Origin) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_directory_7(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_8<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, Origin), Error> {
    let _ = caps;
    Ok((
        r.string(1024)?,
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
    ))
}

fn resp_ok_directory_8(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_8(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_directory_9<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, Origin), Error> {
    let _ = caps;
    Ok((
        r.string(1024)?,
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
    ))
}

fn resp_ok_directory_9(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_9(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_directory_10(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_directory_10(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Directory`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_directory<S: Directory>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_DIRECTORY {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1032 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path,) = match pedido_directory_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.stat(&ctx, p_path) {
                Ok(x) => match resp_ok_directory_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1040 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path, p_start) = match pedido_directory_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.list(&ctx, p_path, p_start) {
                Ok(x) => match resp_ok_directory_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_1(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1032 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path,) = match pedido_directory_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.open(&ctx, p_path) {
                Ok(x) => {
                    if caps_out.is_empty() {
                        return protocolo(5);
                    }
                    caps_out[0] = x;
                    match resp_ok_directory_2(saida) {
                        Ok(n) => Some(Despacho {
                            rotulo: rotulo_resposta(0, 0),
                            corpo: n,
                            caps: 1,
                        }),
                        Err(_) => protocolo(5),
                    }
                }
                Err(x) => match resp_err_directory_2(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1032 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path,) = match pedido_directory_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.create(&ctx, p_path) {
                Ok(()) => match resp_ok_directory_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        4 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1032 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path,) = match pedido_directory_4(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.mkdir(&ctx, p_path) {
                Ok(()) => match resp_ok_directory_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_4(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        5 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 2064 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_from, p_to) = match pedido_directory_5(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.rename(&ctx, p_from, p_to) {
                Ok(()) => match resp_ok_directory_5(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_5(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        6 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1032 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path,) = match pedido_directory_6(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.remove(&ctx, p_path) {
                Ok(()) => match resp_ok_directory_6(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_6(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        7 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1032 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path,) = match pedido_directory_7(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.origin(&ctx, p_path) {
                Ok(x) => match resp_ok_directory_7(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_7(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        8 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1040 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path, p_labels) = match pedido_directory_8(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.create_labeled(&ctx, p_path, p_labels) {
                Ok(()) => match resp_ok_directory_8(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_8(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        9 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1040 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_path, p_labels) = match pedido_directory_9(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.mkdir_labeled(&ctx, p_path, p_labels) {
                Ok(()) => match resp_ok_directory_9(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_9(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        10 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.drop_ai_snapshots(&ctx) {
                Ok(()) => match resp_ok_directory_10(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_directory_10(saida, &x) {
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
pub fn despacha_directory_palavras<S: Directory>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_DIRECTORY {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `File` (ADR 0033, seção 2).
pub const ID_FILE: u32 = 0x74672843;

/// Interface `File`: implemente para servir.
pub trait File {
    /// Método `attach` (ordinal 0).
    fn attach(&mut self, ctx: &Contexto, region: u64, len: u32) -> Result<(), FsError>;
    /// Método `read` (ordinal 1).
    fn read(&mut self, ctx: &Contexto, offset: u64, len: u32) -> Result<u32, FsError>;
    /// Método `close` (ordinal 2).
    fn close(&mut self, ctx: &Contexto) -> Result<(), FsError>;
    /// Método `write` (ordinal 3).
    fn write(&mut self, ctx: &Contexto, offset: u64, len: u32) -> Result<(), FsError>;
    /// Método `truncate` (ordinal 4).
    fn truncate(&mut self, ctx: &Contexto, size: u64) -> Result<(), FsError>;
    /// Método `sync` (ordinal 5).
    fn sync(&mut self, ctx: &Contexto) -> Result<(), FsError>;
    /// Método `write_labeled` (ordinal 6).
    fn write_labeled(
        &mut self,
        ctx: &Contexto,
        offset: u64,
        len: u32,
        labels: Origin,
    ) -> Result<(), FsError>;
}

fn pedido_file_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_file_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_file_0(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_file_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32), Error> {
    let _ = caps;
    Ok((r.u64()?, r.u32()?))
}

fn resp_ok_file_1(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_file_1(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_file_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_file_2(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_file_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32), Error> {
    let _ = caps;
    Ok((r.u64()?, r.u32()?))
}

fn resp_ok_file_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_file_3(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_file_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64,), Error> {
    let _ = caps;
    Ok((r.u64()?,))
}

fn resp_ok_file_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_file_4(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_file_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_file_5(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_file_6<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32, Origin), Error> {
    let _ = caps;
    Ok((
        r.u64()?,
        r.u32()?,
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
    ))
}

fn resp_ok_file_6(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_file_6(saida: &mut [u8], v: &FsError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `File`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_file<S: File>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_FILE {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_region, p_len) = match pedido_file_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.attach(&ctx, p_region, p_len) {
                Ok(()) => match resp_ok_file_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 16 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_offset, p_len) = match pedido_file_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.read(&ctx, p_offset, p_len) {
                Ok(x) => match resp_ok_file_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_1(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.close(&ctx) {
                Ok(()) => match resp_ok_file_2(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_2(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 16 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_offset, p_len) = match pedido_file_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.write(&ctx, p_offset, p_len) {
                Ok(()) => match resp_ok_file_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        4 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_size,) = match pedido_file_4(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.truncate(&ctx, p_size) {
                Ok(()) => match resp_ok_file_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_4(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        5 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.sync(&ctx) {
                Ok(()) => match resp_ok_file_5(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_5(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        6 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 16 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_offset, p_len, p_labels) = match pedido_file_6(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.write_labeled(&ctx, p_offset, p_len, p_labels) {
                Ok(()) => match resp_ok_file_6(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_file_6(saida, &x) {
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
pub fn despacha_file_palavras<S: File>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_FILE {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
