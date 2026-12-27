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

/// Identificador da interface `Feed` (ADR 0033, seção 2).
pub const ID_FEED: u32 = 0xBE133B8A;

/// Interface `Feed`: implemente para servir.
pub trait Feed {
    /// Método `ler` (ordinal 0).
    fn ler(&mut self, ctx: &Contexto, cursor: u64) -> Result<&[u8], HudError>;
}

fn pedido_feed_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64,), Error> {
    let _ = caps;
    Ok((r.u64()?,))
}

fn resp_ok_feed_0(saida: &mut [u8], v: &&[u8]) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 8)?;
    {
        let w = &mut escritor;
        let off1 = {
            w.seek(0);
            w.vec((*v).len(), 1, 4096)?
        };
        for (i1, el) in (*v).iter().enumerate() {
            let at2 = off1 + i1 * 1;
            w.seek(at2);
            w.u8((*el))?;
        }
    }
    Ok(escritor.finish())
}

fn resp_err_feed_0(saida: &mut [u8], v: &HudError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Feed`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_feed<S: Feed>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_FEED {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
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
            let (p_cursor,) = match pedido_feed_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.ler(&ctx, p_cursor) {
                Ok(x) => match resp_ok_feed_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_feed_0(saida, &x) {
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
pub fn despacha_feed_palavras<S: Feed>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_FEED {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Hud` (ADR 0033, seção 2).
pub const ID_HUD: u32 = 0x6AFB3683;

/// Interface `Hud`: implemente para servir.
pub trait Hud {
    /// Método `instantaneo` (ordinal 0).
    fn instantaneo(
        &mut self,
        ctx: &Contexto,
        nome: &str,
        dados: u64,
        len: u32,
    ) -> Result<(), HudError>;
    /// Método `fluxo` (ordinal 1).
    fn fluxo(&mut self, ctx: &Contexto, nome: &str, feed: u64) -> Result<(), HudError>;
    /// Método `mostrar` (ordinal 2).
    fn mostrar(&mut self, ctx: &Contexto, spec: u64, len: u32) -> Result<(), HudError>;
    /// Método `fechar` (ordinal 3).
    fn fechar(&mut self, ctx: &Contexto, id: &str) -> Result<(), HudError>;
    /// Método `sugerir` (ordinal 4).
    fn sugerir(&mut self, ctx: &Contexto, texto: &str) -> Result<(), HudError>;
}

fn pedido_hud_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.string(64)?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_hud_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_hud_0(saida: &mut [u8], v: &HudError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_hud_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((r.string(64)?, {
        let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
        ci += 1;
        h
    }))
}

fn resp_ok_hud_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_hud_1(saida: &mut [u8], v: &HudError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_hud_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32), Error> {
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

fn resp_ok_hud_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_hud_2(saida: &mut [u8], v: &HudError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_hud_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(256)?,))
}

fn resp_ok_hud_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_hud_3(saida: &mut [u8], v: &HudError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_hud_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(320)?,))
}

fn resp_ok_hud_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_hud_4(saida: &mut [u8], v: &HudError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Hud`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_hud<S: Hud>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_HUD {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 80 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_nome, p_dados, p_len) = match pedido_hud_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.instantaneo(&ctx, p_nome, p_dados, p_len) {
                Ok(()) => match resp_ok_hud_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_hud_0(saida, &x) {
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
            if e.corpo.len() as u64 > 72 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_nome, p_feed) = match pedido_hud_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.fluxo(&ctx, p_nome, p_feed) {
                Ok(()) => match resp_ok_hud_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_hud_1(saida, &x) {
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
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_spec, p_len) = match pedido_hud_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.mostrar(&ctx, p_spec, p_len) {
                Ok(()) => match resp_ok_hud_2(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_hud_2(saida, &x) {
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
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 264 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_id,) = match pedido_hud_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.fechar(&ctx, p_id) {
                Ok(()) => match resp_ok_hud_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_hud_3(saida, &x) {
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
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 328 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_texto,) = match pedido_hud_4(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.sugerir(&ctx, p_texto) {
                Ok(()) => match resp_ok_hud_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_hud_4(saida, &x) {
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
pub fn despacha_hud_palavras<S: Hud>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_HUD {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
