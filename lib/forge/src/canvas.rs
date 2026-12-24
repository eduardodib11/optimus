//! Alvo de pixels, tela de desenho e lista de comandos.

use crate::color::{Color, over};
use crate::fixed::{Fx, from_px};
use crate::paint::Paint;
use crate::path::{Path, Rect, stroke};
use crate::raster::Accum;
use alloc::vec::Vec;

/// Pixels misturados desde o começo do processo: a medida determinística do
/// trabalho de desenho (T-743).
#[cfg(feature = "contagem")]
pub static MISTURADOS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Regra de preenchimento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    /// Não nulo: dentro se o número de voltas não é zero.
    NonZero,
    /// Par-ímpar: dentro se o número de cruzamentos é ímpar.
    EvenOdd,
}

/// Retângulo de pixels `ARGB8888` pré-multiplicados (`0xAARRGGBB`).
pub struct Target<'a> {
    /// Pixels, `stride` por linha.
    pub pixels: &'a mut [u32],
    /// Largura em pixels.
    pub width: i32,
    /// Altura em pixels.
    pub height: i32,
    /// Pixels por linha (>= `width`).
    pub stride: usize,
}

/// Soma de verificação FNV-1a de 64 bits dos pixels visíveis (linha a linha,
/// sem o enchimento do `stride`), para as imagens de referência.
#[must_use]
pub fn checksum(t: &Target<'_>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for y in 0..t.height as usize {
        for &p in &t.pixels[y * t.stride..][..t.width as usize] {
            for b in p.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

/// Comando de desenho.
#[derive(Clone, Debug)]
pub enum Command {
    /// Restringe o recorte à interseção com o retângulo (empilha).
    PushClip(Rect),
    /// Volta ao recorte anterior.
    PopClip,
    /// Preenche um retângulo de pixels inteiros.
    FillRect(Rect, Paint),
    /// Preenche um caminho.
    FillPath(Path, FillRule, Paint),
    /// Traça um caminho com a largura dada ([`Fx`]).
    StrokePath(Path, Fx, Paint),
}

/// Desenha numa [`Target`] respeitando um recorte retangular.
pub struct Canvas<'a, 'b> {
    target: &'b mut Target<'a>,
    clips: Vec<Rect>,
}

impl<'a, 'b> Canvas<'a, 'b> {
    /// Cria a tela; o recorte inicial é o alvo inteiro.
    pub fn new(target: &'b mut Target<'a>) -> Self {
        let full = Rect::new(0, 0, target.width, target.height);
        Self {
            target,
            clips: alloc::vec![full],
        }
    }

    fn clip(&self) -> Rect {
        self.clips.last().copied().unwrap_or(Rect::new(0, 0, 0, 0))
    }

    /// Limpa todo o alvo com `color` (sem mistura, ignora o recorte).
    pub fn clear(&mut self, color: Color) {
        let p = color.premul();
        for y in 0..self.target.height as usize {
            let row =
                &mut self.target.pixels[y * self.target.stride..][..self.target.width as usize];
            row.fill(p);
        }
    }

    /// Executa uma lista de comandos em ordem.
    pub fn run(&mut self, cmds: &[Command]) {
        for c in cmds {
            match c {
                Command::PushClip(r) => {
                    let n = self.clip().intersect(*r);
                    self.clips.push(n);
                }
                Command::PopClip => {
                    if self.clips.len() > 1 {
                        self.clips.pop();
                    }
                }
                Command::FillRect(r, p) => self.fill_rect(*r, p),
                Command::FillPath(path, rule, p) => self.fill_path(path, *rule, p),
                Command::StrokePath(path, w, p) => self.stroke_path(path, *w, p),
            }
        }
    }

    /// Preenche um retângulo de pixels inteiros.
    pub fn fill_rect(&mut self, r: Rect, paint: &Paint) {
        let r = r.intersect(self.clip());
        if r.is_empty() {
            return;
        }
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                self.blend(x, y, paint, 255);
            }
        }
    }

    /// Copia a imagem opaca `pixels` (`width` × `height`) para `r`, pelo
    /// vizinho mais próximo, respeitando o recorte. O canal alfa é ignorado.
    pub fn draw_image(&mut self, r: Rect, pixels: &[u32], width: i32, height: i32) {
        let (w, h) = (i64::from(r.x1 - r.x0), i64::from(r.y1 - r.y0));
        if width <= 0 || height <= 0 || pixels.len() as i64 != i64::from(width) * i64::from(height)
        {
            return;
        }
        let area = r.intersect(self.clip());
        if area.is_empty() {
            return;
        }
        for y in area.y0..area.y1 {
            let sy = i64::from(y - r.y0) * i64::from(height) / h;
            for x in area.x0..area.x1 {
                let sx = i64::from(x - r.x0) * i64::from(width) / w;
                let p = pixels[(sy * i64::from(width) + sx) as usize];
                self.target.pixels[y as usize * self.target.stride + x as usize] = p | 0xff00_0000;
            }
        }
    }

    /// Pinta `paint` com a cobertura de `mask` (um glifo), com o canto de
    /// cima à esquerda em `(x, y)`; respeita o recorte.
    pub fn draw_mask(&mut self, x: i32, y: i32, mask: &crate::text::Mask, paint: &Paint) {
        let r = Rect::new(
            x,
            y,
            x.saturating_add(mask.width),
            y.saturating_add(mask.height),
        )
        .intersect(self.clip());
        if r.is_empty() {
            return;
        }
        for py in r.y0..r.y1 {
            let row = &mask.data[(py - y) as usize * mask.width as usize..][..mask.width as usize];
            for px in r.x0..r.x1 {
                let a = row[(px - x) as usize];
                if a > 0 {
                    self.blend(px, py, paint, u32::from(a));
                }
            }
        }
    }

    /// Preenche um caminho com antialiasing.
    pub fn fill_path(&mut self, path: &Path, rule: FillRule, paint: &Paint) {
        let polys = path.flatten();
        self.fill_polys(&polys, rule, paint);
    }

    /// Traça um caminho (junções chanfradas, pontas retas).
    pub fn stroke_path(&mut self, path: &Path, width: Fx, paint: &Paint) {
        let outline = stroke(&path.flatten(), width);
        self.fill_path(&outline, FillRule::NonZero, paint);
    }

    fn fill_polys(&mut self, polys: &[crate::path::Poly], rule: FillRule, paint: &Paint) {
        let (mut minx, mut miny, mut maxx, mut maxy) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for p in polys.iter().flat_map(|p| &p.pts) {
            minx = minx.min(p.x);
            miny = miny.min(p.y);
            maxx = maxx.max(p.x);
            maxy = maxy.max(p.y);
        }
        if minx > maxx {
            return;
        }
        let bbox = Rect::new(minx >> 8, miny >> 8, (maxx >> 8) + 1, (maxy >> 8) + 1)
            .intersect(self.clip());
        if bbox.is_empty() {
            return;
        }
        let mut acc = Accum::new(bbox.x1 - bbox.x0, bbox.y1 - bbox.y0);
        acc.add_polys(polys, from_px(bbox.x0), from_px(bbox.y0));
        acc.coverage(rule == FillRule::EvenOdd, |x, y, a| {
            self.blend(bbox.x0 + x, bbox.y0 + y, paint, a);
        });
    }

    fn blend(&mut self, x: i32, y: i32, paint: &Paint, cov: u32) {
        #[cfg(feature = "contagem")]
        MISTURADOS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        let i = y as usize * self.target.stride + x as usize;
        let src = paint.pixel(x, y);
        self.target.pixels[i] = over(self.target.pixels[i], src, cov);
    }
}
