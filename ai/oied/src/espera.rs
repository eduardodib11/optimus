//! A espera ativa das threads de cálculo antes de dormir (T-911).
//!
//! Cada token passa por centenas de produtos de matriz, e a equipe se
//! encontra duas vezes em cada um. Dormir e acordar pelo futex a cada vez
//! custava perto de 17 % do primeiro token no perfil Básico.

use core::sync::atomic::{AtomicU32, Ordering};

/// Quanto girar antes de dormir: cobre o trabalho em série entre um produto
/// e outro e a diferença entre as threads, e não passa de um instante para
/// quem precisa da CPU.
const GIRO_NS: u64 = 500_000;
/// Voltas entre uma leitura do relógio e outra.
const VOLTAS: u32 = 64;

/// Gira enquanto `palavra` vale `vista`, por até `GIRO_NS` do relógio
/// `agora`. `false` se ela não mudou: quem chama dorme.
pub fn gira(palavra: &AtomicU32, vista: u32, mut agora: impl FnMut() -> u64) -> bool {
    let prazo = agora().saturating_add(GIRO_NS);
    loop {
        for _ in 0..VOLTAS {
            if palavra.load(Ordering::Acquire) != vista {
                return true;
            }
            core::hint::spin_loop();
        }
        if agora() >= prazo {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volta_assim_que_a_palavra_muda() {
        let palavra = AtomicU32::new(7);
        let mut leituras = 0u64;
        let mudou = gira(&palavra, 7, || {
            leituras += 1;
            if leituras == 3 {
                palavra.store(8, Ordering::Release);
            }
            leituras
        });
        assert!(mudou);
        assert!(leituras < 10, "{leituras}");
    }

    #[test]
    fn desiste_no_prazo() {
        let palavra = AtomicU32::new(7);
        let mut agora = 1_000;
        let mudou = gira(&palavra, 7, || {
            agora += 1_000;
            agora
        });
        assert!(!mudou);
        // O relógio anda 1 µs por leitura: passa o prazo e não muito mais.
        assert!((GIRO_NS..=GIRO_NS + 5_000).contains(&(agora - 1_000)));
    }
}
