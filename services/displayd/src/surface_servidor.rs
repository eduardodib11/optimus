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

/// Enumeração `SurfaceError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceError(pub u8);

impl SurfaceError {
    /// Variante `BadSurface`.
    pub const BadSurface: SurfaceError = SurfaceError(0);
    /// Variante `BadBuffer`.
    pub const BadBuffer: SurfaceError = SurfaceError(1);
    /// Variante `Denied`.
    pub const Denied: SurfaceError = SurfaceError(2);
    /// Variante `Limit`.
    pub const Limit: SurfaceError = SurfaceError(3);
    /// Variante `Io`.
    pub const Io: SurfaceError = SurfaceError(4);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<SurfaceError> {
        match v {
            0 | 1 | 2 | 3 | 4 => Some(SurfaceError(v)),
            _ => None,
        }
    }
}

/// Enumeração `Role`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Role(pub u8);

impl Role {
    /// Variante `Shell`.
    pub const Shell: Role = Role(0);
    /// Variante `App`.
    pub const App: Role = Role(1);
    /// Variante `Overlay`.
    pub const Overlay: Role = Role(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Role> {
        match v {
            0 | 1 | 2 => Some(Role(v)),
            _ => None,
        }
    }
}

/// Struct `Output`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// Campo `width`.
    pub width: u16,
    /// Campo `height`.
    pub height: u16,
    /// Campo `top`.
    pub top: u16,
}

fn enc_output(w: &mut Writer<'_>, v: &Output, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u16(v.width)?;
    w.seek(base + 2);
    w.u16(v.height)?;
    w.seek(base + 4);
    w.u16(v.top)?;
    Ok(())
}

/// Identificador da interface `Surface` (ADR 0033, seção 2).
pub const ID_SURFACE: u32 = 0x117B5267;

/// Interface `Surface`: implemente para servir.
pub trait Surface {
    /// Método `output` (ordinal 0).
    fn output(&mut self, ctx: &Contexto) -> Result<Output, SurfaceError>;
    /// Método `set_notify` (ordinal 1).
    fn set_notify(&mut self, ctx: &Contexto, notify: u64) -> Result<(), SurfaceError>;
    /// Método `create_surface` (ordinal 2).
    fn create_surface(
        &mut self,
        ctx: &Contexto,
        buffer: u64,
        width: u16,
        height: u16,
        stride: u32,
        role: Role,
    ) -> Result<u32, SurfaceError>;
    /// Método `present` (ordinal 3).
    fn present(
        &mut self,
        ctx: &Contexto,
        surface: u32,
        count: u8,
        r0: u64,
        r1: u64,
        r2: u64,
        r3: u64,
        r4: u64,
        r5: u64,
        r6: u64,
        r7: u64,
        r8: u64,
        r9: u64,
        r10: u64,
        r11: u64,
        r12: u64,
        r13: u64,
        r14: u64,
        r15: u64,
    ) -> Result<(), SurfaceError>;
    /// Método `destroy_surface` (ordinal 4).
    fn destroy_surface(&mut self, ctx: &Contexto, surface: u32) -> Result<(), SurfaceError>;
    /// Método `attach_input` (ordinal 5).
    fn attach_input(&mut self, ctx: &Contexto, ring: u64, signal: u64) -> Result<(), SurfaceError>;
    /// Método `focus` (ordinal 6).
    fn focus(&mut self, ctx: &Contexto, role: Role) -> Result<(), SurfaceError>;
    /// Método `capturing` (ordinal 7).
    fn capturing(&mut self, ctx: &Contexto) -> Result<bool, SurfaceError>;
}

fn resp_ok_surface_0(saida: &mut [u8], v: &Output) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 6)?;
    {
        let w = &mut escritor;
        enc_output(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_surface_0(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_surface_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64,), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok(({
        let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
        ci += 1;
        h
    },))
}

fn resp_ok_surface_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_surface_1(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_surface_2<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u64, u16, u16, u32, Role), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u16()?,
        r.u16()?,
        r.u32()?,
        Role::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
    ))
}

fn resp_ok_surface_2(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_surface_2(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_surface_3<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<
    (
        u32,
        u8,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
        u64,
    ),
    Error,
> {
    let _ = caps;
    Ok((
        r.u32()?,
        r.u8()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.u64()?,
    ))
}

fn resp_ok_surface_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_surface_3(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_surface_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_surface_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_surface_4(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_surface_5<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u64), Error> {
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
    ))
}

fn resp_ok_surface_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_surface_5(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_surface_6<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(Role,), Error> {
    let _ = caps;
    Ok((Role::from_raw(r.u8()?).ok_or(Error::BadMessage)?,))
}

fn resp_ok_surface_6(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_surface_6(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_surface_7(saida: &mut [u8], v: &bool) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.bool((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_surface_7(saida: &mut [u8], v: &SurfaceError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Surface`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_surface<S: Surface>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_SURFACE {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.output(&ctx) {
                Ok(x) => match resp_ok_surface_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_0(saida, &x) {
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
            if e.corpo.len() as u64 > 0 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 0) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_notify,) = match pedido_surface_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.set_notify(&ctx, p_notify) {
                Ok(()) => match resp_ok_surface_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_1(saida, &x) {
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
            if e.corpo.len() as u64 > 16 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_buffer, p_width, p_height, p_stride, p_role) =
                match pedido_surface_2(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.create_surface(&ctx, p_buffer, p_width, p_height, p_stride, p_role) {
                Ok(x) => match resp_ok_surface_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_2(saida, &x) {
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
            if e.corpo.len() as u64 > 136 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 136) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (
                p_surface,
                p_count,
                p_r0,
                p_r1,
                p_r2,
                p_r3,
                p_r4,
                p_r5,
                p_r6,
                p_r7,
                p_r8,
                p_r9,
                p_r10,
                p_r11,
                p_r12,
                p_r13,
                p_r14,
                p_r15,
            ) = match pedido_surface_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.present(
                &ctx, p_surface, p_count, p_r0, p_r1, p_r2, p_r3, p_r4, p_r5, p_r6, p_r7, p_r8,
                p_r9, p_r10, p_r11, p_r12, p_r13, p_r14, p_r15,
            ) {
                Ok(()) => match resp_ok_surface_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_3(saida, &x) {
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
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_surface,) = match pedido_surface_4(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.destroy_surface(&ctx, p_surface) {
                Ok(()) => match resp_ok_surface_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_4(saida, &x) {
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
            if e.corpo.len() as u64 > 0 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 0) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_ring, p_signal) = match pedido_surface_5(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.attach_input(&ctx, p_ring, p_signal) {
                Ok(()) => match resp_ok_surface_5(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_5(saida, &x) {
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
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 1) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_role,) = match pedido_surface_6(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.focus(&ctx, p_role) {
                Ok(()) => match resp_ok_surface_6(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_6(saida, &x) {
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
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.capturing(&ctx) {
                Ok(x) => match resp_ok_surface_7(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_surface_7(saida, &x) {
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
pub fn despacha_surface_palavras<S: Surface>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_SURFACE {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
