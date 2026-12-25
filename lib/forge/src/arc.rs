//! Ângulos em inteiros e setor de anel (ADR 0091).

use crate::fixed::{Fx, isqrt};
use crate::path::{Path, Point};

/// Uma volta. Os ângulos são em 1/65536 de volta, do topo, no sentido do
/// relógio.
pub const TURN: u32 = 1 << 16;

/// Um quarto de volta.
const QUARTER: u32 = TURN / 4;
/// 1,0 em 2.30.
const UM: i64 = 1 << 30;
/// π/2 em 2.30.
const MEIO_PI: i64 = 1_686_629_713;

/// Seno de um ângulo do primeiro quadrante (0 a [`QUARTER`]), em 2.30, pela
/// série de Taylor até x¹¹ (erro abaixo de 1e-7).
fn quadrante(a: u32) -> i64 {
    let x = i64::from(a) * MEIO_PI / i64::from(QUARTER);
    let x2 = (x * x) >> 30;
    let mut s = UM;
    for d in [110, 72, 42, 20, 6] {
        s = UM - ((x2 * s) >> 30) / d;
    }
    (x * s) >> 30
}

/// Seno e cosseno de `angle` (em 1/65536 de volta), em 2.30.
#[must_use]
pub fn sin_cos(angle: u32) -> (i64, i64) {
    let a = angle % TURN;
    let r = a % QUARTER;
    let (s, c) = (quadrante(r), quadrante(QUARTER - r));
    match a / QUARTER {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Ponto a `raio` do centro, na direção de `angle`.
fn polar(centro: Point, raio: Fx, angle: u32) -> Point {
    let (s, c) = sin_cos(angle);
    let proj = |k: i64| Fx::try_from((i64::from(raio) * k + UM / 2) >> 30).unwrap_or(0);
    Point::new(centro.x + proj(s), centro.y - proj(c))
}

/// Segmentos de reta para um arco: erro de corda de até 1/16 de pixel.
pub(crate) fn passos(raio: Fx, sweep: u32) -> u32 {
    let r = u64::from(raio.unsigned_abs().div_ceil(256));
    // n = arco em radianos * raiz(2r), arredondado para cima; 411775 é 2π em
    // 16.16.
    let n = (u64::from(sweep) * 411_775 * (isqrt(2 * r) + 1)).div_ceil(1 << 32);
    u32::try_from(n).unwrap_or(u32::MAX).clamp(1, 512)
}

impl Path {
    /// Arco de `start` até `start + sweep` (negativo volta), começando um
    /// subcaminho (`novo`) ou continuando o atual.
    fn arco(&mut self, centro: Point, raio: Fx, start: u32, sweep: i64, novo: bool) {
        let n = i64::from(passos(
            raio,
            u32::try_from(sweep.unsigned_abs()).unwrap_or(TURN),
        ));
        for i in 0..=n {
            let a = (i64::from(start) + sweep * i / n).rem_euclid(i64::from(TURN));
            let p = polar(centro, raio, u32::try_from(a).unwrap_or(0));
            if i == 0 && novo {
                self.move_to(p.x, p.y);
            } else {
                self.line_to(p.x, p.y);
            }
        }
    }

    /// Acrescenta o setor do anel entre os raios `inner` e `outer`, de `start`
    /// por `sweep` (em 1/65536 de volta, do topo, no sentido do relógio; no
    /// máximo uma volta). `inner` zero dá uma fatia; `sweep` de [`TURN`] dá o
    /// anel inteiro. Vários setores podem ir no mesmo caminho; preencha com
    /// [`crate::FillRule::NonZero`].
    pub fn ring_sector(
        &mut self,
        center: Point,
        inner: Fx,
        outer: Fx,
        start: u32,
        sweep: u32,
    ) -> &mut Self {
        let inner = inner.max(0);
        if outer <= inner || sweep == 0 {
            return self;
        }
        let sweep = sweep.min(TURN);
        let start = start % TURN;
        let fim = (start + sweep) % TURN;
        let volta = sweep == TURN;
        self.arco(center, outer, start, i64::from(sweep), true);
        if inner > 0 {
            // Na volta inteira o furo é outro subcaminho, ao contrário, sem
            // emenda entre os dois.
            if volta {
                self.close();
            }
            self.arco(center, inner, fim, -i64::from(sweep), volta);
        } else if !volta {
            self.line_to(center.x, center.y);
        }
        self.close()
    }
}
