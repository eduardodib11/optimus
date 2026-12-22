//! Máscaras de glifos (cobertura de 8 bits) e cache com teto de memória.

use super::Mask;
use super::hint::{Mapper, Outline, Zones};
use super::scale;
use crate::fixed::Fx;
use crate::path::{Path, Poly};
use crate::raster::Accum;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use ofont::Font;

/// Maior lado de uma máscara, em pixels (maior que isso vira glifo vazio).
const MAX_SIDE: i32 = 1024;
/// Custo fixo de cada entrada, além dos pixels.
const OVERHEAD: usize = 64;

/// Identifica uma máscara: glifo, tamanho, passo de subpixel (0 a 3, em
/// quartos de pixel) e hinting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Key {
    pub gid: u16,
    pub size: Fx,
    pub sub: u8,
    pub hint: bool,
}

struct Entry {
    mask: Mask,
    used: u64,
}

/// Cache de glifos de uma fonte, com teto de bytes e remoção do menos
/// recente.
pub(super) struct GlyphCache {
    map: BTreeMap<Key, Entry>,
    bytes: usize,
    budget: usize,
    tick: u64,
    hits: u64,
    misses: u64,
}

impl GlyphCache {
    pub(super) fn new(budget: usize) -> Self {
        Self {
            map: BTreeMap::new(),
            bytes: 0,
            budget,
            tick: 0,
            hits: 0,
            misses: 0,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.map.len()
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(super) fn stats(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }

    pub(super) fn clear(&mut self) {
        self.map.clear();
        self.bytes = 0;
    }

    /// Máscara do glifo; desenha e guarda se ainda não existe.
    pub(super) fn get(&mut self, font: &Font<'_>, zones: &Zones, key: Key) -> &Mask {
        self.tick += 1;
        let tick = self.tick;
        if self.map.contains_key(&key) {
            self.hits += 1;
        } else {
            self.misses += 1;
            let mask = render(font, zones, key);
            self.bytes += mask.data.len() + OVERHEAD;
            self.map.insert(key, Entry { mask, used: tick });
            self.evict(key);
        }
        let e = self.map.get_mut(&key).expect("entrada acabou de entrar");
        e.used = tick;
        &e.mask
    }

    /// Remove as menos recentes até caber no teto (nunca a entrada `keep`).
    fn evict(&mut self, keep: Key) {
        while self.bytes > self.budget {
            let Some((&k, _)) = self
                .map
                .iter()
                .filter(|(k, _)| **k != keep)
                .min_by_key(|(_, e)| e.used)
            else {
                break;
            };
            if let Some(e) = self.map.remove(&k) {
                self.bytes -= e.mask.data.len() + OVERHEAD;
            }
        }
    }
}

/// Desenha um glifo: contorno → caminho em [`Fx`] → cobertura por área.
fn render(font: &Font<'_>, zones: &Zones, key: Key) -> Mask {
    let mut outline = Outline::default();
    if font.outline(key.gid, &mut outline).is_err() || outline.segs.is_empty() {
        return Mask::empty();
    }
    let upem = font.units_per_em();
    let mapper = if key.hint {
        Mapper::hinted(zones, &outline, key.size, upem)
    } else {
        Mapper::linear(key.size, upem)
    };
    let dx = Fx::from(key.sub) * 64;
    let px = |x: i32| scale(i64::from(x), key.size, upem) + dx;
    let py = |y: i32| -mapper.map(y);
    let mut path = Path::new();
    for s in &outline.segs {
        match *s {
            super::hint::Seg::Move(x, y) => path.move_to(px(x), py(y)),
            super::hint::Seg::Line(x, y) => path.line_to(px(x), py(y)),
            super::hint::Seg::Quad(cx, cy, x, y) => path.quad_to(px(cx), py(cy), px(x), py(y)),
            super::hint::Seg::Close => path.close(),
        };
    }
    rasterize(&path.flatten())
}

fn rasterize(polys: &[Poly]) -> Mask {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for p in polys.iter().flat_map(|p| &p.pts) {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    if x0 > x1 {
        return Mask::empty();
    }
    let (left, top) = (x0 >> 8, y0 >> 8);
    let (w, h) = (((x1 + 255) >> 8) - left, ((y1 + 255) >> 8) - top);
    if w <= 0 || h <= 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Mask::empty();
    }
    let mut acc = Accum::new(w, h);
    acc.add_polys(polys, left << 8, top << 8);
    let mut data: Vec<u8> = vec![0; w as usize * h as usize];
    acc.coverage(false, |x, y, a| {
        data[y as usize * w as usize + x as usize] = a as u8;
    });
    Mask {
        left,
        top,
        width: w,
        height: h,
        data,
    }
}
