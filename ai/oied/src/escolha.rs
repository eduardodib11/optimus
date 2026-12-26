//! A escolha do token: a gulosa, ou o sorteio entre os [`MELHORES`] pela
//! temperatura. O alvo não tem ponto flutuante de hardware (ADR 0025), então
//! a gulosa compara os bits, e o sorteio só faz conta sobre poucos valores.

/// Candidatos do sorteio (o padrão do `llama.cpp`).
const MELHORES: usize = 40;

/// Coeficientes de `2^f` em `[0, 1]`, do grau 1 ao 5.
#[allow(
    clippy::approx_constant,
    reason = "o primeiro é o ln 2 arredondado a f32"
)]
const COEFICIENTES: [f32; 5] = [
    0.693_147_2,
    0.240_226_5,
    0.055_504_1,
    0.009_618_1,
    0.001_333_4,
];

/// `e^x` para `x` até zero, com erro relativo abaixo de 1e-4.
fn exp(x: f32) -> f32 {
    const LOG2_E: f32 = core::f32::consts::LOG2_E;
    let y = x * LOG2_E;
    if y.is_nan() || y <= -126.0 {
        return 0.0;
    }
    // `as` trunca para zero; `y` não é positivo, então o teto.
    #[allow(clippy::cast_possible_truncation)]
    let k = y as i32 - 1;
    #[allow(clippy::cast_precision_loss)]
    let f = y - k as f32;
    let serie = COEFICIENTES.iter().rev().fold(0.0, |soma, c| soma * f + c);
    let base = 1.0 + f * serie;
    #[allow(clippy::cast_sign_loss)]
    let potencia = f32::from_bits(((k + 127).max(0) as u32) << 23);
    base * potencia
}

/// Um valor em `[0, 1)` (`SplitMix64`).
fn sorteia(estado: &mut u64) -> f32 {
    *estado = estado.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *estado;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    #[allow(clippy::cast_precision_loss)]
    let unidade = (z >> 40) as f32 / 16_777_216.0;
    unidade
}

/// O token entre os `permitido`; `None` se nenhum serve. `temperatura` em
/// milésimos, 0 é a escolha gulosa.
pub fn escolhe(
    logits: &[f32],
    permitido: impl Fn(u32) -> bool,
    temperatura: u16,
    estado: &mut u64,
) -> Option<u32> {
    let quantos = if temperatura == 0 { 1 } else { MELHORES };
    let mut melhores = [(0.0f32, 0u32); MELHORES];
    let mut n = 0;
    for (id, &logit) in (0u32..).zip(logits) {
        // O pior dos guardados fica no fim; a comparação é de inteiros.
        if (n == quantos && logit.total_cmp(&melhores[n - 1].0).is_le()) || !permitido(id) {
            continue;
        }
        let onde = melhores[..n].partition_point(|m| m.0.total_cmp(&logit).is_ge());
        n = (n + 1).min(quantos);
        melhores[onde..n].rotate_right(1);
        melhores[onde] = (logit, id);
    }
    let melhores = &mut melhores[..n];
    let &(maior, primeiro) = melhores.first()?;
    if temperatura == 0 {
        return Some(primeiro);
    }
    let temperatura = f32::from(temperatura) / 1000.0;
    let mut soma = 0.0;
    for (peso, _) in melhores.iter_mut() {
        *peso = exp((*peso - maior) / temperatura);
        soma += *peso;
    }
    let mut alvo = sorteia(estado) * soma;
    for &(peso, id) in melhores.iter() {
        alvo -= peso;
        if alvo < 0.0 {
            return Some(id);
        }
    }
    Some(primeiro)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_bate_com_o_do_host() {
        for i in 0..2000 {
            #[allow(clippy::cast_precision_loss)]
            let x = -(i as f32) * 0.01;
            let (a, b) = (exp(x), x.exp());
            assert!((a - b).abs() <= b * 1e-4, "{x}: {a} e {b}");
        }
        assert!(exp(-1000.0) <= 0.0);
    }

    #[test]
    fn gulosa_e_sorteio_respeitam_os_permitidos() {
        let logits = [1.0, 9.0, 3.0, -2.0, 8.0];
        let mut s = 7;
        assert_eq!(escolhe(&logits, |_| true, 0, &mut s), Some(1));
        assert_eq!(escolhe(&logits, |id| id != 1, 0, &mut s), Some(4));
        assert_eq!(escolhe(&logits, |_| false, 0, &mut s), None);
        for _ in 0..200 {
            let id = escolhe(&logits, |id| id == 2 || id == 3, 2000, &mut s);
            assert!(matches!(id, Some(2 | 3)));
        }
        // Temperatura baixa fica no melhor.
        for _ in 0..50 {
            assert_eq!(escolhe(&logits, |_| true, 10, &mut s), Some(1));
        }
    }
}
