//! Acumulador de cobertura por área (ponto fixo, determinístico).
//!
//! Cada aresta soma, por célula, a área assinada que ela cobre; a soma
//! prefixada de cada linha dá a cobertura. Unidade: 65536 = pixel inteiro.

use crate::fixed::{Fx, div_floor};
use crate::path::{Point, Poly};
use alloc::vec;
use alloc::vec::Vec;

/// Cobertura de um pixel inteiro no acumulador.
const FULL: i32 = 1 << 16;

/// Acumulador de uma região `w` × `h` (origem em 0,0 no espaço local).
pub(crate) struct Accum {
    w: i32,
    h: i32,
    stride: usize,
    cells: Vec<i32>,
}

impl Accum {
    /// Cria um acumulador zerado.
    pub(crate) fn new(w: i32, h: i32) -> Self {
        let stride = w as usize + 2;
        Self {
            w,
            h,
            stride,
            cells: vec![0; stride * h as usize],
        }
    }

    /// Soma as arestas de todos os subcaminhos (fechados implicitamente),
    /// deslocados por `(-ox, -oy)` em [`Fx`].
    pub(crate) fn add_polys(&mut self, polys: &[Poly], ox: Fx, oy: Fx) {
        for poly in polys {
            let n = poly.pts.len();
            for i in 0..n {
                let (a, b) = (poly.pts[i], poly.pts[(i + 1) % n]);
                self.line(
                    Point::new(a.x - ox, a.y - oy),
                    Point::new(b.x - ox, b.y - oy),
                );
            }
        }
    }

    fn line(&mut self, a: Point, b: Point) {
        if a.y == b.y {
            return;
        }
        let (dir, p0, p1) = if a.y < b.y { (1, a, b) } else { (-1, b, a) };
        let (y0, y1) = (i64::from(p0.y), i64::from(p1.y));
        let (x0, x1) = (i64::from(p0.x), i64::from(p1.x));
        let top = 0;
        let bot = i64::from(self.h) * 256;
        if y1 <= top || y0 >= bot {
            return;
        }
        let x_at = |y: i64| x0 + div_floor((x1 - x0) * (y - y0), y1 - y0);
        let ya0 = y0.max(top);
        let yb1 = y1.min(bot);
        let mut y = ya0;
        while y < yb1 {
            let next = ((y >> 8) + 1) << 8;
            let ye = next.min(yb1);
            let d = dir * i32::try_from(ye - y).unwrap_or(0);
            self.row((y >> 8) as usize, x_at(y), x_at(ye), d);
            y = ye;
        }
    }

    /// Soma um trecho de uma linha de varredura: x de `xa` a `xb` (Fx),
    /// com variação vertical assinada `d` (unidades de 1/256 de pixel).
    fn row(&mut self, r: usize, xa: i64, xb: i64, d: i32) {
        let (mut xl, mut xr) = if xa <= xb { (xa, xb) } else { (xb, xa) };
        let d0 = i64::from(d);
        let mut d = d0;
        let wmax = i64::from(self.w) * 256;
        let base = r * self.stride;
        let dx = xr - xl;
        if xr <= 0 {
            self.cells[base] += (d * 256) as i32;
            return;
        }
        if xl >= wmax {
            return;
        }
        if xl < 0 {
            let dl = d0 * (-xl) / dx;
            self.cells[base] += (dl * 256) as i32;
            d -= dl;
            xl = 0;
        }
        if xr > wmax {
            d -= d0 * (xr - wmax) / dx;
            xr = wmax;
        }
        let i0 = (xl >> 8) as usize;
        let i1 = (xr >> 8) as usize;
        if i0 == i1 {
            let mid = ((xl + xr) >> 1) - ((i0 as i64) << 8);
            self.cells[base + i0] += (d * (256 - mid)) as i32;
            self.cells[base + i0 + 1] += (d * mid) as i32;
            return;
        }
        let dxt = xr - xl;
        let part = |x: i64| d * (x - xl) / dxt;
        for i in i0..=i1 {
            let bl = xl.max((i as i64) << 8);
            let br = xr.min(((i as i64) + 1) << 8);
            let di = part(br) - part(bl);
            let mid = ((bl + br) >> 1) - ((i as i64) << 8);
            self.cells[base + i] += (di * (256 - mid)) as i32;
            self.cells[base + i + 1] += (di * mid) as i32;
        }
    }

    /// Chama `f(x, y, alfa)` (alfa 1..=255) para cada pixel coberto.
    pub(crate) fn coverage(&self, even_odd: bool, mut f: impl FnMut(i32, i32, u32)) {
        for y in 0..self.h {
            let row = &self.cells[y as usize * self.stride..][..self.w as usize];
            let mut acc = 0i32;
            for (x, c) in row.iter().enumerate() {
                acc += c;
                let mut m = acc.abs();
                if even_odd {
                    m %= 2 * FULL;
                    if m > FULL {
                        m = 2 * FULL - m;
                    }
                }
                let m = m.min(FULL);
                let a = ((i64::from(m) * 255 + 32768) >> 16) as u32;
                if a > 0 {
                    f(x as i32, y, a);
                }
            }
        }
    }
}
