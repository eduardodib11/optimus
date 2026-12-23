//! Limiares de pressão de memória (ADR 0038, item 5): o nível **baixo**
//! afirma com menos de 1/8 dos quadros livres e o **crítico** com menos de
//! 1/32; cada um só desafirma ao passar de 1/8 + 1/16 (ou 1/32 + 1/64), a
//! histerese.
//!
//! Só há atômicos: a sinalização (os `Interrupt`s sintéticos) roda num ponto
//! sem travas, a partir de [`Pressure::take`], enquanto outra CPU recalcula
//! os níveis. Quem chama [`Pressure::update`] serializa a contagem dos livres
//! com o recálculo, para uma contagem velha não valer por último.

#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicBool, Ordering};

/// Nível baixo (argumento de [`Pressure::asserted`]).
pub const LOW: usize = 0;
/// Nível crítico.
pub const CRITICAL: usize = 1;

/// O nível `level` fica afirmado com `free` de `total` quadros livres, se
/// antes estava `asserted`.
#[must_use]
pub const fn next(level: usize, asserted: bool, free: usize, total: usize) -> bool {
    let (limit, rearm) = if level == LOW {
        (total / 8, total / 8 + total / 16)
    } else {
        (total / 32, total / 32 + total / 64)
    };
    if asserted {
        free <= rearm
    } else {
        free < limit
    }
}

/// Estado dos dois níveis e um bit de mudança ainda não sinalizada.
pub struct Pressure {
    asserted: [AtomicBool; 2],
    changed: AtomicBool,
}

impl Default for Pressure {
    fn default() -> Self {
        Self::new()
    }
}

impl Pressure {
    /// Nada afirmado.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            asserted: [AtomicBool::new(false), AtomicBool::new(false)],
            changed: AtomicBool::new(false),
        }
    }

    /// Recalcula os níveis com `free` de `total` quadros.
    pub fn update(&self, free: usize, total: usize) {
        for (level, flag) in self.asserted.iter().enumerate() {
            let was = flag.load(Ordering::Relaxed);
            let now = next(level, was, free, total);
            if now != was
                && flag
                    .compare_exchange(was, now, Ordering::Relaxed, Ordering::Relaxed)
                    .is_ok()
            {
                self.changed.store(true, Ordering::Release);
            }
        }
    }

    /// O nível `level` está afirmado agora?
    pub fn asserted(&self, level: usize) -> bool {
        self.asserted[level].load(Ordering::Relaxed)
    }

    /// Algum nível mudou desde a última chamada? Custa uma leitura quando
    /// nada mudou. Quem recebe `true` entrega os dois níveis, lidos por
    /// [`asserted`](Self::asserted) na hora da entrega.
    #[must_use]
    pub fn take(&self) -> bool {
        self.changed.load(Ordering::Relaxed) && self.changed.swap(false, Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiares_e_histerese() {
        let total = 3200;
        // Baixo: afirma abaixo de 400 e só desafirma acima de 600.
        assert!(!next(LOW, false, 400, total) && next(LOW, false, 399, total));
        assert!(next(LOW, true, 600, total) && !next(LOW, true, 601, total));
        // Crítico: abaixo de 100, desafirma acima de 150.
        assert!(!next(CRITICAL, false, 100, total) && next(CRITICAL, false, 99, total));
        assert!(next(CRITICAL, true, 150, total) && !next(CRITICAL, true, 151, total));
    }

    #[test]
    fn so_sinaliza_mudanca() {
        let p = Pressure::new();
        let levels = || [p.asserted(LOW), p.asserted(CRITICAL)];
        p.update(1000, 3200);
        assert!(!p.take());
        p.update(90, 3200);
        assert!(p.take() && levels() == [true, true]);
        assert!(!p.take());
        p.update(500, 3200);
        assert!(p.take() && levels() == [true, false]);
        p.update(500, 3200);
        assert!(!p.take());
        p.update(700, 3200);
        assert!(p.take() && levels() == [false, false]);
    }
}
