//! Alocador com liberação adiada (ADR 0052, item 5).

use crate::io::IoError;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use optfs_format::FIRST_ALLOC;

/// O que mudou desde [`Allocator::begin`].
#[derive(Default)]
struct Journal {
    /// Blocos tomados.
    new: Vec<u64>,
    /// Quantos deles já voltaram.
    back: usize,
    /// Blocos liberados.
    freed: usize,
    /// Txg em que foram liberados.
    txg: Option<u64>,
}

/// Mapa de bits em memória mais os blocos liberados ainda não
/// reutilizáveis.
///
/// Um bloco liberado no txg `N` ainda é referenciado pela árvore do txg
/// `N - 1`, o superbloco de reserva. Só depois que o txg `N + 1` é
/// confirmado ([`Allocator::confirmed`]) ele volta a ser alocável.
pub struct Allocator {
    used: Vec<u64>,
    blocks: u64,
    /// Liberados por `(txg, palavra do mapa)`, um bit por bloco: apagar um
    /// arquivo grande custa um item a cada 64 blocos seguidos, não um por
    /// bloco.
    pending: BTreeMap<(u64, u64), u64>,
    hint: u64,
    journal: Option<Journal>,
}

impl Allocator {
    /// Alocador de um volume de `blocks` blocos, com os reservados em uso
    /// e o último (cópia do cabeçalho).
    #[must_use]
    pub fn new(blocks: u64) -> Self {
        let words = usize::try_from(blocks.div_ceil(64)).unwrap_or(0);
        let mut a = Self {
            used: alloc::vec![0; words],
            blocks,
            pending: BTreeMap::new(),
            hint: FIRST_ALLOC,
            journal: None,
        };
        for b in 0..FIRST_ALLOC.min(blocks) {
            a.set(b, true);
        }
        if blocks > 0 {
            a.set(blocks - 1, true);
        }
        a
    }

    fn set(&mut self, b: u64, v: bool) {
        let (w, bit) = (usize::try_from(b / 64).unwrap_or(0), b % 64);
        if let Some(x) = self.used.get_mut(w) {
            if v {
                *x |= 1 << bit;
            } else {
                *x &= !(1 << bit);
            }
        }
    }

    /// Se o bloco está em uso.
    #[must_use]
    pub fn is_used(&self, b: u64) -> bool {
        let (w, bit) = (usize::try_from(b / 64).unwrap_or(usize::MAX), b % 64);
        self.used.get(w).is_none_or(|x| x >> bit & 1 == 1)
    }

    /// Marca um bloco como em uso (montagem: o que a árvore alcança).
    pub fn mark_used(&mut self, b: u64) {
        self.set(b, true);
    }

    /// Aloca um bloco livre.
    ///
    /// # Errors
    /// [`IoError::Full`] se não há bloco livre.
    pub fn alloc(&mut self) -> Result<u64, IoError> {
        for i in 0..self.blocks {
            let b = FIRST_ALLOC + (self.hint - FIRST_ALLOC + i) % (self.blocks - FIRST_ALLOC);
            if !self.is_used(b) {
                self.set(b, true);
                self.hint = b + 1;
                if self.hint >= self.blocks {
                    self.hint = FIRST_ALLOC;
                }
                if let Some(j) = &mut self.journal {
                    j.new.push(b);
                }
                return Ok(b);
            }
        }
        Err(IoError::Full)
    }

    /// Passa a anotar o que muda, para uma operação que pode falhar no meio.
    pub fn begin(&mut self) {
        self.journal = Some(Journal::default());
    }

    /// Desfaz o alocado e o liberado desde [`Allocator::begin`]. Só vale se
    /// nada daquilo foi ao disco, e se o que veio antes foi liberado em txg
    /// menor.
    pub fn rollback(&mut self) {
        if let Some(j) = self.journal.take() {
            if let Some(txg) = j.txg {
                self.pending.split_off(&(txg, 0));
            }
            for b in j.new {
                self.set(b, false);
            }
        }
    }

    /// Libera `b` no txg `txg`: o bloco continua em uso até o txg
    /// seguinte ser confirmado.
    pub fn free(&mut self, txg: u64, b: u64) {
        *self.pending.entry((txg, b / 64)).or_default() |= 1 << (b % 64);
        if let Some(j) = &mut self.journal {
            j.freed += 1;
            j.txg.get_or_insert(txg);
        }
    }

    /// Se o bloco já está na lista de liberados ainda não reutilizáveis.
    #[must_use]
    pub fn is_pending(&self, b: u64) -> bool {
        self.pending
            .iter()
            .any(|(&(_, w), bits)| w == b / 64 && bits >> (b % 64) & 1 == 1)
    }

    /// Total de blocos do volume.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.blocks
    }

    /// Libera já um bloco que nasceu no txg corrente e nunca foi gravado.
    pub fn free_now(&mut self, b: u64) {
        self.set(b, false);
        if let Some(j) = &mut self.journal {
            j.back += 1;
        }
    }

    /// Blocos tomados e blocos liberados desde [`Allocator::begin`].
    #[must_use]
    pub fn balance(&self) -> (usize, usize) {
        self.journal
            .as_ref()
            .map_or((0, 0), |j| (j.new.len() - j.back, j.freed))
    }

    /// O txg `txg` foi confirmado: o que foi liberado em `txg - 1` ou
    /// antes volta a ser alocável.
    pub fn confirmed(&mut self, txg: u64) {
        self.journal = None;
        let keep = self.pending.split_off(&(txg, 0));
        for ((_, w), bits) in core::mem::replace(&mut self.pending, keep) {
            if let Some(x) = usize::try_from(w).ok().and_then(|w| self.used.get_mut(w)) {
                *x &= !bits;
            }
        }
    }

    /// Blocos livres agora (sem contar os pendentes).
    #[must_use]
    pub fn free_blocks(&self) -> u64 {
        // Nenhum bit além de `blocks` é marcado.
        let used: u64 = self.used.iter().map(|w| u64::from(w.count_ones())).sum();
        self.blocks.saturating_sub(used)
    }
}

#[cfg(test)]
mod tests {
    use super::Allocator;

    #[test]
    fn liberar_um_arquivo_grande_ocupa_pouca_memoria() {
        let mut a = Allocator::new(1 << 20);
        let taken: alloc::vec::Vec<u64> = (0..100_000).map(|_| a.alloc().unwrap()).collect();
        let free = a.free_blocks();
        a.begin();
        for &b in &taken {
            a.free(7, b);
        }
        assert_eq!(a.balance(), (0, 100_000));
        assert!(a.pending.len() <= 100_000 / 64 + 1, "{}", a.pending.len());
        assert!(a.is_pending(taken[500]));
        a.confirmed(8);
        assert_eq!(a.free_blocks(), free + 100_000);
    }

    #[test]
    fn desfazer_nao_mexe_no_que_ja_estava_liberado() {
        let mut a = Allocator::new(256);
        let (x, y) = (a.alloc().unwrap(), a.alloc().unwrap());
        a.free(3, x);
        a.begin();
        a.free(4, y);
        a.rollback();
        assert!(a.is_pending(x) && !a.is_pending(y) && a.is_used(y));
    }
}
