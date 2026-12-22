//! Texto (T-712b, ADR 0075, item 7): glifos do [`ofont`] desenhados pelo
//! rasterizador do `forge`.
//!
//! - **Shaping** ([`shape`]): caractere → glifo, `ccmp`, ligaduras, `tnum`,
//!   kerning e marcas combinantes, para latim, grego e cirílico.
//! - **Hinting leve** (veja o módulo `hint`): só vertical; alinha a linha de
//!   base, as alturas e as hastes horizontais à grade de pixels. O X
//!   fica fracionário (quartos de pixel no desenho).
//! - **Cache** de máscaras de glifo por (glifo, tamanho, quarto de pixel,
//!   hinting), com teto de memória e remoção do menos recente.
//!
//! Tudo em ponto fixo e determinístico: a mesma fonte, texto e tamanho
//! dão sempre os mesmos pixels (testes por soma de verificação).

mod cache;
mod hint;
mod shape;

use crate::canvas::Canvas;
use crate::fixed::{Fx, ONE, div_floor};
use crate::paint::Paint;
use cache::{GlyphCache, Key};
use hint::Zones;
use ofont::Font;

pub use shape::{Features, MAX_CHARS, Placed, Shaped, shape};

/// Menor tamanho aceito (px por em).
pub const MIN_SIZE: Fx = ONE;
/// Maior tamanho aceito (px por em).
pub const MAX_SIZE: Fx = 256 * ONE;
/// Acima deste tamanho o hinting é desligado (px por em).
pub const MAX_HINT_SIZE: Fx = 48 * ONE;

/// `v` unidades da fonte em pixels [`Fx`], arredondado (meio para cima).
pub(crate) fn scale(v: i64, size: Fx, upem: u16) -> Fx {
    let d = i64::from(upem);
    let n = v * i64::from(size);
    i32::try_from(div_floor(2 * n + d, 2 * d)).unwrap_or(if n < 0 { i32::MIN } else { i32::MAX })
}

/// Cobertura de 8 bits de um glifo, relativa à origem (linha de base, X da
/// caneta): `left` e `top` são os da primeira coluna e da primeira linha
/// (`top` negativo = acima da linha de base).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mask {
    pub(crate) left: i32,
    pub(crate) top: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) data: alloc::vec::Vec<u8>,
}

impl Mask {
    pub(crate) fn empty() -> Self {
        Self {
            left: 0,
            top: 0,
            width: 0,
            height: 0,
            data: alloc::vec::Vec::new(),
        }
    }

    /// Coluna da esquerda, relativa à caneta.
    #[must_use]
    pub fn left(&self) -> i32 {
        self.left
    }

    /// Linha de cima, relativa à linha de base (negativa = acima).
    #[must_use]
    pub fn top(&self) -> i32 {
        self.top
    }

    /// Largura em pixels.
    #[must_use]
    pub fn width(&self) -> i32 {
        self.width
    }

    /// Altura em pixels.
    #[must_use]
    pub fn height(&self) -> i32 {
        self.height
    }

    /// Cobertura (0 a 255), `width` por linha.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

/// Como desenhar um trecho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    /// Tamanho em px por em ([`Fx`]); limitado a [`MIN_SIZE`]..=[`MAX_SIZE`].
    pub size: Fx,
    /// Características do shaping.
    pub features: Features,
    /// Hinting leve (só vale até [`MAX_HINT_SIZE`]).
    pub hint: bool,
}

impl Style {
    /// Estilo padrão (ligaduras, kerning e hinting) no tamanho dado.
    #[must_use]
    pub fn new(size: Fx) -> Self {
        Self {
            size,
            features: Features::default(),
            hint: true,
        }
    }

    fn clamped(self) -> Self {
        Self {
            size: self.size.clamp(MIN_SIZE, MAX_SIZE),
            ..self
        }
    }
}

/// Métricas de linha, em pixels ([`Fx`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineMetrics {
    /// Da linha de base ao topo da linha.
    pub ascent: Fx,
    /// Da linha de base ao fundo da linha (positivo).
    pub descent: Fx,
    /// Espaço extra entre linhas.
    pub gap: Fx,
}

impl LineMetrics {
    /// Distância entre linhas de base: ascendente + descendente + espaço.
    #[must_use]
    pub fn height(&self) -> Fx {
        self.ascent + self.descent + self.gap
    }
}

/// Uma fonte pronta para desenhar: o [`Font`], as zonas do hinting e o
/// cache de glifos.
pub struct Face<'f> {
    font: Font<'f>,
    zones: Zones,
    cache: GlyphCache,
}

impl<'f> Face<'f> {
    /// Cria a face; `cache_bytes` é o teto de memória das máscaras.
    #[must_use]
    pub fn new(font: Font<'f>, cache_bytes: usize) -> Self {
        let zones = Zones::new(&font);
        Self {
            font,
            zones,
            cache: GlyphCache::new(cache_bytes),
        }
    }

    /// A fonte.
    #[must_use]
    pub fn font(&self) -> &Font<'f> {
        &self.font
    }

    /// Métricas de linha no tamanho do estilo.
    #[must_use]
    pub fn metrics(&self, style: Style) -> LineMetrics {
        let s = style.clamped().size;
        let (u, f) = (self.font.units_per_em(), &self.font);
        LineMetrics {
            ascent: scale(i64::from(f.ascender()), s, u),
            descent: scale(-i64::from(f.descender()), s, u),
            gap: scale(i64::from(f.line_gap()), s, u),
        }
    }

    /// Formata um trecho no estilo.
    #[must_use]
    pub fn shape(&self, text: &str, style: Style) -> Shaped {
        let st = style.clamped();
        shape(&self.font, text, st.size, st.features)
    }

    /// Largura do trecho.
    #[must_use]
    pub fn measure(&self, text: &str, style: Style) -> Fx {
        self.shape(text, style).advance
    }

    /// Desenha o trecho com a origem em `(x, baseline)` ([`Fx`]): a linha
    /// de base cai na linha de pixels mais próxima e cada glifo no quarto
    /// de pixel mais próximo. Devolve o avanço do trecho.
    pub fn draw(
        &mut self,
        canvas: &mut Canvas<'_, '_>,
        x: Fx,
        baseline: Fx,
        text: &str,
        style: Style,
        paint: &Paint,
    ) -> Fx {
        let st = style.clamped();
        let run = shape(&self.font, text, st.size, st.features);
        let hint = st.hint && st.size <= MAX_HINT_SIZE;
        for g in &run.glyphs {
            let (gx, gy) = (x.saturating_add(g.x), baseline.saturating_add(g.y));
            let quarter = (gx.rem_euclid(ONE) + 32) >> 6;
            let ix = (gx >> 8) + (quarter >> 2);
            let iy = (gy.saturating_add(ONE / 2)) >> 8;
            let key = Key {
                gid: g.gid,
                size: st.size,
                sub: u8::try_from(quarter & 3).unwrap_or(0),
                hint,
            };
            let m = self.cache.get(&self.font, &self.zones, key);
            canvas.draw_mask(ix + m.left, iy + m.top, m, paint);
        }
        run.advance
    }

    /// Máscara de um glifo na caneta `x = 0` (para ferramentas e testes).
    pub fn glyph_mask(&mut self, gid: u16, style: Style) -> &Mask {
        let st = style.clamped();
        let key = Key {
            gid,
            size: st.size,
            sub: 0,
            hint: st.hint && st.size <= MAX_HINT_SIZE,
        };
        self.cache.get(&self.font, &self.zones, key)
    }

    /// Máscaras guardadas no cache.
    #[must_use]
    pub fn cached_glyphs(&self) -> usize {
        self.cache.len()
    }

    /// Bytes que o cache ocupa (pixels e custo fixo por entrada).
    #[must_use]
    pub fn cached_bytes(&self) -> usize {
        self.cache.bytes()
    }

    /// Acertos e erros do cache desde a criação.
    #[must_use]
    pub fn cache_stats(&self) -> (u64, u64) {
        self.cache.stats()
    }

    /// Esvazia o cache.
    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }
}
