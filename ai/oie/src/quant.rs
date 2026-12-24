//! Formatos de blocos quantizados do GGUF e os da ativação que os multiplica.
//!
//! Os pesos chegam como bytes do arquivo mapeado, sem alinhamento. Cada
//! linha de uma matriz é uma sequência de blocos:
//!
//! | Formato | Valores | Bytes | Conteúdo |
//! |---|---|---|---|
//! | `Q4_K` | 256 | 144 | `d`, `dmin` (`F16`), 12 bytes de escalas e mínimos de 6 bits, 128 de quatro bits |
//! | `Q5_K` | 256 | 176 | `d`, `dmin`, 12 de escalas, 32 com o quinto bit, 128 de quatro bits |
//! | `Q8_0` | 32 | 34 | `d` (`F16`), 32 inteiros com sinal |
//!
//! Nos `K`, o bloco tem oito partes de 32 valores, e o valor `i` da parte
//! `s` é `d * escala[s] * q[i] - dmin * minimo[s]`.

use crate::{ShapeError, scalar};

/// Valores num bloco `Q4_K` ou `Q5_K`.
pub const K_LEN: usize = 256;
/// Bytes de um bloco `Q4_K`.
pub const Q4_K_BYTES: usize = 144;
/// Bytes de um bloco `Q5_K`.
pub const Q5_K_BYTES: usize = 176;
/// Valores num bloco `Q8_0`.
pub const Q8_0_LEN: usize = 32;
/// Bytes de um bloco `Q8_0`.
pub const Q8_0_BYTES: usize = 34;

/// Bloco de 256 valores da ativação em 8 bits, para `Q4_K` e `Q5_K`.
///
/// Os campos são privados porque os kernels contam com `q` entre -127 e
/// 127; só a quantização os grava.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Q8K {
    /// Escala: o valor `i` é `d * q[i]`.
    pub(crate) d: f32,
    pub(crate) q: [i8; K_LEN],
    /// Soma de cada 16 valores de `q`, que os mínimos dos pesos multiplicam.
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
