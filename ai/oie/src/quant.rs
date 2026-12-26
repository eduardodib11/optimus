//! Formatos de blocos quantizados do GGUF e os da ativação que os multiplica.
//!
//! Os pesos chegam como bytes do arquivo mapeado, sem alinhamento. Cada
//! linha de uma matriz é uma sequência de blocos:
//!
//! | Formato | Valores | Bytes | Conteúdo |
//! |---|---|---|---|
//! | `Q4_K` | 256 | 144 | `d`, `dmin` (`F16`), 12 bytes de escalas e mínimos de 6 bits, 128 de quatro bits |
//! | `Q5_K` | 256 | 176 | `d`, `dmin`, 12 de escalas, 32 com o quinto bit, 128 de quatro bits |
//! | `Q6_K` | 256 | 210 | 128 de quatro bits, 64 com os dois bits altos, 16 escalas com sinal, `d` (`F16`) |
//! | `Q8_0` | 32 | 34 | `d` (`F16`), 32 inteiros com sinal |
//!
//! No `Q4_K` e no `Q5_K`, o bloco tem oito partes de 32 valores, e o valor
//! `i` da parte `s` é `d * escala[s] * q[i] - dmin * minimo[s]`. No `Q6_K` são
//! 16 partes de 16 valores, e o valor é `d * escala[s] * (q[i] - 32)`.

use crate::{ShapeError, scalar};

/// Valores num bloco `Q4_K`, `Q5_K` ou `Q6_K`.
pub const K_LEN: usize = 256;
/// Bytes de um bloco `Q4_K`.
pub const Q4_K_BYTES: usize = 144;
/// Bytes de um bloco `Q5_K`.
pub const Q5_K_BYTES: usize = 176;
/// Bytes de um bloco `Q6_K`.
pub const Q6_K_BYTES: usize = 210;
/// Valores num bloco `Q8_0`.
pub const Q8_0_LEN: usize = 32;
/// Bytes de um bloco `Q8_0`.
pub const Q8_0_BYTES: usize = 34;

/// Bloco de 256 valores da ativação em 8 bits, para `Q4_K`, `Q5_K` e
/// `Q6_K`.
///
/// Os campos são privados porque os kernels contam com `q` entre -127 e
/// 127; só a quantização os grava.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Q8K {
    /// Escala: o valor `i` é `d * q[i]`.
    pub(crate) d: f32,
    pub(crate) q: [i8; K_LEN],
    /// Soma de cada 16 valores de `q`, que os mínimos dos pesos (e o 32 que
    /// se tira dos de `Q6_K`) multiplicam.
    pub(crate) sums: [i16; K_LEN / 16],
}

impl Q8K {
    /// Bloco de zeros.
    pub const ZERO: Self = Self {
        d: 0.0,
        q: [0; K_LEN],
        sums: [0; K_LEN / 16],
    };
}

/// Bloco de 32 valores da ativação em 8 bits, para `Q8_0`. Vale o mesmo que
/// em [`Q8K`] sobre os campos.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Q80 {
    /// Escala: o valor `i` é `d * q[i]`.
    pub(crate) d: f32,
    pub(crate) q: [i8; Q8_0_LEN],
}

impl Q80 {
    /// Bloco de zeros.
    pub const ZERO: Self = Self {
        d: 0.0,
        q: [0; Q8_0_LEN],
    };
}

/// Grava blocos da ativação como os blocos `Q8_0` do GGUF, que o
/// [`crate::Kernels::mul_q80`] lê: a escala em `F16` e os 32 inteiros.
pub(crate) fn store_q80(x: &[Q80], out: &mut [u8]) -> Result<(), ShapeError> {
    if x.len().checked_mul(Q8_0_BYTES) != Some(out.len()) {
        return Err(ShapeError);
    }
    for (x, out) in x.iter().zip(out.as_chunks_mut::<Q8_0_BYTES>().0) {
        let [low, high] = f32_to_f16(x.d).to_le_bytes();
        out[0] = low;
        out[1] = high;
        for (out, q) in out[2..].iter_mut().zip(x.q) {
            *out = q.to_le_bytes()[0];
        }
    }
    Ok(())
}

/// `F16` para `f32`, exato, só com inteiros.
#[must_use]
pub fn f16_to_f32(h: u16) -> f32 {
    let sign = u32::from(h & 0x8000) << 16;
    let exp = u32::from(h >> 10) & 0x1f;
    let man = u32::from(h) & 0x3ff;
    let magnitude = match (exp, man) {
        (0, 0) => 0,
        // Subnormal: `man * 2^-24`, normal em `f32`.
        (0, _) => {
            let top = man.ilog2();
            ((top + 127 - 24) << 23) | ((man << (23 - top)) & 0x7f_ffff)
        }
        (31, _) => 0x7f80_0000 | (man << 13),
        _ => ((exp + 127 - 15) << 23) | (man << 13),
    };
    f32::from_bits(sign | magnitude)
}

/// `f32` para `F16`, arredondando ao mais próximo (metade ao par), só com
/// inteiros. O que passa do maior `F16` vira infinito.
#[must_use]
pub fn f32_to_f16(x: f32) -> u16 {
    let sign = if x.is_sign_negative() { 0x8000 } else { 0 };
    let bits = x.to_bits() & 0x7fff_ffff;
    let exp = bits >> 23;
    // `man * 2^-drop` é a mantissa do `F16`, com o expoente somado por cima.
    let (base, man, drop) = match exp {
        // Menos da metade do menor subnormal.
        0..102 => return sign,
        // Subnormal: o bit implícito aparece e a escala é fixa, `2^-24`.
        102..113 => (0, (bits & 0x7f_ffff) | 0x80_0000, 126 - exp),
        113..143 => ((exp - 112) << 10, bits & 0x7f_ffff, 13),
        255 if bits > 0x7f80_0000 => return sign | 0x7e00,
        _ => return sign | 0x7c00,
    };
    // Soma metade menos um, e o bit que fica se for ímpar: metade vai ao
    // par. O vai-um passa ao expoente, até o infinito.
    let odd = (man >> drop) & 1;
    let rounded = (man + (1 << (drop - 1)) - 1 + odd) >> drop;
    #[allow(clippy::cast_possible_truncation, reason = "no máximo 0x7c00")]
    let magnitude = (base + rounded) as u16;
    sign | magnitude
}

/// Raiz quadrada de um `f32` positivo, arredondada ao mais próximo.
pub(crate) fn sqrt(x: f32) -> f32 {
    let bits = x.to_bits();
    if x.is_nan() || bits == 0 || bits == 0x7f80_0000 {
        return x;
    }
    if x.is_sign_negative() {
        return f32::NAN;
    }
    // x = man * 2^exp, com `man` de 24 bits e `exp` par depois do ajuste.
    let shift = (bits & 0x7fff_ffff).leading_zeros().max(8) - 8;
    let (mut man, mut exp) = if bits >> 23 == 0 {
        (u64::from(bits) << shift, -149 - shift.cast_signed())
    } else {
        let man = u64::from(bits & 0x7f_ffff | 0x80_0000);
        (man, (bits >> 23).cast_signed() - 150)
    };
    if exp % 2 != 0 {
        man *= 2;
        exp -= 1;
    }
    // Com 26 bits a mais, a raiz tem 25 ou 26: arredonda para 24. O resto
    // da raiz inteira só desempata, e um empate exato não existe.
    let root = (man << 26).isqrt();
    let exp = exp / 2 - 13;
    let drop = root.ilog2() - 23;
    let top = (root + (1 << (drop - 1))) >> drop;
    // `top` vai de 2^23 a 2^24: a soma ao expoente leva o vai-um.
    let exp = exp + drop.cast_signed() + 150;
    #[allow(clippy::cast_possible_truncation, reason = "`top` tem até 25 bits")]
    let man = top as u32 - 0x80_0000;
    f32::from_bits((exp.cast_unsigned() << 23) + man)
}

/// Os dois `F16` do começo de um bloco.
pub(crate) fn half_at(bytes: &[u8], at: usize) -> f32 {
    f16_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

/// Escalas e mínimos de 6 bits das oito partes de um bloco `K`, tirados dos
/// 12 bytes em que o GGUF os empacota: os quatro primeiros de cada lista
/// ficam nos 6 bits baixos dos bytes 0 a 3 e 4 a 7; os quatro últimos, com
/// os 4 bits baixos nos bytes 8 a 11 (escalas na metade baixa, mínimos na
/// alta) e os 2 altos no topo dos bytes 0 a 3 e 4 a 7.
pub(crate) fn unpack_scales(s: &[u8]) -> ([u8; 8], [u8; 8]) {
    let (mut scales, mut mins) = ([0; 8], [0; 8]);
    for i in 0..4 {
        scales[i] = s[i] & 0x3f;
        mins[i] = s[4 + i] & 0x3f;
        scales[4 + i] = (s[8 + i] & 0x0f) | ((s[i] >> 6) << 4);
        mins[4 + i] = (s[8 + i] >> 4) | ((s[4 + i] >> 6) << 4);
    }
    (scales, mins)
}

/// Valores de linhas `Q4_K` em `f32`, por software: para a tabela de
/// embeddings, que lê uma linha por token.
///
/// # Errors
///
/// [`ShapeError`] se `row` não são os blocos inteiros de `out`.
pub fn dequantize_q4k(row: &[u8], out: &mut [f32]) -> Result<(), ShapeError> {
    check(row, Q4_K_BYTES, out, K_LEN)?;
    scalar::dequantize_k(row, Q4_K_BYTES, scalar::values_q4k, out);
    Ok(())
}

/// Como [`dequantize_q4k`], para `Q5_K`.
///
/// # Errors
///
/// [`ShapeError`] se `row` não são os blocos inteiros de `out`.
pub fn dequantize_q5k(row: &[u8], out: &mut [f32]) -> Result<(), ShapeError> {
    check(row, Q5_K_BYTES, out, K_LEN)?;
    scalar::dequantize_k(row, Q5_K_BYTES, scalar::values_q5k, out);
    Ok(())
}

/// Como [`dequantize_q4k`], para `Q6_K`.
///
/// # Errors
///
/// [`ShapeError`] se `row` não são os blocos inteiros de `out`.
pub fn dequantize_q6k(row: &[u8], out: &mut [f32]) -> Result<(), ShapeError> {
    check(row, Q6_K_BYTES, out, K_LEN)?;
    scalar::dequantize_q6k(row, out);
    Ok(())
}

/// Como [`dequantize_q4k`], para `Q8_0`.
///
/// # Errors
///
/// [`ShapeError`] se `row` não são os blocos inteiros de `out`.
pub fn dequantize_q80(row: &[u8], out: &mut [f32]) -> Result<(), ShapeError> {
    check(row, Q8_0_BYTES, out, Q8_0_LEN)?;
    scalar::dequantize_q80(row, out);
    Ok(())
}

fn check(row: &[u8], bytes: usize, out: &[f32], len: usize) -> Result<(), ShapeError> {
    let blocks = row.len() / bytes;
    if row.len().is_multiple_of(bytes) && blocks.checked_mul(len) == Some(out.len()) {
        Ok(())
    } else {
        Err(ShapeError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f16_confere_com_a_definicao_em_todos_os_valores() {
        for h in 0..=u16::MAX {
            let got = f16_to_f32(h);
            let (exp, man) = (i32::from(h >> 10) & 0x1f, f64::from(h & 0x3ff));
            let sign = if h >> 15 == 1 { -1.0 } else { 1.0 };
            if exp == 31 && man > 0.0 {
                assert!(got.is_nan(), "{h:#x}");
                continue;
            }
            let want = match exp {
                0 => man * 2f64.powi(-24),
                31 => f64::INFINITY,
                _ => (1024.0 + man) * 2f64.powi(exp - 25),
            };
            // Pelos bits, para o sinal do zero contar.
            assert_eq!(f64::from(got).to_bits(), (sign * want).to_bits(), "{h:#x}");
        }
    }

    #[test]
    fn f32_para_f16_arredonda_ao_par() {
        for h in 0..=u16::MAX {
            let x = f16_to_f32(h);
            if x.is_nan() {
                assert!(f16_to_f32(f32_to_f16(x)).is_nan(), "{h:#x}");
                continue;
            }
            assert_eq!(f32_to_f16(x), h);
            // O meio do caminho até o seguinte vai para o par; um passo de
            // `f32` a mais ou a menos decide para um lado.
            if h & 0x7fff < 0x7bff {
                let next = f16_to_f32(h + 1);
                let mid = f32::midpoint(x, next);
                assert_eq!(f32_to_f16(mid), h + (h & 1), "{h:#x}");
                let bits = mid.to_bits();
                assert_eq!(f32_to_f16(f32::from_bits(bits - 1)), h);
                assert_eq!(f32_to_f16(f32::from_bits(bits + 1)), h + 1);
            }
        }
        assert_eq!(f32_to_f16(65_519.0), 0x7bff);
        assert_eq!(f32_to_f16(65_520.0), 0x7c00);
        assert_eq!(f32_to_f16(f32::MIN), 0xfc00);
        assert_eq!(f32_to_f16(1.0e-30), 0);
        assert_eq!(f32_to_f16(f32::from_bits(1)), 0);
    }

    #[test]
    fn raiz_igual_a_da_cpu() {
        let mut bits = 1u32;
        while bits < 0x7f80_0000 {
            let x = f32::from_bits(bits);
            assert_eq!(sqrt(x).to_bits(), x.sqrt().to_bits(), "{x:e}");
            bits += 9_973;
        }
        assert_eq!(sqrt(0.0).to_bits(), 0);
        assert!(sqrt(f32::INFINITY).is_infinite());
        assert!(sqrt(f32::NAN).is_nan() && sqrt(-1.0).is_nan());
    }

    #[test]
    fn escalas_de_6_bits_na_ordem_do_gguf() {
        // Escala i = i + 40 e mínimo i = 60 - i, empacotados à mão.
        let scales: [u8; 8] = core::array::from_fn(|i| 40 + u8::try_from(i).unwrap());
        let mins: [u8; 8] = core::array::from_fn(|i| 60 - u8::try_from(i).unwrap());
        let mut packed = [0u8; 12];
        for i in 0..4 {
            packed[i] = scales[i] | ((scales[4 + i] >> 4) << 6);
            packed[4 + i] = mins[i] | ((mins[4 + i] >> 4) << 6);
            packed[8 + i] = (scales[4 + i] & 0xf) | ((mins[4 + i] & 0xf) << 4);
        }
        assert_eq!(unpack_scales(&packed), (scales, mins));
    }
}
