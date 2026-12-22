//! Geometria: pontos, retângulos e caminhos (com achatamento de curvas).

use crate::fixed::{Fx, ONE, isqrt};
use alloc::vec::Vec;

/// Ponto em ponto fixo 24.8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    /// Abscissa.
    pub x: Fx,
    /// Ordenada.
    pub y: Fx,
}

impl Point {
    /// Cria um ponto.
    #[must_use]
    pub const fn new(x: Fx, y: Fx) -> Self {
        Self { x, y }
    }
}

/// Retângulo de pixels inteiros, meio aberto: `x0..x1` por `y0..y1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Borda esquerda (inclusa).
    pub x0: i32,
    /// Borda de cima (inclusa).
    pub y0: i32,
    /// Borda direita (exclusa).
    pub x1: i32,
    /// Borda de baixo (exclusa).
    pub y1: i32,
}

impl Rect {
    /// Cria um retângulo.
    #[must_use]
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// Interseção; vazia (`x0 >= x1`) quando não se tocam.
    #[must_use]
    pub fn intersect(self, o: Self) -> Self {
        Self::new(
            self.x0.max(o.x0),
            self.y0.max(o.y0),
            self.x1.min(o.x1),
            self.y1.min(o.y1),
        )
    }

    /// `true` se não cobre nenhum pixel.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Cubic(Point, Point, Point),
    Close,
}

/// Subcaminho achatado em linhas.
pub(crate) struct Poly {
    pub pts: Vec<Point>,
    pub closed: bool,
}

/// Caminho de linhas e curvas quadráticas e cúbicas.
#[derive(Clone, Debug, Default)]
pub struct Path {
    segs: Vec<Seg>,
}

/// `kappa` (0,5523) em 16.16: círculo por quatro cúbicas.
const KAPPA: i64 = 36195;

impl Path {
    /// Caminho vazio.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Começa um subcaminho.
    pub fn move_to(&mut self, x: Fx, y: Fx) -> &mut Self {
        self.segs.push(Seg::Move(Point::new(x, y)));
        self
    }

    /// Linha até o ponto.
    pub fn line_to(&mut self, x: Fx, y: Fx) -> &mut Self {
        self.segs.push(Seg::Line(Point::new(x, y)));
        self
    }

    /// Curva quadrática (controle, fim).
    pub fn quad_to(&mut self, cx: Fx, cy: Fx, x: Fx, y: Fx) -> &mut Self {
        self.segs
            .push(Seg::Quad(Point::new(cx, cy), Point::new(x, y)));
        self
    }

    /// Curva cúbica (dois controles, fim).
    pub fn cubic_to(&mut self, c1: Point, c2: Point, end: Point) -> &mut Self {
        self.segs.push(Seg::Cubic(c1, c2, end));
        self
    }

    /// Fecha o subcaminho.
    pub fn close(&mut self) -> &mut Self {
        self.segs.push(Seg::Close);
        self
    }

    /// Retângulo (coordenadas em [`Fx`], sentido horário na tela).
    #[must_use]
    pub fn rect(x: Fx, y: Fx, w: Fx, h: Fx) -> Self {
        let mut p = Self::new();
        p.move_to(x, y)
            .line_to(x + w, y)
            .line_to(x + w, y + h)
            .line_to(x, y + h)
            .close();
        p
    }

    /// Retângulo de cantos arredondados de raio `r` (limitado à meia largura
    /// e meia altura).
    #[must_use]
    pub fn rounded_rect(x: Fx, y: Fx, w: Fx, h: Fx, r: Fx) -> Self {
        let r = r.clamp(0, (w / 2).min(h / 2));
        let k = i32::try_from((i64::from(r) * KAPPA) >> 16).unwrap_or(0);
        let (x1, y1) = (x + w, y + h);
        let pt = Point::new;
        let mut p = Self::new();
        p.move_to(x + r, y)
            .line_to(x1 - r, y)
            .cubic_to(pt(x1 - r + k, y), pt(x1, y + r - k), pt(x1, y + r))
            .line_to(x1, y1 - r)
            .cubic_to(pt(x1, y1 - r + k), pt(x1 - r + k, y1), pt(x1 - r, y1))
            .line_to(x + r, y1)
            .cubic_to(pt(x + r - k, y1), pt(x, y1 - r + k), pt(x, y1 - r))
            .line_to(x, y + r)
            .cubic_to(pt(x, y + r - k), pt(x + r - k, y), pt(x + r, y))
            .close();
        p
    }

    /// Elipse inscrita no retângulo, por quatro cúbicas.
    #[must_use]
    pub fn ellipse(x: Fx, y: Fx, w: Fx, h: Fx) -> Self {
        let (rx, ry) = (w / 2, h / 2);
        let (cx, cy) = (x + rx, y + ry);
        let kx = i32::try_from((i64::from(rx) * KAPPA) >> 16).unwrap_or(0);
        let ky = i32::try_from((i64::from(ry) * KAPPA) >> 16).unwrap_or(0);
        let pt = Point::new;
        let mut p = Self::new();
        p.move_to(cx + rx, cy)
            .cubic_to(pt(cx + rx, cy + ky), pt(cx + kx, cy + ry), pt(cx, cy + ry))
            .cubic_to(pt(cx - kx, cy + ry), pt(cx - rx, cy + ky), pt(cx - rx, cy))
            .cubic_to(pt(cx - rx, cy - ky), pt(cx - kx, cy - ry), pt(cx, cy - ry))
            .cubic_to(pt(cx + kx, cy - ry), pt(cx + rx, cy - ky), pt(cx + rx, cy))
            .close();
        p
    }

    /// Achata o caminho em subcaminhos de linhas (erro máximo ~1/16 de pixel).
    pub(crate) fn flatten(&self) -> Vec<Poly> {
        let mut out: Vec<Poly> = Vec::new();
        let mut cur: Option<Poly> = None;
        let mut last = Point::new(0, 0);
        for &s in &self.segs {
            match s {
                Seg::Move(p) => {
                    out.extend(cur.take());
                    cur = Some(Poly {
                        pts: alloc::vec![p],
                        closed: false,
                    });
                    last = p;
                }
                Seg::Close => {
                    if let Some(mut c) = cur.take() {
                        c.closed = true;
                        last = c.pts[0];
                        out.push(c);
                    }
                }
                _ => {
                    let c = cur.get_or_insert_with(|| Poly {
                        pts: alloc::vec![last],
                        closed: false,
                    });
                    match s {
                        Seg::Line(p) => c.pts.push(p),
                        Seg::Quad(c1, p) => curve(&mut c.pts, &[last, c1, p]),
                        Seg::Cubic(c1, c2, p) => curve(&mut c.pts, &[last, c1, c2, p]),
                        _ => {}
                    }
                    last = *c.pts.last().unwrap_or(&last);
                }
            }
        }
        out.extend(cur);
        out
    }
}

/// Soma de `|p0 - 2·p1 + p2|` em norma L1.
fn second_diff(a: Point, b: Point, c: Point) -> u64 {
    let dx = i64::from(a.x) - 2 * i64::from(b.x) + i64::from(c.x);
    let dy = i64::from(a.y) - 2 * i64::from(b.y) + i64::from(c.y);
    dx.unsigned_abs() + dy.unsigned_abs()
}

/// Acrescenta os pontos de uma curva de 3 ou 4 pontos de controle (sem o
/// primeiro). Avalia com Bernstein em inteiros, então é determinística.
fn curve(out: &mut Vec<Point>, c: &[Point]) {
    let dd = if c.len() == 3 {
        second_diff(c[0], c[1], c[2])
    } else {
        second_diff(c[0], c[1], c[2]).max(second_diff(c[1], c[2], c[3]))
    };
    // Erro ~ dd / (4 n²); alvo 16 unidades (1/16 px).
    let n = (1 + isqrt(dd / 64)).min(64);
    let n = i64::try_from(n).unwrap_or(1);
    for i in 1..=n {
        let u = n - i;
        let (mut x, mut y);
        if c.len() == 3 {
            let w = [u * u, 2 * i * u, i * i];
            let d = n * n;
            x = w
                .iter()
                .zip(c)
                .map(|(w, p)| w * i64::from(p.x))
                .sum::<i64>();
            y = w
                .iter()
                .zip(c)
                .map(|(w, p)| w * i64::from(p.y))
                .sum::<i64>();
            x = (x + d / 2).div_euclid(d);
            y = (y + d / 2).div_euclid(d);
        } else {
            let w = [u * u * u, 3 * i * u * u, 3 * i * i * u, i * i * i];
            let d = n * n * n;
            x = w
                .iter()
                .zip(c)
                .map(|(w, p)| w * i64::from(p.x))
                .sum::<i64>();
            y = w
                .iter()
                .zip(c)
                .map(|(w, p)| w * i64::from(p.y))
                .sum::<i64>();
            x = (x + d / 2).div_euclid(d);
            y = (y + d / 2).div_euclid(d);
        }
        out.push(Point::new(
            i32::try_from(x).unwrap_or(0),
            i32::try_from(y).unwrap_or(0),
        ));
    }
}

/// Converte o traço de `polys` com largura `width` em polígonos para
/// preenchimento não nulo: um quadrilátero por segmento e um triângulo
/// (chanfro) na junção, todos com a mesma orientação.
pub(crate) fn stroke(polys: &[Poly], width: Fx) -> Path {
    let half = i64::from(width.max(ONE / 8)) / 2;
    let mut out = Path::new();
    for poly in polys {
        let mut pts: Vec<Point> = Vec::with_capacity(poly.pts.len());
        for &p in &poly.pts {
            if pts.last() != Some(&p) {
                pts.push(p);
            }
        }
        if poly.closed && pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        let n = pts.len();
        let nseg = if poly.closed { n } else { n.saturating_sub(1) };
        // Normal (já na espessura) de cada segmento; `None` se degenerado.
        let normal = |i: usize| -> Option<(Point, Point)> {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (dx, dy) = (i64::from(b.x - a.x), i64::from(b.y - a.y));
            let len = i64::try_from(isqrt((dx * dx + dy * dy).unsigned_abs())).ok()?;
            if len == 0 {
                return None;
            }
            let nx = i32::try_from(-dy * half / len).ok()?;
            let ny = i32::try_from(dx * half / len).ok()?;
            Some((Point::new(nx, ny), Point::new(dx as i32, dy as i32)))
        };
        for i in 0..nseg {
            let Some((nv, _)) = normal(i) else { continue };
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            out.move_to(a.x + nv.x, a.y + nv.y)
                .line_to(b.x + nv.x, b.y + nv.y)
                .line_to(b.x - nv.x, b.y - nv.y)
                .line_to(a.x - nv.x, a.y - nv.y)
                .close();
            let j = i + 1;
            if j >= nseg && !poly.closed {
                continue;
            }
            let Some((nw, dw)) = normal(j % n) else {
                continue;
            };
            let (_, dv) = normal(i).unwrap_or((nv, nv));
            let cross = i64::from(dv.x) * i64::from(dw.y) - i64::from(dv.y) * i64::from(dw.x);
            if cross == 0 {
                continue;
            }
            // Lado de fora da curva: para a esquerda da tela (cross > 0) é -n.
            let s = if cross > 0 { -1 } else { 1 };
            let v = b;
            let p1 = Point::new(v.x + s * nv.x, v.y + s * nv.y);
            let p2 = Point::new(v.x + s * nw.x, v.y + s * nw.y);
            // Orientação do quadrilátero acima: área com sinal negativa.
            let area = i64::from(p1.x - v.x) * i64::from(p2.y - v.y)
                - i64::from(p1.y - v.y) * i64::from(p2.x - v.x);
            let (p1, p2) = if area < 0 { (p1, p2) } else { (p2, p1) };
            out.move_to(v.x, v.y)
                .line_to(p1.x, p1.y)
                .line_to(p2.x, p2.y)
                .close();
        }
    }
    out
}
