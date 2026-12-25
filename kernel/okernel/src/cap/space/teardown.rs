//! Destruição de uma tabela sem recursão (T-858).
//!
//! Uma tabela guarda capabilities de outras tabelas, direto ou por uma
//! `Thread` ligada a elas, e nada limita o comprimento dessa cadeia além da
//! cota. Se cada tabela destruísse a seguinte dentro da própria destruição,
//! a cadeia gastaria a pilha de kernel (16 KiB) elo por elo.
//!
//! Aqui o `Drop` de [`CapSpace`] põe as folhas da tabela numa lista de
//! [`Remains`] e a esvazia num laço: a última referência a outra tabela,
//! achada num slot, só acrescenta os restos dela à lista. O nó da lista
//! nasce com a tabela, porque destruir não pode depender de alocar.

use alloc::boxed::Box;
use alloc::vec::Vec;

use super::{CapObject, CapSpace, Slot};
use crate::cap::Charge;

/// O que sobra de uma tabela morta: as folhas, com as capabilities ainda
/// por destruir, e a cobrança. Os campos morrem nesta ordem, então os bytes
/// só voltam à cota depois de as folhas voltarem ao heap.
#[derive(Debug)]
pub struct Remains<O: CapObject> {
    leaves: Vec<Box<[Slot<O>]>>,
    charge: Option<Charge>,
    /// O próximo da lista. Sai daqui antes de o nó morrer.
    next: Option<Box<Self>>,
}

impl<O: CapObject> Remains<O> {
    /// Nó vazio, para uma tabela nova.
    pub(super) const fn empty() -> Self {
        Self {
            leaves: Vec::new(),
            charge: None,
            next: None,
        }
    }
}

impl<const N: usize, O: CapObject> CapSpace<N, O> {
    /// Passa as folhas e a cobrança ao nó reservado e o devolve; `None` se
    /// já passou. Depois disto a tabela só pode ser destruída.
    pub(in crate::cap) fn bury(&mut self) -> Option<Box<Remains<O>>> {
        let mut remains = self.remains.take()?;
        remains.leaves = core::mem::take(&mut self.leaves);
        remains.charge = Some(self.charge.take());
        Some(remains)
    }
}

impl<const N: usize, O: CapObject> Drop for CapSpace<N, O> {
    /// Destrói as capabilities da tabela e as das tabelas que só elas
    /// mantinham, com a mesma pilha para qualquer comprimento de cadeia.
    fn drop(&mut self) {
        let mut pending = self.bury();
        while let Some(mut table) = pending {
            pending = table.next.take();
            for slot in table.leaves.iter_mut().flatten() {
                let Some(cap) = slot.cap.take() else {
                    continue;
                };
                if let Some(mut found) = cap.object.into_remains() {
                    found.next = pending;
                    pending = Some(found);
                }
            }
        }
    }
}
