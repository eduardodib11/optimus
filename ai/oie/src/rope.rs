//! Cossenos e senos da rotação das posições (`RoPE`).
//!
//! O par `i` da posição `p` gira por `p * base^(-2i / n)`, com `n` valores
//! por cabeça. Aqui não há `sin` nem `pow` (a crate é `no_std` e o `f64` é
//! por software), então cada giro é um número complexo: a tabela guarda o
//! das posições potências de dois, e o de uma posição qualquer é o produto
//! dos que os bits dela escolhem, com erro perto da precisão do `f64`.

use alloc::vec::Vec;

use crate::ShapeError;

/// Cosseno e seno de um ângulo.
type Turn = [f64; 2];

/// Os giros de todas as posições de um contexto.
#[derive(Clone, Debug)]
pub struct Rope {
    /// Pares por cabeça.
    pairs: usize,
    /// O giro de cada par nas posições 1, 2, 4, 8...
    powers: Vec<Turn>,
}

impl Rope {
    /// Para cabeças de `head` valores e posições abaixo de `context`.
    /// `base` é finito e pelo menos 1.
    pub fn new(base: f32, head: usize, context: usize) -> Self {
        let pairs = head / 2;
        let ratio = inverse_root(f64::from(base), pairs);
        let mut angle = 1.0;
        let mut row: Vec<Turn> = Vec::with_capacity(pairs);
        for _ in 0..pairs {
            row.push(cos_sin(angle));
            angle *= ratio;
        }
        let mut powers = Vec::new();
        let mut last = context.saturating_sub(1);
        while last > 0 {
            powers.extend_from_slice(&row);
            for turn in &mut row {
                *turn = compose(*turn, *turn);
            }
            last >>= 1;
        }
        Self { pairs, powers }
    }

    /// Os giros da posição `at`, como [`crate::Kernels::rotate`] os pede.
    ///
    /// # Errors
    ///
    /// [`ShapeError`] se `out` não tem um valor por posição da cabeça ou se
    /// `at` passa do contexto.
    #[allow(clippy::cast_possible_truncation, reason = "arredonda ao `f32`")]
    pub fn turns(&self, at: usize, out: &mut [f32]) -> Result<(), ShapeError> {
        let bits = self.powers.len() / self.pairs.max(1);
        if out.len() != 2 * self.pairs || at.checked_shr(bits as u32).unwrap_or(0) != 0 {
            return Err(ShapeError);
        }
        for (i, out) in out.as_chunks_mut().0.iter_mut().enumerate() {
            let steps = self.powers.iter().skip(i).step_by(self.pairs);
            let turn = steps
                .enumerate()
                .filter(|(bit, _)| at >> bit & 1 == 1)
                .fold([1.0, 0.0], |turn, (_, step)| compose(turn, *step));
            *out = turn.map(|v| v as f32);
        }
        Ok(())
    }
}

/// O giro de um ângulo somado ao de outro.
fn compose([ac, as_]: Turn, [bc, bs]: Turn) -> Turn {
    [ac * bc - as_ * bs, as_ * bc + ac * bs]
}

/// Cosseno e seno de `x`, entre 0 e 1, pela série de Taylor: o termo 22 já
/// fica abaixo da precisão do `f64`.
fn cos_sin(x: f64) -> Turn {
    let (mut cos, mut sin, mut term) = (1.0, 0.0, 1.0);
    for k in 1..=22u32 {
        term *= x / f64::from(k);
        match k % 4 {
            0 => cos += term,
            1 => sin += term,
            2 => cos -= term,
            _ => sin -= term,
        }
    }
    [cos, sin]
}

/// `base^(-1 / n)`, por bisseção: o `r` entre 0 e 1 com `r^n * base = 1`.
fn inverse_root(base: f64, n: usize) -> f64 {
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..64 {
        let mid = f64::midpoint(low, high);
        if (0..n).fold(base, |p, _| p * mid) < 1.0 {
            low = mid;
        } else {
            high = mid;
        }
    }
    high
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn giros_iguais_aos_da_cpu() {
        let context = 131_072;
        for (base, head) in [(10_000.0f32, 16), (1.0e7, 64), (1.0e7, 128), (1.0, 2)] {
            let rope = Rope::new(base, head, context);
            let mut out = vec![0.0; head];
            for at in [0, 1, 2, 3, 77, 4_095, 32_768, context - 1] {
                rope.turns(at, &mut out).unwrap();
                for (i, got) in out.chunks(2).enumerate() {
                    #[allow(clippy::cast_precision_loss)]
                    let (at, exponent) = (at as f64, -2.0 * i as f64 / head as f64);
                    let (sin, cos) = (at * f64::from(base).powf(exponent)).sin_cos();
                    let near = |g: f32, w: f64| (f64::from(g) - w).abs() < 6.0e-8;
                    assert!(near(got[0], cos) && near(got[1], sin), "{base} {at} {i}");
                }
            }
        }
    }

    #[test]
    fn posicao_ou_tamanho_errado_e_recusado() {
        let rope = Rope::new(10_000.0, 8, 100);
        assert_eq!(rope.turns(128, &mut [0.0; 8]), Err(ShapeError));
        assert_eq!(rope.turns(1, &mut [0.0; 6]), Err(ShapeError));
        // Um contexto de uma posição não tem giro nenhum.
        let one = Rope::new(10_000.0, 8, 1);
        assert!(one.turns(0, &mut [0.0; 8]).is_ok());
        assert_eq!(one.turns(1, &mut [0.0; 8]), Err(ShapeError));
    }
}
