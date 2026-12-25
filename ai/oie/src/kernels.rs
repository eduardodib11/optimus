//! A porta de entrada dos kernels: escolhe o nível pela CPU, confere os
//! tamanhos e chama o nível.

use core::fmt;

use crate::quant::{K_LEN, Q4_K_BYTES, Q5_K_BYTES, Q6_K_BYTES, Q8_0_BYTES, Q8_0_LEN, Q8K, Q80};
use crate::{arch, scalar};

/// Nível dos kernels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Rust comum, a referência dos testes. Na imagem o `f32` é por
    /// software: centenas de vezes mais lento.
    Scalar,
    /// SSE2, que toda CPU x86-64 tem.
    Sse2,
    /// AVX2 com FMA e F16C.
    Avx2,
}

impl Level {
    /// Todos, do mais simples ao mais rápido.
    pub const ALL: [Self; 3] = [Self::Scalar, Self::Sse2, Self::Avx2];
}

/// Nível escolhido com a prova de que a CPU o tem.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Chosen {
    Scalar,
    Sse2,
    Avx2(arch::Avx2),
}

/// Os tamanhos dos vetores passados a um kernel não combinam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShapeError;

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("os tamanhos dos vetores não combinam")
    }
}

impl core::error::Error for ShapeError {}

/// Os kernels de um nível. Copiável: cada thread leva a sua cópia.
///
/// Os kernels deixam valores nos registradores SIMD. Quem os chama devolve o
/// estado inicial ao fim de cada token, com `ostd::arch::simd_reset`
/// (ADR 0084, item 3).
#[derive(Clone, Copy, Debug)]
pub struct Kernels(pub(crate) Chosen);

impl Kernels {
    /// O melhor nível que esta CPU tem.
    #[must_use]
    pub fn detect() -> Self {
        Self(arch::Avx2::detect().map_or(Chosen::Sse2, Chosen::Avx2))
    }

    /// Um nível dado; `None` se a CPU não o tem.
    #[must_use]
    pub fn with(level: Level) -> Option<Self> {
        match level {
            Level::Scalar => Some(Self(Chosen::Scalar)),
            Level::Sse2 => Some(Self(Chosen::Sse2)),
            Level::Avx2 => arch::Avx2::detect().map(|a| Self(Chosen::Avx2(a))),
        }
    }

    /// O nível em uso.
    #[must_use]
    pub fn level(self) -> Level {
        match self.0 {
            Chosen::Scalar => Level::Scalar,
            Chosen::Sse2 => Level::Sse2,
            Chosen::Avx2(_) => Level::Avx2,
        }
    }

    /// `out[i] = linha i · x`, com as linhas em `Q4_K`, uma depois da outra
    /// em `rows`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `rows` não tem `out.len()` linhas de `x.len()`
    /// blocos.
    pub fn mul_q4k(self, rows: &[u8], x: &[Q8K], out: &mut [f32]) -> Result<(), ShapeError> {
        mul(rows, x.len(), Q4_K_BYTES, out, |row| match self.0 {
            Chosen::Scalar => scalar::dot_q4k(row, x),
            Chosen::Sse2 => arch::sse2::dot_q4k(row, x),
            Chosen::Avx2(a) => arch::avx2::dot_q4k(a, row, x),
        })
    }

    /// Como [`Self::mul_q4k`], com as linhas em `Q5_K`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `rows` não tem `out.len()` linhas de `x.len()`
    /// blocos.
    pub fn mul_q5k(self, rows: &[u8], x: &[Q8K], out: &mut [f32]) -> Result<(), ShapeError> {
        mul(rows, x.len(), Q5_K_BYTES, out, |row| match self.0 {
            Chosen::Scalar => scalar::dot_q5k(row, x),
            Chosen::Sse2 => arch::sse2::dot_q5k(row, x),
            Chosen::Avx2(a) => arch::avx2::dot_q5k(a, row, x),
        })
    }

    /// Como [`Self::mul_q4k`], com as linhas em `Q6_K` (ADR 0092).
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `rows` não tem `out.len()` linhas de `x.len()`
    /// blocos.
    pub fn mul_q6k(self, rows: &[u8], x: &[Q8K], out: &mut [f32]) -> Result<(), ShapeError> {
        mul(rows, x.len(), Q6_K_BYTES, out, |row| match self.0 {
            Chosen::Scalar => scalar::dot_q6k(row, x),
            Chosen::Sse2 => arch::sse2::dot_q6k(row, x),
            Chosen::Avx2(a) => arch::avx2::dot_q6k(a, row, x),
        })
    }

    /// Como [`Self::mul_q4k`], com as linhas em `Q8_0`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `rows` não tem `out.len()` linhas de `x.len()`
    /// blocos.
    pub fn mul_q80(self, rows: &[u8], x: &[Q80], out: &mut [f32]) -> Result<(), ShapeError> {
        mul(rows, x.len(), Q8_0_BYTES, out, |row| match self.0 {
            Chosen::Scalar => scalar::dot_q80(row, x),
            Chosen::Sse2 => arch::sse2::dot_q80(row, x),
            Chosen::Avx2(a) => arch::avx2::dot_q80(a, row, x),
        })
    }

    /// Quantiza uma ativação para multiplicar linhas `Q4_K`, `Q5_K` ou
    /// `Q6_K`.
    ///
    /// Um bloco com infinito ou NaN fica com a escala NaN, para o defeito
    /// aparecer no resultado; um com todo valor abaixo de `2^-100` vira zero.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `x` não tem 256 valores por bloco de `out`.
    pub fn quantize_k(self, x: &[f32], out: &mut [Q8K]) -> Result<(), ShapeError> {
        if out.len().checked_mul(K_LEN) != Some(x.len()) {
            return Err(ShapeError);
        }
        for (x, out) in x.chunks_exact(K_LEN).zip(out) {
            out.d = self.quantize(x, &mut out.q);
            for (sum, q) in out.sums.iter_mut().zip(out.q.chunks_exact(16)) {
                *sum = q.iter().map(|&q| i16::from(q)).sum();
            }
        }
        Ok(())
    }

    /// Quantiza uma ativação para multiplicar linhas `Q8_0`; vale o mesmo
    /// que em [`Self::quantize_k`].
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `x` não tem 32 valores por bloco de `out`.
    pub fn quantize_80(self, x: &[f32], out: &mut [Q80]) -> Result<(), ShapeError> {
        if out.len().checked_mul(Q8_0_LEN) != Some(x.len()) {
            return Err(ShapeError);
        }
        for (x, out) in x.chunks_exact(Q8_0_LEN).zip(out) {
            out.d = self.quantize(x, &mut out.q);
        }
        Ok(())
    }

    /// Quantiza um bloco em `q` e devolve a escala.
    fn quantize(self, x: &[f32], q: &mut [i8]) -> f32 {
        const INFINITY: u32 = 0x7f80_0000;
        /// `2^-100`: abaixo disto `127 / max` poderia passar do maior `f32`.
        const TINY: u32 = (127 - 100) << 23;
        // Sem o sinal, a ordem dos bits é a dos valores.
        let max = x.iter().map(|x| x.to_bits() & 0x7fff_ffff).max();
        match max.unwrap_or(0) {
            INFINITY.. => {
                q.fill(0);
                f32::NAN
            }
            ..TINY => {
                q.fill(0);
                0.0
            }
            max => {
                let scale = 127.0 / f32::from_bits(max);
                match self.0 {
                    Chosen::Scalar => scalar::quantize(x, scale, q),
                    Chosen::Sse2 => arch::sse2::quantize(x, scale, q),
                    Chosen::Avx2(a) => arch::avx2::quantize(a, x, scale, q),
                }
                1.0 / scale
            }
        }
    }
}

/// Chama `dot` para cada linha de `blocks` blocos de `bytes` bytes.
fn mul(
    rows: &[u8],
    blocks: usize,
    bytes: usize,
    out: &mut [f32],
    dot: impl Fn(&[u8]) -> f32,
) -> Result<(), ShapeError> {
    let row = blocks.checked_mul(bytes).ok_or(ShapeError)?;
    if row == 0 || row.checked_mul(out.len()) != Some(rows.len()) {
        return Err(ShapeError);
    }
    for (row, out) in rows.chunks_exact(row).zip(out) {
        *out = dot(row);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
