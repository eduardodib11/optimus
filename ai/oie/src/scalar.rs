//! Versão escalar de cada kernel, em Rust comum: a referência com que os
//! testes comparam os níveis SIMD. Na imagem o `f32` é por software.
//!
//! Os produtos quantizados somam inteiros sem perda e só arredondam nas
//! poucas contas de `f32` de cada bloco. Os níveis SIMD fazem essas contas na
//! mesma ordem, então o resultado deles é igual a este bit a bit.

pub mod float;

use crate::quant::{
    K_LEN, Q4_K_BYTES, Q5_K_BYTES, Q6_K_BYTES, Q8_0_BYTES, Q8_0_LEN, Q8K, Q80, half_at,
    unpack_scales,
};

/// Valores inteiros de um bloco `Q4_K` (0 a 15).
pub fn values_q4k(block: &[u8]) -> [u8; K_LEN] {
    let qs = &block[16..Q4_K_BYTES];
    core::array::from_fn(|i| nibble(qs, i))
}

/// Valores inteiros de um bloco `Q5_K` (0 a 31).
pub fn values_q5k(block: &[u8]) -> [u8; K_LEN] {
    let (qh, qs) = block[16..Q5_K_BYTES].split_at(32);
    core::array::from_fn(|i| nibble(qs, i) | (((qh[i % 32] >> (i / 32)) & 1) << 4))
}

/// Valores inteiros de um bloco `Q6_K` (-32 a 31). Cada metade do bloco tem
/// 128 valores: os quatro bits baixos vêm de 64 bytes, os 64 primeiros nas
/// metades baixas, e cada um de 32 bytes tem os dois bits altos de quatro
/// valores, de 32 em 32.
fn values_q6k(block: &[u8]) -> [i8; K_LEN] {
    let (ql, qh) = block[..192].split_at(128);
    core::array::from_fn(|i| {
        let (half, i) = (i / 128, i % 128);
        let byte = ql[half * 64 + i % 64];
        let low = if i < 64 { byte & 0xf } else { byte >> 4 };
        let high = (qh[half * 32 + i % 32] >> (i / 32 * 2)) & 3;
        (low | (high << 4)).cast_signed() - 32
    })
}

/// Os quatro bits do valor `i`: cada 32 bytes guardam 64 valores, os 32
/// primeiros nas metades baixas e os outros nas altas.
fn nibble(qs: &[u8], i: usize) -> u8 {
    let byte = qs[i / 64 * 32 + i % 32];
    if i % 64 < 32 { byte & 0xf } else { byte >> 4 }
}

/// Produto de uma linha `Q4_K` pela ativação.
pub fn dot_q4k(row: &[u8], x: &[Q8K]) -> f32 {
    dot_k(row.chunks_exact(Q4_K_BYTES), values_q4k, x)
}

/// Produto de uma linha `Q5_K` pela ativação.
pub fn dot_q5k(row: &[u8], x: &[Q8K]) -> f32 {
    dot_k(row.chunks_exact(Q5_K_BYTES), values_q5k, x)
}

#[allow(
    clippy::cast_precision_loss,
    reason = "o arredondamento é o do CVTDQ2PS dos níveis SIMD"
)]
fn dot_k<'a>(
    blocks: impl Iterator<Item = &'a [u8]>,
    values: impl Fn(&[u8]) -> [u8; K_LEN],
    x: &[Q8K],
) -> f32 {
    let mut acc = 0.0;
    for (block, x) in blocks.zip(x) {
        let (scales, mins) = unpack_scales(&block[4..16]);
        let q = values(block);
        let (mut dot, mut min) = (0i32, 0i32);
        for part in 0..8 {
            let at = part * 32..part * 32 + 32;
            let sum: i32 = q[at.clone()]
                .iter()
                .zip(&x.q[at])
                .map(|(&w, &x)| i32::from(w) * i32::from(x))
                .sum();
            dot += i32::from(scales[part]) * sum;
            min += i32::from(mins[part])
                * (i32::from(x.sums[2 * part]) + i32::from(x.sums[2 * part + 1]));
        }
        acc += (half_at(block, 0) * dot as f32 - half_at(block, 2) * min as f32) * x.d;
    }
    acc
}

/// Produto de uma linha `Q6_K` pela ativação.
#[allow(
    clippy::cast_precision_loss,
    reason = "o arredondamento é o do CVTDQ2PS dos níveis SIMD"
)]
pub fn dot_q6k(row: &[u8], x: &[Q8K]) -> f32 {
    let mut acc = 0.0;
    for (block, x) in row.chunks_exact(Q6_K_BYTES).zip(x) {
        let q = values_q6k(block);
        let mut dot = 0i32;
        for (part, scale) in block[192..208].iter().enumerate() {
            let at = part * 16..part * 16 + 16;
            let sum: i32 = q[at.clone()]
                .iter()
                .zip(&x.q[at])
                .map(|(&w, &x)| i32::from(w) * i32::from(x))
                .sum();
            dot += i32::from(scale.cast_signed()) * sum;
        }
        acc += half_at(block, 208) * dot as f32 * x.d;
    }
    acc
}

/// Produto de uma linha `Q8_0` pela ativação.
#[allow(
    clippy::cast_precision_loss,
    reason = "a soma de 32 produtos de 8 bits cabe na mantissa"
)]
pub fn dot_q80(row: &[u8], x: &[Q80]) -> f32 {
    let mut acc = 0.0;
    for (block, x) in row.chunks_exact(Q8_0_BYTES).zip(x) {
        let sum: i32 = block[2..]
            .iter()
            .zip(&x.q)
            .map(|(&w, &x)| i32::from(w.cast_signed()) * i32::from(x))
            .sum();
        acc += half_at(block, 0) * sum as f32 * x.d;
    }
    acc
}

/// `q[i] = x[i] * scale`, arredondado ao inteiro mais próximo (metade ao
/// par) e limitado a -127 e 127. Quem chama garante `|x[i] * scale|` perto
/// de no máximo 127.
#[allow(
    clippy::cast_possible_truncation,
    reason = "o valor já está entre -127 e 127"
)]
pub fn quantize(x: &[f32], scale: f32, q: &mut [i8]) {
    /// `1,5 * 2^23`: somado a um valor pequeno, deixa o inteiro
    /// arredondado nos bits baixos da mantissa.
    const MAGIC: f32 = 12_582_912.0;
    for (x, q) in x.iter().zip(q) {
        let bits = (x * scale + MAGIC).to_bits();
        let v = (bits & 0x7f_ffff).cast_signed() - 0x40_0000;
        *q = v.clamp(-127, 127) as i8;
    }
}

/// Valores de uma linha `Q6_K` em `f32`.
pub fn dequantize_q6k(row: &[u8], out: &mut [f32]) {
    for (block, out) in row
        .chunks_exact(Q6_K_BYTES)
        .zip(out.chunks_exact_mut(K_LEN))
    {
        let d = half_at(block, 208);
        let q = values_q6k(block);
        for (i, (o, &q)) in out.iter_mut().zip(&q).enumerate() {
            *o = d * f32::from(block[192 + i / 16].cast_signed()) * f32::from(q);
        }
    }
}

/// Valores de uma linha `Q8_0` em `f32`.
pub fn dequantize_q80(row: &[u8], out: &mut [f32]) {
    for (block, out) in row
        .chunks_exact(Q8_0_BYTES)
        .zip(out.chunks_exact_mut(Q8_0_LEN))
    {
        let d = half_at(block, 0);
        for (o, w) in out.iter_mut().zip(&block[2..]) {
            *o = d * f32::from(w.cast_signed());
        }
    }
}

/// Valores em `f32` de blocos `K`, com `values` dando os inteiros de cada um.
pub fn dequantize_k(
    row: &[u8],
    bytes: usize,
    values: impl Fn(&[u8]) -> [u8; K_LEN],
    out: &mut [f32],
) {
    for (block, out) in row.chunks_exact(bytes).zip(out.chunks_exact_mut(K_LEN)) {
        let (d, dmin) = (half_at(block, 0), half_at(block, 2));
        let (scales, mins) = unpack_scales(&block[4..16]);
        let q = values(block);
        for (part, out) in out.chunks_exact_mut(32).enumerate() {
            let (scale, min) = (d * f32::from(scales[part]), dmin * f32::from(mins[part]));
            for (o, &q) in out.iter_mut().zip(&q[part * 32..]) {
                *o = scale * f32::from(q) - min;
            }
        }
    }
}
