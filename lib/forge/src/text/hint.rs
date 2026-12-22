//! Hinting leve, só vertical (ADR 0075, item 7).
//!
//! O bytecode TrueType não é executado. Em vez dele, por tamanho e por
//! glifo, montamos uma função monótona por partes que leva a coordenada Y
//! da fonte à grade de pixels:
//!
//! - as **zonas de alinhamento** da fonte (linha de base, altura do `x`,
//!   altura da maiúscula, ascendente e descendente, com o excesso das
//!   letras redondas) viram uma linha de pixel inteira;
//! - cada **haste horizontal** (duas arestas retas horizontais próximas
//!   que se sobrepõem em X) ganha espessura de ao menos um pixel e uma
//!   aresta na grade (a que está numa zona, ou a de baixo).
//!
//! Entre dois pontos fixos a função interpola; fora deles só translada.
//! O X nunca é alterado: o texto continua com avanços fracionários.

use super::scale;
use crate::fixed::{Fx, ONE};
use alloc::vec::Vec;
use ofont::{Font, Sink};

/// Segmento de um contorno em unidades da fonte (Y para cima).
#[derive(Clone, Copy, Debug)]
pub(super) enum Seg {
    Move(i32, i32),
    Line(i32, i32),
    Quad(i32, i32, i32, i32),
    Close,
}

/// Contorno de um glifo.
#[derive(Default)]
pub(super) struct Outline {
    pub segs: Vec<Seg>,
}

impl Sink for Outline {
    fn move_to(&mut self, x: i32, y: i32) {
        self.segs.push(Seg::Move(x, y));
    }
    fn line_to(&mut self, x: i32, y: i32) {
        self.segs.push(Seg::Line(x, y));
    }
    fn quad_to(&mut self, cx: i32, cy: i32, x: i32, y: i32) {
        self.segs.push(Seg::Quad(cx, cy, x, y));
    }
    fn close(&mut self) {
        self.segs.push(Seg::Close);
    }
}

/// Aresta reta horizontal: `y` e o intervalo `x0..x1` (em unidades).
#[derive(Clone, Copy)]
struct Edge {
    y: i32,
    x0: i32,
    x1: i32,
}

impl Outline {
    fn horizontal_edges(&self) -> Vec<Edge> {
        let mut out = Vec::new();
        let (mut start, mut cur) = ((0, 0), (0, 0));
        let mut push = |a: (i32, i32), b: (i32, i32)| {
            if a.1 == b.1 && a.0 != b.0 {
                out.push(Edge {
                    y: a.1,
                    x0: a.0.min(b.0),
                    x1: a.0.max(b.0),
                });
            }
        };
        for &s in &self.segs {
            match s {
                Seg::Move(x, y) => {
                    start = (x, y);
                    cur = start;
                }
                Seg::Line(x, y) => {
                    push(cur, (x, y));
                    cur = (x, y);
                }
                Seg::Quad(_, _, x, y) => cur = (x, y),
                Seg::Close => {
                    push(cur, start);
                    cur = start;
                }
            }
        }
        out
    }
}

/// Zona de alinhamento de uma fonte, em unidades.
#[derive(Clone, Copy, Debug)]
struct Zone {
    lo: i32,
    hi: i32,
    flat: i32,
}

/// Zonas de alinhamento de uma fonte (calculadas uma vez).
#[derive(Clone, Debug, Default)]
pub(super) struct Zones {
    zones: Vec<Zone>,
}

impl Zones {
    /// Mede as zonas nas letras `o`, `x`, `H`, `O`, `l` e `p`.
    pub(super) fn new(font: &Font<'_>) -> Self {
        let b = |c: char| font.glyph_bounds(font.glyph_id(c));
        let mut zones = Vec::new();
        let mut add = |flat: Option<i32>, over: Option<i32>| {
            if let Some(f) = flat {
                let o = over.unwrap_or(f);
                zones.push(Zone {
                    lo: f.min(o),
                    hi: f.max(o),
                    flat: f,
                });
            }
        };
        let (o, x, h, big_o) = (b('o'), b('x'), b('H'), b('O'));
        add(Some(0), o.map(|v| i32::from(v.y_min)));
        add(x.map(|v| i32::from(v.y_max)), o.map(|v| i32::from(v.y_max)));
        add(
            h.map(|v| i32::from(v.y_max)),
            big_o.map(|v| i32::from(v.y_max)),
        );
        add(b('l').map(|v| i32::from(v.y_max)), None);
        add(b('p').map(|v| i32::from(v.y_min)), None);
        zones.sort_by_key(|z| z.flat);
        // Zonas que se tocam: fica a primeira.
        let mut kept: Vec<Zone> = Vec::new();
        for z in zones {
            if kept.last().is_none_or(|k| z.lo > k.hi) {
                kept.push(z);
            }
        }
        Self { zones: kept }
    }
}

/// Função Y (unidades) → Y (Fx, para cima) de um glifo num tamanho.
pub(super) struct Mapper {
    knots: Vec<(i32, Fx)>,
    size: Fx,
    upem: u16,
}

fn round_px(v: Fx) -> Fx {
    (v + ONE / 2) & !(ONE - 1)
}

impl Mapper {
    /// Mapa sem hinting: só a escala.
    pub(super) fn linear(size: Fx, upem: u16) -> Self {
        Self {
            knots: Vec::new(),
            size,
            upem,
        }
    }

    /// Mapa com zonas e hastes do glifo.
    pub(super) fn hinted(zones: &Zones, outline: &Outline, size: Fx, upem: u16) -> Self {
        let sc = |v: i32| scale(i64::from(v), size, upem);
        let mut knots: Vec<(i32, Fx)> = Vec::new();
        let zone_of = |y: i32| zones.zones.iter().find(|z| (z.lo..=z.hi).contains(&y));
        for z in &zones.zones {
            let s = round_px(sc(z.flat));
            knots.push((z.lo, s));
            knots.push((z.hi, s));
        }
        let edges = outline.horizontal_edges();
        let max_stem = i32::from(upem) / 5;
        for e in &edges {
            // Aresta de cima mais próxima que se sobrepõe em X.
            let top = edges
                .iter()
                .filter(|f| f.y > e.y && f.y - e.y <= max_stem && f.x0 < e.x1 && e.x0 < f.x1)
                .min_by_key(|f| f.y);
            let Some(f) = top else { continue };
            let t = (sc(f.y) - sc(e.y)).max(ONE);
            let t = round_px(t).max(ONE);
            let (s0, s1) = match (zone_of(e.y), zone_of(f.y)) {
                (Some(z), _) => {
                    let s = round_px(sc(z.flat));
                    (s, s + t)
                }
                (None, Some(z)) => {
                    let s = round_px(sc(z.flat));
                    (s - t, s)
                }
                (None, None) => {
                    let s = round_px(sc(e.y));
                    (s, s + t)
                }
            };
            knots.push((e.y, s0));
            knots.push((f.y, s1));
        }
        knots.sort_by_key(|k| k.0);
        // Monótono: descarta repetidos e retrocessos.
        let mut kept: Vec<(i32, Fx)> = Vec::new();
        for k in knots {
            match kept.last() {
                Some(l) if k.0 == l.0 || k.1 < l.1 => {}
                _ => kept.push(k),
            }
        }
        Self {
            knots: kept,
            size,
            upem,
        }
    }

    /// Y da fonte (para cima) em pixels (para cima, [`Fx`]).
    pub(super) fn map(&self, y: i32) -> Fx {
        let sc = |v: i64| scale(v, self.size, self.upem);
        let (Some(&first), Some(&last)) = (self.knots.first(), self.knots.last()) else {
            return sc(i64::from(y));
        };
        if y <= first.0 {
            return first.1 + sc(i64::from(y - first.0));
        }
        if y >= last.0 {
            return last.1 + sc(i64::from(y - last.0));
        }
        let i = self.knots.partition_point(|k| k.0 <= y) - 1;
        let (a, b) = (self.knots[i], self.knots[i + 1]);
        let (du, ds) = (i64::from(b.0 - a.0), i64::from(b.1 - a.1));
        let n = i64::from(y - a.0) * ds;
        a.1 + i32::try_from((2 * n + du).div_euclid(2 * du)).unwrap_or(0)
    }
}
