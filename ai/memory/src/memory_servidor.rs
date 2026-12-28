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

/// Enumeração `MemoryError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryError(pub u8);

impl MemoryError {
    /// Variante `Locked`.
    pub const Locked: MemoryError = MemoryError(0);
    /// Variante `NotFound`.
    pub const NotFound: MemoryError = MemoryError(1);
    /// Variante `Full`.
    pub const Full: MemoryError = MemoryError(2);
    /// Variante `Denied`.
    pub const Denied: MemoryError = MemoryError(3);
    /// Variante `Io`.
    pub const Io: MemoryError = MemoryError(4);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<MemoryError> {
        match v {
            0 | 1 | 2 | 3 | 4 => Some(MemoryError(v)),
            _ => None,
        }
    }
}

/// Enumeração `MemoryKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryKind(pub u8);

impl MemoryKind {
    /// Variante `Episodic`.
    pub const Episodic: MemoryKind = MemoryKind(0);
    /// Variante `Profile`.
    pub const Profile: MemoryKind = MemoryKind(1);
    /// Variante `Semantic`.
    pub const Semantic: MemoryKind = MemoryKind(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<MemoryKind> {
        match v {
            0 | 1 | 2 => Some(MemoryKind(v)),
            _ => None,
        }
    }
}

/// Struct `MemoryItem`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryItem<'a> {
    /// Campo `id`.
    pub id: u64,
    /// Campo `kind`.
    pub kind: MemoryKind,
    /// Campo `date`.
    pub date: i64,
    /// Campo `origin`.
    pub origin: Origin,
    /// Campo `text`.
    pub text: &'a str,
}

fn enc_memory_item<'a>(w: &mut Writer<'_>, v: &MemoryItem<'a>, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u64(v.id)?;
    w.seek(base + 8);
    w.u8((&v.kind).0)?;
    w.seek(base + 16);
    w.i64(v.date)?;
    w.seek(base + 24);
    w.u8((&v.origin).0)?;
    w.seek(base + 28);
    w.string(v.text, 1024)?;
    Ok(())
}

/// Struct `MemoryPage`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryPage<'a> {
    /// Campo `items`.
    pub items: &'a [MemoryItem<'a>],
    /// Campo `next`.
    pub next: u64,
}

fn enc_memory_page<'a>(w: &mut Writer<'_>, v: &MemoryPage<'a>, base: usize) -> Result<(), Error> {
    let off1 = {
        w.seek(base);
        w.vec((v.items).len(), 40, 3)?
    };
    for (i1, el) in (v.items).iter().enumerate() {
        let at2 = off1 + i1 * 40;
        enc_memory_item(w, el, at2)?;
    }
    w.seek(base + 8);
    w.u64(v.next)?;
    Ok(())
}

/// Struct `MemorySettings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemorySettings {
    /// Campo `recording`.
    pub recording: bool,
    /// Campo `days`.
    pub days: u32,
    /// Campo `erases`.
    pub erases: u32,
}

fn enc_memory_settings(w: &mut Writer<'_>, v: &MemorySettings, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.bool(v.recording)?;
    w.seek(base + 4);
    w.u32(v.days)?;
    w.seek(base + 8);
    w.u32(v.erases)?;
    Ok(())
}

/// Identificador da interface `Memory` (ADR 0033, seção 2).
pub const ID_MEMORY: u32 = 0x0286A90B;

/// Interface `Memory`: implemente para servir.
pub trait Memory {
    /// Método `search` (ordinal 0).
    fn search(
        &mut self,
        ctx: &Contexto,
        query: &str,
        cursor: u64,
    ) -> Result<MemoryPage<'_>, MemoryError>;
    /// Método `list` (ordinal 1).
    fn list(&mut self, ctx: &Contexto, cursor: u64) -> Result<MemoryPage<'_>, MemoryError>;
    /// Método `save` (ordinal 2).
    fn save(
        &mut self,
        ctx: &Contexto,
        auth: u64,
        labels: Origin,
        text: &str,
    ) -> Result<u64, MemoryError>;
    /// Método `forget` (ordinal 3).
    fn forget(&mut self, ctx: &Contexto, auth: u64, id: u64) -> Result<(), MemoryError>;
    /// Método `record` (ordinal 4).
    fn record(&mut self, ctx: &Contexto, labels: Origin, text: &str) -> Result<(), MemoryError>;
    /// Método `recording` (ordinal 5).
    fn recording(&mut self, ctx: &Contexto, auth: u64, on: bool) -> Result<(), MemoryError>;
    /// Método `retention` (ordinal 6).
    fn retention(&mut self, ctx: &Contexto, auth: u64, days: u32) -> Result<(), MemoryError>;
    /// Método `settings` (ordinal 7).
    fn settings(&mut self, ctx: &Contexto, days: u32) -> Result<MemorySettings, MemoryError>;
}

fn pedido_memory_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u64), Error> {
    let _ = caps;
    Ok((r.string(255)?, r.u64()?))
}

fn resp_ok_memory_0(saida: &mut [u8], v: &MemoryPage<'_>) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_memory_page(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_memory_0(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64,), Error> {
    let _ = caps;
    Ok((r.u64()?,))
}

fn resp_ok_memory_1(saida: &mut [u8], v: &MemoryPage<'_>) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_memory_page(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_memory_1(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, Origin, &'a str), Error> {
    let _ = caps;
    Ok((
        r.u64()?,
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        r.string(3072)?,
    ))
}

fn resp_ok_memory_2(saida: &mut [u8], v: &u64) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 8)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u64((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_memory_2(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u64), Error> {
    let _ = caps;
    Ok((r.u64()?, r.u64()?))
}

fn resp_ok_memory_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_memory_3(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(Origin, &'a str), Error> {
    let _ = caps;
    Ok((
        Origin::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        r.string(3968)?,
    ))
}

fn resp_ok_memory_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_memory_4(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_5<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, bool), Error> {
    let _ = caps;
    Ok((r.u64()?, r.bool()?))
}

fn resp_ok_memory_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_memory_5(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_6<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32), Error> {
    let _ = caps;
    Ok((r.u64()?, r.u32()?))
}

fn resp_ok_memory_6(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_memory_6(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_memory_7<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_memory_7(saida: &mut [u8], v: &MemorySettings) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 12)?;
    {
        let w = &mut escritor;
        enc_memory_settings(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_memory_7(saida: &mut [u8], v: &MemoryError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Memory`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_memory<S: Memory>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_MEMORY {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 272 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_query, p_cursor) = match pedido_memory_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.search(&ctx, p_query, p_cursor) {
                Ok(x) => match resp_ok_memory_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_0(saida, &x) {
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
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_cursor,) = match pedido_memory_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.list(&ctx, p_cursor) {
                Ok(x) => match resp_ok_memory_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_1(saida, &x) {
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
            if e.corpo.len() as u64 > 3096 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 24) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_auth, p_labels, p_text) = match pedido_memory_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.save(&ctx, p_auth, p_labels, p_text) {
                Ok(x) => match resp_ok_memory_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_2(saida, &x) {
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
            let (p_auth, p_id) = match pedido_memory_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.forget(&ctx, p_auth, p_id) {
                Ok(()) => match resp_ok_memory_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_3(saida, &x) {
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
            if e.corpo.len() as u64 > 3984 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_labels, p_text) = match pedido_memory_4(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.record(&ctx, p_labels, p_text) {
                Ok(()) => match resp_ok_memory_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_4(saida, &x) {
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
            if e.corpo.len() as u64 > 16 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_auth, p_on) = match pedido_memory_5(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.recording(&ctx, p_auth, p_on) {
                Ok(()) => match resp_ok_memory_5(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_5(saida, &x) {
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
            let (p_auth, p_days) = match pedido_memory_6(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.retention(&ctx, p_auth, p_days) {
                Ok(()) => match resp_ok_memory_6(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_6(saida, &x) {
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
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_days,) = match pedido_memory_7(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.settings(&ctx, p_days) {
                Ok(x) => match resp_ok_memory_7(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_memory_7(saida, &x) {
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
pub fn despacha_memory_palavras<S: Memory>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_MEMORY {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
