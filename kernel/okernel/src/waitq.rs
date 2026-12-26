//! Fila de espera de threads num objeto do kernel (T-881).
//!
//! As filas do `Endpoint`, da `Notification` e do futex crescem no heap do
//! kernel. Cobrar esse espaço de quem criou o objeto deixaria um cliente com
//! muitas threads gastar a cota do servidor; quem paga é a thread, que
//! espera em um lugar por vez. Para isso valer, a fila não pode guardar o
//! espaço de quem já saiu: tirar alguém devolve ao heap o que sobra.
//!
//! - Até [`KEEP`] lugares ficam na fila mesmo vazia, para o IPC não ir ao
//!   heap a cada mensagem. O dono do objeto os paga ao criá-lo
//!   ([`WaitQueue::KEPT_BYTES`]).
//! - Acima disso, a fila tem menos de quatro lugares por thread, que a
//!   thread paga ao ser criada ([`THREAD_BYTES`]).

#![forbid(unsafe_code)]

use alloc::collections::VecDeque;
use alloc::sync::Arc;

use kabi::Error;

use crate::thread::Thread;

/// Lugares que uma fila guarda mesmo vazia (o primeiro tamanho de um
/// `VecDeque` de ponteiros).
const KEEP: usize = 4;

/// Lugares por item, no máximo, numa fila maior que [`KEEP`].
const SLACK: usize = 4;

/// O que uma thread pode ocupar nas filas, cobrado com ela: quatro lugares
/// na fila em que espera (a do futex tem os maiores) e quatro na lista de
/// threads vivas do processo.
pub(crate) const THREAD_BYTES: u64 =
    (SLACK * (size_of::<(u64, Arc<Thread>)>() + size_of::<Arc<Thread>>())) as u64;

/// Fila FIFO que devolve ao heap o espaço de quem sai.
pub(crate) struct WaitQueue<T>(VecDeque<T>);

impl<T> Default for WaitQueue<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> WaitQueue<T> {
    /// Bytes que a fila pode guardar vazia, cobrados com o objeto dela.
    pub(crate) const KEPT_BYTES: u64 = (KEEP * size_of::<T>()) as u64;

    /// Fila vazia, sem memória.
    pub(crate) const fn new() -> Self {
        Self(VecDeque::new())
    }

    /// Itens na fila.
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    /// Ninguém na fila.
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Os itens, na ordem de chegada.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.0.iter()
    }

    /// O primeiro da fila.
    pub(crate) fn front(&self) -> Option<&T> {
        self.0.front()
    }

    /// Põe no fim da fila o que `item` devolve, chamado só com o lugar
    /// garantido.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem memória; `item` não roda.
    pub(crate) fn push_with(&mut self, item: impl FnOnce() -> T) -> Result<(), Error> {
        self.0.try_reserve(1).map_err(|_| Error::QuotaExceeded)?;
        self.0.push_back(item());
        Ok(())
    }

    /// Põe `item` no fim da fila.
    ///
    /// # Errors
    ///
    /// Os de [`push_with`](Self::push_with).
    pub(crate) fn push(&mut self, item: T) -> Result<(), Error> {
        self.push_with(|| item)
    }

    /// O item `i`.
    pub(crate) fn get(&self, i: usize) -> Option<&T> {
        self.0.get(i)
    }

    /// Tira o primeiro da fila.
    pub(crate) fn pop_front(&mut self) -> Option<T> {
        let item = self.0.pop_front();
        self.trim();
        item
    }

    /// Tira o item `i`; a ordem dos outros não muda.
    pub(crate) fn remove(&mut self, i: usize) -> Option<T> {
        let item = self.0.remove(i);
        self.trim();
        item
    }

    /// Devolve o que sobra, se a fila passou de [`KEEP`]. É o único custo no
    /// caminho do IPC: uma comparação.
    #[inline]
    fn trim(&mut self) {
        if self.0.capacity() > KEEP {
            self.shrink();
        }
    }

    /// Vazia, a fila devolve tudo, sem precisar do heap; com um quarto
    /// ocupado ou menos, passa para uma com o dobro do ocupado. Sem memória
    /// para a menor, tenta de novo na próxima saída.
    #[cold]
    #[inline(never)]
    fn shrink(&mut self) {
        let len = self.0.len();
        if len == 0 {
            self.0 = VecDeque::new();
        } else if len <= self.0.capacity() / SLACK {
            let mut smaller = VecDeque::new();
            if smaller.try_reserve_exact((2 * len).max(KEEP)).is_ok() {
                smaller.append(&mut self.0);
                self.0 = smaller;
            }
        }
    }

    /// Lugares que a fila tem no heap.
    #[cfg(test)]
    pub(crate) fn capacity(&self) -> usize {
        self.0.capacity()
    }
}

impl<T> IntoIterator for WaitQueue<T> {
    type Item = T;
    type IntoIter = alloc::collections::vec_deque::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

#[cfg(test)]
mod tests;
