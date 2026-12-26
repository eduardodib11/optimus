//! Ponto flutuante de referência. As somas são feitas em oito parcelas, uma
//! por posição, como nos registradores: assim o nível SSE2 dá este mesmo
//! resultado bit a bit, e só o FMA do AVX2 difere.

use crate::float::{Halves, Lanes};
use crate::quant::{Q8_0_BYTES, Q8_0_LEN, f16_to_f32, half_at};

/// Junta as oito somas parciais na ordem em que os blocos o fazem.
fn reduce(s: Lanes) -> f32 {
    let four = [s[0] + s[4], s[1] + s[5], s[2] + s[6], s[3] + s[7]];
    (four[0] + four[2]) + (four[1] + four[3])
}

fn f16s(x: &Halves) -> Lanes {
    core::array::from_fn(|i| f16_to_f32(u16::from_le_bytes([x[2 * i], x[2 * i + 1]])))
}

fn bf16s(x: &Halves) -> Lanes {
    core::array::from_fn(|i| f32::from_le_bytes([0, 0, x[2 * i], x[2 * i + 1]]))
}

/// Produto escalar.
pub fn dot_f32(a: &[Lanes], b: &[Lanes]) -> f32 {
    dot(a.iter().copied(), b)
}

/// Produto escalar com `a` em `F16`.
pub fn dot_f16(a: &[Halves], b: &[Lanes]) -> f32 {
    dot(a.iter().map(f16s), b)
}

/// Produto escalar com `a` em `BF16`.
pub fn dot_bf16(a: &[Halves], b: &[Lanes]) -> f32 {
    dot(a.iter().map(bf16s), b)
}

fn dot(a: impl Iterator<Item = Lanes>, b: &[Lanes]) -> f32 {
    let mut acc = [0.0; 8];
    for (a, b) in a.zip(b) {
        for (acc, (a, b)) in acc.iter_mut().zip(a.iter().zip(b)) {
            *acc += a * b;
        }
    }
    reduce(acc)
}

/// `y += a * x`.
pub fn axpy_f32(y: &mut [Lanes], a: f32, x: &[Lanes]) {
    each(y, x.iter().copied(), |y, x| y + a * x);
}

/// `y += a * x`, com `x` em `F16`.
pub fn axpy_f16(y: &mut [Lanes], a: f32, x: &[Halves]) {
    each(y, x.iter().map(f16s), |y, x| y + a * x);
}

/// `y += a * x`, com `x` em blocos `Q8_0`.
pub fn axpy_q80(y: &mut [[f32; Q8_0_LEN]], a: f32, x: &[[u8; Q8_0_BYTES]]) {
    for (y, x) in y.iter_mut().zip(x) {
        let scale = a * half_at(x, 0);
        for (y, q) in y.iter_mut().zip(&x[2..]) {
            *y += scale * f32::from(q.cast_signed());
        }
    }
}

/// `y *= x`; o segundo argumento não é usado.
pub fn mul(y: &mut [Lanes], _: f32, x: &[Lanes]) {
    each(y, x.iter().copied(), |y, x| y * x);
}

fn each(y: &mut [Lanes], x: impl Iterator<Item = Lanes>, f: impl Fn(f32, f32) -> f32) {
    for (y, x) in y.iter_mut().zip(x) {
        for (y, x) in y.iter_mut().zip(x) {
            *y = f(*y, x);
        }
    }
}

/// Gira os pares de `x` pelos cossenos e senos de `turn`; o segundo
/// argumento não é usado.
pub fn rotate(x: &mut [Lanes], _: f32, turn: &[Lanes]) {
    for (x, turn) in x.iter_mut().zip(turn) {
        for (x, turn) in x.chunks_exact_mut(2).zip(turn.chunks_exact(2)) {
            let (a, b, cos, sin) = (x[0], x[1], turn[0], turn[1]);
            x[0] = a * cos - b * sin;
            x[1] = b * cos + a * sin;
        }
    }
}

/// `x *= a`.
pub fn scale(x: &mut [Lanes], a: f32) {
    for x in x.as_flattened_mut() {
        *x *= a;
    }
}

/// `x / (1 + e^-x)`; o segundo argumento não é usado.
pub fn silu(x: &mut [Lanes], _: f32) {
    for x in x.as_flattened_mut() {
        *x /= 1.0 + exp_one(-*x);
    }
}

/// `x = e^(x - max)`; devolve a soma dos resultados.
pub fn exp(x: &mut [Lanes], max: f32) -> f32 {
    let mut acc = [0.0; 8];
    for x in x {
        for (acc, x) in acc.iter_mut().zip(x) {
            *x = exp_one(*x - max);
            *acc += *x;
        }
    }
    reduce(acc)
}

/// Constantes de `e^x`, na ordem em que os blocos `asm!` as leem. O método é
/// o da Cephes: `x = n * ln 2 + r`, com `ln 2` em duas partes para `r` sair
/// exato, um polinômio de grau 7 em `r` e a potência `2^n` montada nos bits.
pub mod exp_consts {
    /// Acima disto `2^n` passaria do maior expoente.
    pub const HIGH: f32 = 88.0;
    /// Abaixo disto o resultado é zero.
    pub const LOW: f32 = -87.3;
    /// `1 / ln 2`.
    pub const LOG2_E: f32 = core::f32::consts::LOG2_E;
    /// Parte alta de `ln 2`, com poucos bits.
    pub const LN2_HIGH: f32 = 0.693_359_4;
    /// O resto de `ln 2`.
    pub const LN2_LOW: f32 = -2.121_944_4e-4;
    /// Coeficientes, do maior grau ao menor.
    pub const POLY: [f32; 6] = [
        1.987_569_1e-4,
        1.398_2e-3,
        8.333_452e-3,
        4.166_579_6e-2,
        1.666_666_5e-1,
        0.5,
    ];
}

/// `e^x`, zero abaixo de [`exp_consts::LOW`].
#[allow(
    clippy::cast_precision_loss,
    reason = "o arredondamento é o do CVTDQ2PS dos blocos"
)]
fn exp_one(x: f32) -> f32 {
    use exp_consts::{HIGH, LN2_HIGH, LN2_LOW, LOG2_E, LOW, POLY};
    /// `1,5 * 2^23`: a soma arredonda ao inteiro mais próximo.
    const MAGIC: f32 = 12_582_912.0;
    if x < LOW {
        return 0.0;
    }
    let x = if x > HIGH { HIGH } else { x };
    let n = (((x * LOG2_E + MAGIC).to_bits() & 0x7f_ffff).cast_signed()) - 0x40_0000;
    let r = (x - n as f32 * LN2_HIGH) - n as f32 * LN2_LOW;
    let poly = POLY.into_iter().reduce(|p, c| p * r + c).unwrap_or(0.0);
    let exp_r = (poly * (r * r) + r) + 1.0;
    exp_r * f32::from_bits((n + 127).cast_unsigned() << 23)
}
