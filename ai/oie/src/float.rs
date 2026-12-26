//! Kernels de ponto flutuante: produto escalar, soma escalada, ativação,
//! softmax, normalização e rotação das posições.
//!
//! Os blocos `asm!` andam de oito em oito valores ([`Lanes`]). O resto de um
//! vetor passa pelo mesmo bloco numa cópia completada com zeros, então o
//! resultado não depende de onde o vetor está na memória.

use crate::kernels::Chosen;
use crate::quant::{Q8_0_BYTES, Q8_0_LEN, f32_to_f16, sqrt};
use crate::{Kernels, ShapeError, arch, scalar};

/// Oito valores, a unidade dos blocos.
pub(crate) type Lanes = [f32; LANES];
/// Oito valores em 16 bits, como estão no arquivo ou no cache.
pub(crate) type Halves = [u8; 2 * LANES];

const LANES: usize = 8;

/// Chama a função de mesmo nome do nível.
macro_rules! call {
    ($k:expr, $name:ident ( $($arg:expr),* )) => {
        match $k.0 {
            Chosen::Scalar => scalar::float::$name($($arg),*),
            Chosen::Sse2 => arch::sse2::float::$name($($arg),*),
            Chosen::Avx2(a) => arch::avx2::float::$name(a, $($arg),*),
        }
    };
}

/// Como [`call`], para o que não devolve nada no escalar.
macro_rules! run {
    ($k:expr, $name:ident ( $($arg:expr),* )) => {
        match $k.0 {
            Chosen::Scalar => scalar::float::$name($($arg),*),
            Chosen::Sse2 => {
                arch::sse2::float::$name($($arg),*);
            }
            Chosen::Avx2(a) => {
                arch::avx2::float::$name(a, $($arg),*);
            }
        }
    };
}

/// `tail` completado com `fill`.
fn pad<T: Copy, const N: usize>(tail: &[T], fill: T) -> [T; N] {
    let mut out = [fill; N];
    out[..tail.len()].copy_from_slice(tail);
    out
}

impl Kernels {
    /// Produto escalar.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se os tamanhos diferem.
    pub fn dot(self, a: &[f32], b: &[f32]) -> Result<f32, ShapeError> {
        same(a.len(), b.len())?;
        let ((a, a_tail), (b, b_tail)) = (a.as_chunks(), b.as_chunks());
        let mut sum = call!(self, dot_f32(a, b));
        if !a_tail.is_empty() {
            sum += call!(self, dot_f32(&[pad(a_tail, 0.0)], &[pad(b_tail, 0.0)]));
        }
        Ok(sum)
    }

    /// `out[i] = linha i · x`, com as linhas em `F16` (little-endian), uma
    /// depois da outra em `rows`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `rows` não tem `out.len()` linhas de `x.len()`
    /// valores.
    pub fn mul_f16(self, rows: &[u8], x: &[f32], out: &mut [f32]) -> Result<(), ShapeError> {
        mul_halves(rows, x, out, |row, x| call!(self, dot_f16(row, x)))
    }

    /// Como [`Self::mul_f16`], com as linhas em `BF16`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `rows` não tem `out.len()` linhas de `x.len()`
    /// valores.
    pub fn mul_bf16(self, rows: &[u8], x: &[f32], out: &mut [f32]) -> Result<(), ShapeError> {
        mul_halves(rows, x, out, |row, x| call!(self, dot_bf16(row, x)))
    }

    /// Soma escalada: `y += a * x`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se os tamanhos diferem.
    pub fn axpy(self, y: &mut [f32], a: f32, x: &[f32]) -> Result<(), ShapeError> {
        same(y.len(), x.len())?;
        let (x, x_tail) = x.as_chunks();
        let last = [pad(x_tail, 0.0)];
        in_place(y, 0.0, |y, tail| {
            run!(self, axpy_f32(y, a, if tail { &last } else { x }));
        });
        Ok(())
    }

    /// Soma escalada de valores em `F16` (little-endian), como os do cache
    /// KV: `y += a * x`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `x` não tem dois bytes por valor de `y`.
    pub fn axpy_f16(self, y: &mut [f32], a: f32, x: &[u8]) -> Result<(), ShapeError> {
        same(y.len() * 2, x.len())?;
        let (x, x_tail) = x.as_chunks();
        let last = [pad(x_tail, 0)];
        in_place(y, 0.0, |y, tail| {
            run!(self, axpy_f16(y, a, if tail { &last } else { x }));
        });
        Ok(())
    }

    /// Soma escalada de valores em blocos `Q8_0`, como os do cache KV em 8
    /// bits: `y += a * x`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `y` não tem um número inteiro de blocos de 32 ou `x`
    /// não tem um bloco para cada.
    pub fn axpy_q80(self, y: &mut [f32], a: f32, x: &[u8]) -> Result<(), ShapeError> {
        let (y, y_tail) = y.as_chunks_mut::<Q8_0_LEN>();
        let (x, x_tail) = x.as_chunks::<Q8_0_BYTES>();
        same(y.len(), x.len())?;
        same(y_tail.len() + x_tail.len(), 0)?;
        run!(self, axpy_q80(y, a, x));
        Ok(())
    }

    /// Produto valor a valor: `y *= x`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se os tamanhos diferem.
    pub fn mul_assign(self, y: &mut [f32], x: &[f32]) -> Result<(), ShapeError> {
        same(y.len(), x.len())?;
        let (x, x_tail) = x.as_chunks();
        let last = [pad(x_tail, 0.0)];
        in_place(y, 0.0, |y, tail| {
            run!(self, mul(y, 0.0, if tail { &last } else { x }));
        });
        Ok(())
    }

    /// Rotação das posições (RoPE): cada par `(x[2i], x[2i + 1])` gira pelo
    /// ângulo cujo cosseno e seno são `turn[2i]` e `turn[2i + 1]`.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se os tamanhos diferem ou são ímpares.
    pub fn rotate(self, x: &mut [f32], turn: &[f32]) -> Result<(), ShapeError> {
        same(x.len(), turn.len())?;
        same(x.len() % 2, 0)?;
        let (turn, turn_tail) = turn.as_chunks();
        let last = [pad(turn_tail, 0.0)];
        in_place(x, 0.0, |x, tail| {
            run!(self, rotate(x, 0.0, if tail { &last } else { turn }));
        });
        Ok(())
    }

    /// `x *= a`.
    pub fn scale(self, x: &mut [f32], a: f32) {
        in_place(x, 0.0, |x, _| {
            run!(self, scale(x, a));
        });
    }

    /// Ativação `SiLU`: `x / (1 + e^-x)`.
    pub fn silu(self, x: &mut [f32]) {
        in_place(x, 0.0, |x, _| {
            run!(self, silu(x, 0.0));
        });
    }

    /// Softmax. Um valor infinito negativo (token mascarado) recebe
    /// probabilidade zero exata. Um NaN, ou nenhum valor finito, deixa tudo
    /// NaN.
    pub fn softmax(self, x: &mut [f32]) {
        // A ordem de `total_cmp` só usa os bits: serve aqui, onde o `f32` é
        // por software, e põe um NaN positivo acima de tudo.
        let Some(max) = x.iter().copied().max_by(f32::total_cmp) else {
            return;
        };
        let mut sum = 0.0;
        in_place(x, f32::NEG_INFINITY, |x, _| sum += call!(self, exp(x, max)));
        self.scale(x, 1.0 / sum);
    }

    /// Normalização `RMSNorm`, sem os pesos: divide por
    /// `raiz(média(x²) + eps)`.
    #[allow(
        clippy::cast_precision_loss,
        reason = "vetores têm menos de 2^24 valores"
    )]
    pub fn rms_norm(self, x: &mut [f32], eps: f32) {
        if x.is_empty() {
            return;
        }
        if let Ok(squares) = self.dot(x, x) {
            self.scale(x, 1.0 / sqrt(squares / x.len() as f32 + eps));
        }
    }
}

/// Grava `x` em `F16` (little-endian), arredondando ao mais próximo, para o
/// cache KV.
///
/// # Errors
///
/// [`ShapeError`] se `out` não tem dois bytes por valor de `x`.
pub fn store_f16(x: &[f32], out: &mut [u8]) -> Result<(), ShapeError> {
    same(x.len() * 2, out.len())?;
    for (x, out) in x.iter().zip(out.as_chunks_mut().0) {
        *out = f32_to_f16(*x).to_le_bytes();
    }
    Ok(())
}

fn same(a: usize, b: usize) -> Result<(), ShapeError> {
    if a == b { Ok(()) } else { Err(ShapeError) }
}

/// Aplica `f` aos blocos inteiros de `y` e depois, com `true`, ao resto
/// completado com `fill`.
fn in_place(y: &mut [f32], fill: f32, mut f: impl FnMut(&mut [Lanes], bool)) {
    let (body, tail) = y.as_chunks_mut();
    f(body, false);
    if !tail.is_empty() {
        let mut last = [pad(tail, fill)];
        f(&mut last, true);
        tail.copy_from_slice(&last[0][..tail.len()]);
    }
}

fn mul_halves(
    rows: &[u8],
    x: &[f32],
    out: &mut [f32],
    dot: impl Fn(&[Halves], &[Lanes]) -> f32,
) -> Result<(), ShapeError> {
    let bytes = x.len().checked_mul(2).ok_or(ShapeError)?;
    if bytes == 0 || bytes.checked_mul(out.len()) != Some(rows.len()) {
        return Err(ShapeError);
    }
    let (x, x_tail) = x.as_chunks();
    let last = [pad(x_tail, 0.0)];
    for (row, out) in rows.chunks_exact(bytes).zip(out) {
        let (row, row_tail) = row.as_chunks();
        *out = dot(row, x);
        if !row_tail.is_empty() {
            *out += dot(&[pad(row_tail, 0)], &last);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
