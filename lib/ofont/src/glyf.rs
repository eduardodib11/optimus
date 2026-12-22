//! Contornos `glyf`: glifos simples e compostos, em unidades da fonte.
//!
//! O bytecode de hinting não é lido (ADR 0075, item 7). Os pontos de um
//! glifo (compostos incluídos) ficam num `Vec` limitado a [`MAX_POINTS`];
//! a composição recua no máximo [`MAX_DEPTH`] níveis e junta no máximo
//! [`MAX_COMPONENTS`] componentes. Passar de um limite é erro, não corte.

use alloc::vec::Vec;

use crate::reader::{i16_at, sub, u8_at, u16_at, usz};
use crate::{Error, Font};

/// Maior número de pontos de um glifo, componentes somados.
pub const MAX_POINTS: usize = 8192;
/// Maior profundidade de glifos compostos.
pub const MAX_DEPTH: u8 = 6;
/// Maior número de componentes de um glifo composto, em todos os níveis.
pub const MAX_COMPONENTS: u32 = 128;

/// Destino dos comandos de um contorno, em unidades da fonte (eixo Y para
/// cima). Cada contorno é `move_to`, segmentos e `close`; o `close` liga o
/// último ponto ao do `move_to`.
pub trait Sink {
    /// Começa um contorno.
    fn move_to(&mut self, x: i32, y: i32);
    /// Segmento reto até `(x, y)`.
    fn line_to(&mut self, x: i32, y: i32);
    /// Curva quadrática com ponto de controle `(cx, cy)` até `(x, y)`.
    fn quad_to(&mut self, cx: i32, cy: i32, x: i32, y: i32);
    /// Fecha o contorno.
    fn close(&mut self);
}

/// Caixa de um glifo, em unidades da fonte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// X mínimo.
    pub x_min: i16,
    /// Y mínimo.
    pub y_min: i16,
    /// X máximo.
    pub x_max: i16,
    /// Y máximo.
    pub y_max: i16,
}

#[derive(Clone, Copy)]
struct Pt {
    x: i32,
    y: i32,
    on: bool,
}

/// Matriz 2x2 em `F2Dot14` e deslocamento.
#[derive(Clone, Copy)]
struct Xform {
    a: i64,
    b: i64,
    c: i64,
    d: i64,
    dx: i64,
    dy: i64,
}

const ONE: i64 = 1 << 14;

#[derive(Default)]
struct Builder {
    pts: Vec<Pt>,
    /// Índice (em `pts`) do último ponto de cada contorno.
    ends: Vec<usize>,
    components: u32,
}

impl Font<'_> {
    /// Dados do glifo em `glyf`; vazio para glifos sem contorno.
    pub(crate) fn glyph_data(&self, gid: u16) -> Result<&[u8], Error> {
        if gid >= self.num_glyphs {
            return Err(Error::Malformed);
        }
        let i = usize::from(gid);
        let at = |k: usize| -> Option<usize> {
            if self.loca_long {
                crate::reader::u32_at(self.loca, 4 * k).map(|v| v as usize)
            } else {
                usz(self.loca, 2 * k).map(|v| 2 * v)
            }
        };
        let (Some(start), Some(end)) = (at(i), at(i + 1)) else {
            return Err(Error::Malformed);
        };
        if end < start {
            return Err(Error::Malformed);
        }
        sub(self.glyf, start, end - start).ok_or(Error::Malformed)
    }

    /// Caixa do glifo, `None` para glifo sem contorno.
    #[must_use]
    pub fn glyph_bounds(&self, gid: u16) -> Option<Bounds> {
        let g = self.glyph_data(gid).ok()?;
        Some(Bounds {
            x_min: i16_at(g, 2)?,
            y_min: i16_at(g, 4)?,
            x_max: i16_at(g, 6)?,
            y_max: i16_at(g, 8)?,
        })
    }

    /// Desenha o contorno do glifo em `sink`. Glifo vazio não emite nada.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] se o glifo estiver truncado ou incoerente,
    /// [`Error::TooLarge`] se passar de [`MAX_POINTS`], [`MAX_DEPTH`] ou
    /// [`MAX_COMPONENTS`] e [`Error::UnsupportedFormat`] para componente
    /// posicionado por pontos coincidentes.
    pub fn outline<S: Sink>(&self, gid: u16, sink: &mut S) -> Result<(), Error> {
        let mut b = Builder::default();
        self.collect(gid, 0, &mut b)?;
        b.emit(sink);
        Ok(())
    }

    fn collect(&self, gid: u16, depth: u8, b: &mut Builder) -> Result<(), Error> {
        let g = self.glyph_data(gid)?;
        if g.is_empty() {
            return Ok(());
        }
        let n = i16_at(g, 0).ok_or(Error::Malformed)?;
        if n >= 0 {
            Self::simple(g, usize::from(n.unsigned_abs()), b)
        } else {
            if depth >= MAX_DEPTH {
                return Err(Error::TooLarge);
            }
            self.composite(g, depth, b)
        }
    }

    #[allow(clippy::many_single_char_names)]
    fn simple(g: &[u8], contours: usize, b: &mut Builder) -> Result<(), Error> {
        if contours == 0 {
            return Ok(());
        }
        let base = b.pts.len();
        let mut o = 10;
        let mut prev_end: Option<usize> = None;
        for i in 0..contours {
            let e = usz(g, o + 2 * i).ok_or(Error::Malformed)?;
            if prev_end.is_some_and(|p| e <= p) {
                return Err(Error::Malformed);
            }
            prev_end = Some(e);
        }
        let count = prev_end.ok_or(Error::Malformed)? + 1;
        if base + count > MAX_POINTS {
            return Err(Error::TooLarge);
        }
        for i in 0..contours {
            b.ends
                .push(base + usz(g, o + 2 * i).ok_or(Error::Malformed)?);
        }
        o += 2 * contours;
        o += 2 + usz(g, o).ok_or(Error::Malformed)?;
        let mut flags = Vec::with_capacity(count);
        while flags.len() < count {
            let f = u8_at(g, o).ok_or(Error::Malformed)?;
            o += 1;
            flags.push(f);
            if f & 8 != 0 {
                let r = usize::from(u8_at(g, o).ok_or(Error::Malformed)?);
                o += 1;
                if flags.len() + r > count {
                    return Err(Error::Malformed);
                }
                flags.resize(flags.len() + r, f);
            }
        }
        let mut xs = Vec::with_capacity(count);
        let mut v = 0i32;
        for &f in &flags {
            v += coord(g, &mut o, f, 2, 16)?;
            xs.push(v);
        }
        v = 0;
        for (i, &f) in flags.iter().enumerate() {
            v += coord(g, &mut o, f, 4, 32)?;
            b.pts.push(Pt {
                x: xs[i],
                y: v,
                on: f & 1 != 0,
            });
        }
        Ok(())
    }

    #[allow(clippy::many_single_char_names)]
    fn composite(&self, g: &[u8], depth: u8, b: &mut Builder) -> Result<(), Error> {
        const WORDS: u16 = 0x1;
        const XY: u16 = 0x2;
        const SCALE: u16 = 0x8;
        const MORE: u16 = 0x20;
        const XY_SCALE: u16 = 0x40;
        const TWO_BY_TWO: u16 = 0x80;
        const SCALED_OFFSET: u16 = 0x800;
        const UNSCALED_OFFSET: u16 = 0x1000;

        let mut o = 10;
        loop {
            b.components += 1;
            if b.components > MAX_COMPONENTS {
                return Err(Error::TooLarge);
            }
            let flags = u16_at(g, o).ok_or(Error::Malformed)?;
            let child = u16_at(g, o + 2).ok_or(Error::Malformed)?;
            o += 4;
            if flags & XY == 0 {
                return Err(Error::UnsupportedFormat);
            }
            let (dx, dy) = if flags & WORDS != 0 {
                let r = (i16_at(g, o), i16_at(g, o + 2));
                o += 4;
                r
            } else {
                let r = (u8_at(g, o), u8_at(g, o + 1));
                o += 2;
                (
                    r.0.map(|v| i16::from(v.cast_signed())),
                    r.1.map(|v| i16::from(v.cast_signed())),
                )
            };
            let (dx, dy) = (
                i64::from(dx.ok_or(Error::Malformed)?),
                i64::from(dy.ok_or(Error::Malformed)?),
            );
            let f2 = |at: usize| i16_at(g, at).map(i64::from).ok_or(Error::Malformed);
            let mut m = Xform {
                a: ONE,
                b: 0,
                c: 0,
                d: ONE,
                dx,
                dy,
            };
            if flags & SCALE != 0 {
                m.a = f2(o)?;
                m.d = m.a;
                o += 2;
            } else if flags & XY_SCALE != 0 {
                m.a = f2(o)?;
                m.d = f2(o + 2)?;
                o += 4;
            } else if flags & TWO_BY_TWO != 0 {
                m.a = f2(o)?;
                m.b = f2(o + 2)?;
                m.c = f2(o + 4)?;
                m.d = f2(o + 6)?;
                o += 8;
            }
            if flags & SCALED_OFFSET != 0 && flags & UNSCALED_OFFSET == 0 {
                m.dx = (dx * m.a + dy * m.c + ONE / 2) >> 14;
                m.dy = (dx * m.b + dy * m.d + ONE / 2) >> 14;
            }
            let first = b.pts.len();
            self.collect(child, depth + 1, b)?;
            for p in &mut b.pts[first..] {
                let (x, y) = (i64::from(p.x), i64::from(p.y));
                let nx = ((x * m.a + y * m.c + ONE / 2) >> 14) + m.dx;
                let ny = ((x * m.b + y * m.d + ONE / 2) >> 14) + m.dy;
                p.x = i32::try_from(nx).map_err(|_| Error::Malformed)?;
                p.y = i32::try_from(ny).map_err(|_| Error::Malformed)?;
            }
            if flags & MORE == 0 {
                return Ok(());
            }
        }
    }
}

/// Próxima coordenada (delta) de um glifo simples. `short` e `same` são os
/// bits de "um byte" e "mesmo valor / sinal positivo" do eixo.
fn coord(g: &[u8], o: &mut usize, flags: u8, short: u8, same: u8) -> Result<i32, Error> {
    if flags & short != 0 {
        let v = i32::from(u8_at(g, *o).ok_or(Error::Malformed)?);
        *o += 1;
        Ok(if flags & same != 0 { v } else { -v })
    } else if flags & same != 0 {
        Ok(0)
    } else {
        let v = i32::from(i16_at(g, *o).ok_or(Error::Malformed)?);
        *o += 2;
        Ok(v)
    }
}

impl Builder {
    fn emit<S: Sink>(&self, sink: &mut S) {
        let mut start = 0;
        for &end in &self.ends {
            if let Some(c) = self.pts.get(start..=end) {
                emit_contour(c, sink);
            }
            start = end + 1;
        }
    }
}

/// Contorno TrueType (quadráticas com pontos implícitos entre dois pontos
/// fora da curva) como comandos do `Sink`. Contorno de um ponto só (âncora)
/// é ignorado. O ponto médio implícito arredonda para baixo.
fn emit_contour<S: Sink>(pts: &[Pt], sink: &mut S) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    let mid = |a: Pt, b: Pt| ((a.x + b.x) >> 1, (a.y + b.y) >> 1);
    let (start, body) = if pts[0].on {
        ((pts[0].x, pts[0].y), &pts[1..])
    } else if pts[n - 1].on {
        ((pts[n - 1].x, pts[n - 1].y), &pts[..n - 1])
    } else {
        (mid(pts[0], pts[n - 1]), pts)
    };
    sink.move_to(start.0, start.1);
    let mut ctrl: Option<Pt> = None;
    for &p in body {
        if p.on {
            match ctrl.take() {
                Some(c) => sink.quad_to(c.x, c.y, p.x, p.y),
                None => sink.line_to(p.x, p.y),
            }
        } else {
            if let Some(c) = ctrl {
                let m = mid(c, p);
                sink.quad_to(c.x, c.y, m.0, m.1);
            }
            ctrl = Some(p);
        }
    }
    if let Some(c) = ctrl {
        sink.quad_to(c.x, c.y, start.0, start.1);
    }
    sink.close();
}
