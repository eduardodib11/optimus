//! Estado de um objeto `LAZY` (ADR 0038, item 1) e a lista dos espaços que o
//! mostram.
//!
//! A lista guarda referências fracas, e uma referência fraca segura no heap
//! o bloco do espaço mesmo depois de ele morrer e devolver a cobrança. Por
//! isso o espaço sai da lista assim que deixa de mostrar o objeto: no
//! `vm_unmap` da última região ([`Lazy::unlist`]) ou ao morrer
//! ([`SharedLazy::unlist_dead`]). Senão um serviço em laço (mapear o objeto
//! em muitos espaços, apagá-los e recomeçar com outro objeto) encheria o
//! heap do kernel com a cota parada (T-869).
//!
//! Um espaço pode morrer com qualquer trava na mão, até a do próprio objeto:
//! `mem_op` promove as referências da lista, e a última a sair pode ser a
//! dele. A morte então nunca espera pela trava: se ela está ocupada, fica o
//! aviso em [`SharedLazy::dead`], e quem a segura limpa a lista ao soltá-la.

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::mem::size_of;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, Ordering, fence};

use kabi::Error;
use kabi::vm::PAGE_SIZE;

use super::SharedAddressSpace;
use crate::cap::{Charge, compact};
use crate::mm::PhysAddr;
use crate::sync::{LockClass, SpinGuard, SpinLock};

/// Bit de um slot: a página tem frame (oculta ou presente).
pub(super) const COMMITTED: u64 = 1;
/// Bit de um slot: a página aparece nos mapeamentos.
pub(super) const PRESENT: u64 = 2;

/// Um espaço que mostra o objeto.
pub(super) struct Listed {
    /// `AddressSpace::id`: a lista está em ordem dele.
    id: u64,
    /// `AddressSpace::lazy_maps` depois do último mapeamento deste objeto.
    maps: u64,
    space: Weak<SharedAddressSpace>,
}

/// Estado de um objeto `LAZY`, sob a trava do objeto, que vem antes da do
/// `AddressSpace` (ADR 0031).
pub(super) struct Lazy {
    /// Cota do dono: metadados e um frame por página comprometida.
    pub(super) charge: Charge,
    /// Por página: zero (ausente) ou o frame com [`COMMITTED`] e, se
    /// visível, [`PRESENT`].
    pub(super) slots: Vec<u64>,
    /// Os espaços com região do objeto, em ordem de `id`. As regiões pagam
    /// as entradas e a folga do vetor ([`Listed::BYTES`]).
    spaces: Vec<Listed>,
}

impl Listed {
    /// O que cada região paga pela lista: o vetor dobra ao crescer e
    /// encolhe com um quarto ocupado, então há até quatro lugares por
    /// entrada.
    pub(super) const BYTES: usize = 4 * size_of::<Self>();
}

impl Lazy {
    pub(super) fn present(&self, page: u64) -> Option<PhysAddr> {
        self.visible(page, false)
    }

    /// Frame da página `page` numa visão normal (só presente) ou `raw`
    /// (oculta ou presente).
    pub(super) fn visible(&self, page: u64, raw: bool) -> Option<PhysAddr> {
        let slot = *self.slots.get(usize::try_from(page).ok()?)?;
        let need = if raw { COMMITTED } else { PRESENT };
        (slot & need != 0).then_some(PhysAddr(slot & !(PAGE_SIZE - 1)))
    }

    /// Os espaços vivos que mostram o objeto.
    pub(super) fn spaces(&self) -> impl Iterator<Item = Arc<SharedAddressSpace>> {
        self.spaces.iter().filter_map(|l| l.space.upgrade())
    }

    /// Devolve o lugar que [`reserve_space`](Self::reserve_space) reservou
    /// e não foi usado.
    pub(super) fn release_spare(&mut self) {
        compact(&mut self.spaces);
    }

    fn find(&self, id: u64) -> Result<usize, usize> {
        self.spaces.binary_search_by_key(&id, |l| l.id)
    }

    /// Garante lugar para mais um espaço na lista.
    pub(super) fn reserve_space(&mut self) -> Result<(), Error> {
        if self.spaces.len() < self.spaces.capacity() {
            return Ok(());
        }
        let double = self.spaces.capacity().max(1);
        self.spaces
            .try_reserve_exact(double)
            .or_else(|_| self.spaces.try_reserve_exact(1))
            .map_err(|_| Error::QuotaExceeded)
    }

    /// Põe na lista (com lugar já reservado) o espaço `id`, que acaba de
    /// mapear o objeto, com o `lazy_maps` dele.
    pub(super) fn list(&mut self, space: &Arc<SharedAddressSpace>, id: u64, maps: u64) {
        match self.find(id) {
            Ok(at) => self.spaces[at].maps = maps,
            Err(at) => {
                let space = Arc::downgrade(space);
                self.spaces.insert(at, Listed { id, maps, space });
            }
        }
    }

    /// Tira da lista o espaço `id`, se ele não mapeou o objeto de novo
    /// depois de `maps`.
    pub(super) fn unlist(&mut self, id: u64, maps: u64) {
        if let Ok(at) = self.find(id)
            && self.spaces[at].maps <= maps
        {
            self.spaces.remove(at);
            compact(&mut self.spaces);
        }
    }

    /// Tira da lista os espaços mortos.
    fn sweep(&mut self) {
        self.spaces.retain(|l| l.space.strong_count() > 0);
        compact(&mut self.spaces);
    }

    /// Entradas e lugares da lista.
    #[cfg(test)]
    pub(super) const fn listed(&self) -> (usize, usize) {
        (self.spaces.len(), self.spaces.capacity())
    }
}

/// [`Lazy`] com a trava do objeto.
pub(super) struct SharedLazy {
    lock: SpinLock<Lazy>,
    /// Algum espaço da lista morreu com a trava ocupada.
    dead: AtomicBool,
}

impl SharedLazy {
    pub(super) const fn new(charge: Charge, slots: Vec<u64>) -> Self {
        let lazy = Lazy {
            charge,
            slots,
            spaces: Vec::new(),
        };
        Self {
            lock: SpinLock::with_class(LockClass::Object, lazy),
            dead: AtomicBool::new(false),
        }
    }

    /// O estado, sem travar (no `Drop` do objeto).
    pub(super) const fn get_mut(&mut self) -> &mut Lazy {
        self.lock.get_mut()
    }

    /// Toma a trava do objeto. Ao soltá-la, a guarda limpa a lista se algum
    /// espaço morreu nesse meio-tempo.
    #[track_caller]
    pub(super) fn lock(&self) -> LazyGuard<'_> {
        LazyGuard {
            guard: self.lock.lock(),
            _settle: Settle(self),
        }
    }

    /// Tira da lista o espaço `id`, que está morrendo. Nunca espera.
    pub(super) fn unlist_dead(&self, id: u64) {
        if let Some(mut lazy) = self.lock.try_lock() {
            lazy.unlist(id, u64::MAX);
        } else {
            // Troca, e não só grava: quem limpar vê a morte de todos os que
            // avisaram, não só a do último.
            self.dead.swap(true, Ordering::Release);
        }
        self.settle();
    }

    /// Limpa a lista se houver aviso e a trava estiver livre. Quem avisa
    /// grava o aviso e olha a trava; quem segura solta a trava e olha o
    /// aviso. A barreira entre os dois passos, dos dois lados, garante que
    /// ao menos um vê o que o outro gravou.
    fn settle(&self) {
        loop {
            fence(Ordering::SeqCst);
            if !self.dead.load(Ordering::Relaxed) {
                return;
            }
            // Ocupada: quem a segura passa por aqui ao soltá-la.
            let Some(mut lazy) = self.lock.try_lock() else {
                return;
            };
            if self.dead.swap(false, Ordering::Acquire) {
                lazy.sweep();
            }
        }
    }
}

/// Acesso ao [`Lazy`] com a trava do objeto na mão. Os campos morrem nesta
/// ordem: a trava é solta antes da limpeza.
pub(super) struct LazyGuard<'a> {
    guard: SpinGuard<'a, Lazy>,
    _settle: Settle<'a>,
}

impl Deref for LazyGuard<'_> {
    type Target = Lazy;

    fn deref(&self) -> &Lazy {
        &self.guard
    }
}

impl DerefMut for LazyGuard<'_> {
    fn deref_mut(&mut self) -> &mut Lazy {
        &mut self.guard
    }
}

/// Chama [`SharedLazy::settle`] ao morrer.
struct Settle<'a>(&'a SharedLazy);

impl Drop for Settle<'_> {
    fn drop(&mut self) {
        self.0.settle();
    }
}
