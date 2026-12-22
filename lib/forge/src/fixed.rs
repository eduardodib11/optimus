//! Ponto fixo 24.8 e raiz quadrada inteira.

/// Coordenada em ponto fixo 24.8 (1 pixel = 256 unidades).
pub type Fx = i32;

/// Um pixel em [`Fx`].
pub const ONE: Fx = 256;

/// Converte pixels inteiros em [`Fx`].
#[must_use]
pub const fn from_px(n: i32) -> Fx {
    n << 8
}

/// Raiz quadrada inteira (piso).
#[must_use]
pub fn isqrt(n: u64) -> u64 {
    if n < 2 {
        return n;
    }
    let mut x = n;
    let mut y = x.div_ceil(2);
    while y < x {
        x = y;
        y = u64::midpoint(x, n / x);
    }
    x
}

/// Divisão com piso (arredonda para menos infinito).
pub(crate) fn div_floor(a: i64, b: i64) -> i64 {
    a.div_euclid(b) - i64::from(b < 0 && a.rem_euclid(b) != 0)
}
