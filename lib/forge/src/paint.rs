//! Tintas: cor sólida e gradientes linear e radial (ponto fixo).

use crate::color::Color;
use crate::fixed::{Fx, isqrt};
use crate::path::Point;
use alloc::vec::Vec;

/// Parada de gradiente; `pos` em 16.16 (0 a 65536), em ordem crescente.
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    /// Posição, 0 a 65536.
    pub pos: u32,
    /// Cor na parada.
    pub color: Color,
}

/// Como pintar o interior de uma forma.
#[derive(Clone, Debug)]
pub enum Paint {
    /// Cor sólida.
    Solid(Color),
    /// Gradiente linear de `from` a `to`.
    Linear {
        /// Início (t = 0).
        from: Point,
        /// Fim (t = 1).
        to: Point,
        /// Paradas (ao menos uma).
        stops: Vec<Stop>,
    },
    /// Gradiente radial: t = distância ao centro / raio.
    Radial {
        /// Centro.
        center: Point,
        /// Raio (> 0).
        radius: Fx,
        /// Paradas (ao menos uma).
        stops: Vec<Stop>,
    },
}

impl Paint {
    /// Pixel pré-multiplicado no centro do pixel `(x, y)`.
    pub(crate) fn pixel(&self, x: i32, y: i32) -> u32 {
        let (px, py) = (i64::from(x) * 256 + 128, i64::from(y) * 256 + 128);
        match self {
            Self::Solid(c) => c.premul(),
            Self::Linear { from, to, stops } => {
                let (dx, dy) = (i64::from(to.x - from.x), i64::from(to.y - from.y));
                let den = dx * dx + dy * dy;
                let t = if den == 0 {
                    0
                } else {
                    let num = (px - i64::from(from.x)) * dx + (py - i64::from(from.y)) * dy;
                    num * 65536 / den
                };
                at(stops, t)
            }
            Self::Radial {
                center,
                radius,
                stops,
            } => {
                let (dx, dy) = (px - i64::from(center.x), py - i64::from(center.y));
                let dist = i64::try_from(isqrt((dx * dx + dy * dy).unsigned_abs())).unwrap_or(0);
                at(stops, dist * 65536 / i64::from((*radius).max(1)))
            }
        }
    }
}

/// Cor do gradiente em `t` (16.16), interpolada sem pré-multiplicar.
fn at(stops: &[Stop], t: i64) -> u32 {
    let Some(first) = stops.first() else { return 0 };
    let t = t.clamp(0, 65536);
    if t <= i64::from(first.pos) {
        return first.color.premul();
    }
    for w in stops.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t <= i64::from(b.pos) {
            let span = i64::from(b.pos - a.pos).max(1);
            let k = t - i64::from(a.pos);
            let mix = |x: u8, y: u8| {
                let v = i64::from(x) * (span - k) + i64::from(y) * k;
                u8::try_from((v + span / 2) / span).unwrap_or(255)
            };
            return Color::rgba(
                mix(a.color.r, b.color.r),
                mix(a.color.g, b.color.g),
                mix(a.color.b, b.color.b),
                mix(a.color.a, b.color.a),
            )
            .premul();
        }
    }
    stops.last().map_or(0, |s| s.color.premul())
}
