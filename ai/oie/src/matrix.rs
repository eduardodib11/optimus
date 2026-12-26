//! Matriz de pesos no arquivo mapeado e o produto dela por um vetor.

use alloc::vec;
use alloc::vec::Vec;

use ogguf::{Tensor, TensorType};

use crate::quant::{
    K_LEN, Q8_0_LEN, Q8K, Q80, dequantize_q4k, dequantize_q5k, dequantize_q6k, dequantize_q80,
    f16_to_f32,
};
use crate::workers::{share, spread};
use crate::{Kernels, ShapeError, Workers};

/// Pesos de `rows` linhas de `cols` valores, lidos direto do arquivo.
#[derive(Clone, Copy, Debug)]
pub struct Matrix<'a> {
    kind: TensorType,
    data: &'a [u8],
    cols: usize,
    rows: usize,
}

/// Lugar para o vetor em 8 bits que os formatos quantizados pedem.
#[derive(Clone, Debug)]
pub struct Quantized {
    k: Vec<Q8K>,
    q80: Vec<Q80>,
}

impl Quantized {
    /// Para vetores de até `len` valores.
    pub fn new(len: usize) -> Self {
        Self {
            k: vec![Q8K::ZERO; len / K_LEN],
            q80: vec![Q80::ZERO; len / Q8_0_LEN],
        }
    }
}

impl<'a> Matrix<'a> {
    /// O tensor, se é uma matriz desta forma. O leitor já recusa `F32` em
    /// duas dimensões, então todo tipo que chega aqui [`Self::mul`] aceita.
    pub fn new(tensor: &Tensor<'a>, cols: usize, rows: usize) -> Option<Self> {
        (*tensor.dims() == [cols, rows]).then(|| Self::shaped(tensor, cols, rows))
    }

    /// O tensor, se é um vetor de `len` valores: uma matriz de uma linha,
    /// para [`Self::row`].
    pub fn vector(tensor: &Tensor<'a>, len: usize) -> Option<Self> {
        (*tensor.dims() == [len]).then(|| Self::shaped(tensor, len, 1))
    }

    fn shaped(tensor: &Tensor<'a>, cols: usize, rows: usize) -> Self {
        Self {
            kind: tensor.kind(),
            data: tensor.data(),
            cols,
            rows,
        }
    }

    /// As `n` linhas a partir de `from`.
    pub(crate) fn rows(&self, from: usize, n: usize) -> Option<Self> {
        let end = from.checked_add(n).filter(|&end| end <= self.rows)?;
        let data = self.data.get(from * self.stride()..end * self.stride())?;
        Some(Self {
            data,
            rows: n,
            ..*self
        })
    }

    /// Bytes de uma linha.
    fn stride(&self) -> usize {
        self.cols / self.kind.block_len() * self.kind.block_bytes()
    }

    /// A linha `at` em `f32`, por software.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se a linha não existe ou `out` não tem o tamanho dela.
    pub fn row(&self, at: usize, out: &mut [f32]) -> Result<(), ShapeError> {
        if at >= self.rows || out.len() != self.cols {
            return Err(ShapeError);
        }
        let row = self.data.chunks_exact(self.stride()).nth(at);
        let row = row.ok_or(ShapeError)?;
        match self.kind {
            TensorType::F32 => each(row, out, f32::from_le_bytes),
            TensorType::F16 => each(row, out, |b| f16_to_f32(u16::from_le_bytes(b))),
            TensorType::Bf16 => each(row, out, |[a, b]| f32::from_le_bytes([0, 0, a, b])),
            TensorType::Q8_0 => dequantize_q80(row, out)?,
            TensorType::Q4K => dequantize_q4k(row, out)?,
            TensorType::Q5K => dequantize_q5k(row, out)?,
            TensorType::Q6K => dequantize_q6k(row, out)?,
        }
        Ok(())
    }

    /// `out[i] = linha i · x`, com as linhas divididas entre as threads.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `x` não tem um valor por coluna, `out` um por linha
    /// ou `quantized` lugar para `x`; ou se os pesos estão em `F32`, que só
    /// vale em vetores (ADR 0092).
    pub fn mul(
        &self,
        kernels: Kernels,
        workers: &impl Workers,
        x: &[f32],
        quantized: &mut Quantized,
        out: &mut [f32],
    ) -> Result<(), ShapeError> {
        if x.len() != self.cols || out.len() != self.rows {
            return Err(ShapeError);
        }
        let Quantized { k, q80 } = quantized;
        match self.kind {
            TensorType::Q4K | TensorType::Q5K | TensorType::Q6K => {
                let k = k.get_mut(..self.cols / K_LEN).ok_or(ShapeError)?;
                kernels.quantize_k(x, k)?;
            }
            TensorType::Q8_0 => {
                let q80 = q80.get_mut(..self.cols / Q8_0_LEN).ok_or(ShapeError)?;
                kernels.quantize_80(x, q80)?;
            }
            TensorType::F32 | TensorType::F16 | TensorType::Bf16 => {}
        }
        let k = k.get(..self.cols / K_LEN).unwrap_or_default();
        let q80 = q80.get(..self.cols / Q8_0_LEN).unwrap_or_default();
        let rows = share(workers, self.rows);
        let jobs = self.data.chunks(rows * self.stride());
        spread(
            workers,
            jobs.zip(out.chunks_mut(rows)),
            |(rows, out)| match self.kind {
                TensorType::F32 => Err(ShapeError),
                TensorType::F16 => kernels.mul_f16(rows, x, out),
                TensorType::Bf16 => kernels.mul_bf16(rows, x, out),
                TensorType::Q8_0 => kernels.mul_q80(rows, q80, out),
                TensorType::Q4K => kernels.mul_q4k(rows, k, out),
                TensorType::Q5K => kernels.mul_q5k(rows, k, out),
                TensorType::Q6K => kernels.mul_q6k(rows, k, out),
            },
        )
    }
}

/// Converte valor a valor.
fn each<const N: usize>(row: &[u8], out: &mut [f32], f: impl Fn([u8; N]) -> f32) {
    for (bytes, out) in row.as_chunks().0.iter().zip(out) {
        *out = f(*bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Serial;
    use crate::kernels::tests::{Lcg, levels, weights_at};
    use crate::store_f16;

    const COLS: usize = 2 * K_LEN;
    const ROWS: usize = 5;

    /// Pesos ao acaso; os dos formatos em blocos, com as escalas no lugar.
    fn weights(kind: TensorType) -> Vec<u8> {
        let (at, halves) = match kind {
            TensorType::Q4K | TensorType::Q5K => (0, 2),
            TensorType::Q6K => (208, 1),
            TensorType::Q8_0 => (0, 1),
            TensorType::F32 | TensorType::F16 | TensorType::Bf16 => {
                let x = Lcg(7).vec(COLS * ROWS);
                let mut half = vec![0; 2 * x.len()];
                store_f16(&x, &mut half).unwrap();
                return match kind {
                    TensorType::F32 => x.iter().flat_map(|v| v.to_le_bytes()).collect(),
                    TensorType::F16 => half,
                    _ => x
                        .iter()
                        .flat_map(|v| v.to_le_bytes()[2..].to_vec())
                        .collect(),
                };
            }
        };
        let blocks = COLS * ROWS / kind.block_len();
        weights_at(7, blocks, kind.block_bytes(), at, halves)
    }

    #[test]
    fn produto_igual_ao_das_linhas_abertas_em_todo_formato() {
        let x = Lcg(3).vec(COLS);
        for kind in [
            TensorType::F16,
            TensorType::Bf16,
            TensorType::Q8_0,
            TensorType::Q4K,
            TensorType::Q5K,
            TensorType::Q6K,
        ] {
            let data = weights(kind);
            let m = Matrix {
                kind,
                data: &data,
                cols: COLS,
                rows: ROWS,
            };
            let mut want = [0.0f64; ROWS];
            let mut size = [0.0f64; ROWS];
            for i in 0..ROWS {
                let mut row = vec![0.0; COLS];
                m.row(i, &mut row).unwrap();
                for (w, x) in row.iter().zip(&x) {
                    want[i] += f64::from(*w) * f64::from(*x);
                    size[i] += (f64::from(*w) * f64::from(*x)).abs();
                }
            }
            for k in levels() {
                let mut out = [0.0; ROWS];
                let mut q = Quantized::new(COLS);
                m.mul(k, &Serial, &x, &mut q, &mut out).unwrap();
                for i in 0..ROWS {
                    // Um passo dos 8 bits da ativação é 1/127 do maior valor.
                    let err = (f64::from(out[i]) - want[i]).abs();
                    assert!(err < 4.0e-3 * size[i], "{kind:?} {i}: {err}");
                }
            }
            assert_eq!(m.row(ROWS, &mut [0.0; COLS]), Err(ShapeError));
            assert_eq!(m.row(0, &mut [0.0; COLS - 1]), Err(ShapeError));
        }
    }
}
