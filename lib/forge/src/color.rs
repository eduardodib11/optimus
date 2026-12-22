//! Cores e mistura sobre alfa pré-multiplicado.

/// Cor sRGB com alfa "reto" (não pré-multiplicado), 8 bits por canal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    /// Vermelho.
    pub r: u8,
    /// Verde.
    pub g: u8,
    /// Azul.
    pub b: u8,
    /// Alfa (255 = opaco).
    pub a: u8,
}

/// Produto de dois valores de 0 a 255, arredondado: `a * b / 255`.
pub(crate) fn mul255(a: u32, b: u32) -> u32 {
    let t = a * b + 128;
    (t + (t >> 8)) >> 8
}

impl Color {
    /// Cor opaca.
    #[must_use]
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Cor com alfa.
    #[must_use]
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Pixel `ARGB8888` pré-multiplicado (`0xAARRGGBB`).
    #[must_use]
    pub fn premul(self) -> u32 {
        let a = u32::from(self.a);
        (a << 24)
            | (mul255(u32::from(self.r), a) << 16)
            | (mul255(u32::from(self.g), a) << 8)
            | mul255(u32::from(self.b), a)
    }
}

/// Mistura `src` (pré-multiplicado) já escalado pela cobertura `cov` (0..=255)
/// sobre `dst` (pré-multiplicado): `src + dst * (1 - alfa(src))`.
pub(crate) fn over(dst: u32, src: u32, cov: u32) -> u32 {
    let sc = |s: u32| mul255((src >> s) & 255, cov);
    let (sa, sr, sg, sb) = (sc(24), sc(16), sc(8), sc(0));
    let inv = 255 - sa;
    let dc = |s: u32, v: u32| (v + mul255((dst >> s) & 255, inv)).min(255);
    (dc(24, sa) << 24) | (dc(16, sr) << 16) | (dc(8, sg) << 8) | dc(0, sb)
}
