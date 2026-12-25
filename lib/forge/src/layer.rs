//! Parte fixa guardada (ADR 0091): o que não muda entre os quadros é
//! desenhado uma vez, guardado, e devolvido só onde a parte viva vai.

use alloc::vec::Vec;

use crate::canvas::Target;
use crate::path::Rect;

/// Cópia dos pixels visíveis de uma [`Target`].
#[derive(Debug, Default)]
pub struct Layer {
    pixels: Vec<u32>,
    width: i32,
    height: i32,
}

impl Layer {
    /// Guarda os pixels de `t`, reaproveitando a memória já reservada.
    pub fn save(&mut self, t: &Target<'_>) {
        let w = usize::try_from(t.width).unwrap_or(0);
        self.width = t.width;
        self.height = t.height;
        let h = usize::try_from(t.height).unwrap_or(0);
        self.pixels.clear();
        // De uma vez: crescendo aos poucos a capacidade quase dobraria, e a
        // cópia de uma tela cheia já pesa na cota.
        self.pixels.reserve_exact(w * h);
        for y in 0..h {
            self.pixels
                .extend_from_slice(&t.pixels[y * t.stride..][..w]);
        }
    }

    /// Devolve a `t` os pixels guardados dentro de `r`, sem mistura. `false`
    /// (sem tocar em `t`) se `t` não tiver o tamanho do que foi guardado: o
    /// chamador desenha a parte fixa de novo.
    #[must_use]
    pub fn restore(&self, t: &mut Target<'_>, r: Rect) -> bool {
        if self.pixels.is_empty() || (t.width, t.height) != (self.width, self.height) {
            return false;
        }
        let r = r.intersect(Rect::new(0, 0, self.width, self.height));
        if r.is_empty() {
            return true;
        }
        let (w, x0, x1) = (self.width as usize, r.x0 as usize, r.x1 as usize);
        for y in r.y0 as usize..r.y1 as usize {
            t.pixels[y * t.stride..][x0..x1].copy_from_slice(&self.pixels[y * w..][x0..x1]);
        }
        true
    }
}
