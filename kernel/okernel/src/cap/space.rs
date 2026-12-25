//! `CapSpace`: tabela radix de capabilities de um processo (T-203; seção 6.2).
//!
//! Dois níveis de `N` slots ([`CAPSPACE_SLOTS_PER_LEVEL`] = 4096 no kernel):
//! o índice de 24 bits do [`Handle`] se divide em folha (`índice / N`) e
//! posição na folha (`índice % N`). As folhas nascem sob demanda, na ordem
//! dos índices, e cada uma é cobrada da cota do `CapSpace` (`N` slots mais a
//! entrada na raiz) com alocação falível, devolvida quando a tabela morre.
//!
//! Cada slot guarda a capability ([`Cap`]: objeto contado, direitos e badge)
//! e uma geração de 8 bits. Liberar o slot avança a geração, então um handle
//! antigo deixa de resolver ([`Error::InvalidHandle`]) mesmo com o slot
//! reutilizado; o slot que chegaria à geração 255 é aposentado, nunca
//! reutilizado, e assim um par (índice, geração) nunca volta a valer depois
//! de liberado (o `MaxGen` da spec `CapRevoke.tla`). O índice 0 nunca é
//! entregue: o handle 0 é sempre inválido.
//!
//! Os slots livres formam uma lista encadeada por índice: alocar e liberar
//! custam O(1), sem varrer a folha.
//!
//! A árvore de derivação e a revogação fatiada (T-204) ficam em [`cdt`];
//! os elos com slots de outros `CapSpace`s (cópias transferidas por IPC,
//! ADR 0028), em [`xlink`], e as operações que os atravessam, em
//! [`crate::cap::xcdt`]. A destruição de uma tabela, que pode levar outras
//! junto, fica em [`teardown`].

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Debug;
use core::mem::size_of;

use kabi::{Badge, CAPSPACE_SLOTS_PER_LEVEL, Error, Handle, ObjectType, Rights};

use super::object::{Object, default_rights, obj_create, object_bytes};
use super::quota::{Charge, MemoryQuota};
use crate::process::Process;
use crate::sync::SpinLock;
use crate::vm::MemoryObject;

pub mod cdt;
pub mod teardown;
pub mod xlink;
pub use cdt::{MAX_DERIVATION_DEPTH, Revoke, Walk};
pub use teardown::Remains;
pub use xlink::XRef;

/// Fim de lista.
const NIL: u32 = u32::MAX;
/// Geração em que o slot é aposentado.
pub const RETIRED_GENERATION: u8 = u8::MAX;

/// O que um slot referencia. No kernel é sempre [`Object`]; a tabela é
/// genérica só para as provas do Kani usarem um objeto sem destruição em
/// cadeia (a lógica de slots e da árvore não depende do objeto).
pub trait CapObject: Clone + Debug {
    /// Tipo do objeto.
    fn object_type(&self) -> ObjectType;
    /// Verdadeiro se as duas referências apontam para o mesmo objeto.
    fn same(&self, other: &Self) -> bool;
    /// Solta a referência. Se era a última a manter viva uma tabela, devolve
    /// os restos dela em vez de os destruir, para quem chama o fazer num
    /// laço ([`teardown`]).
    fn into_remains(self) -> Option<Box<Remains<Self>>>
    where
        Self: Sized,
    {
        None
    }
}

impl CapObject for Object {
    fn object_type(&self) -> ObjectType {
        Object::object_type(self)
    }

    fn same(&self, other: &Self) -> bool {
        Object::same(self, other)
    }

    fn into_remains(self) -> Option<Box<Remains<Self>>> {
        Object::into_remains(self)
    }
}

/// Uma capability: objeto, direitos e badge.
#[derive(Clone, Debug)]
pub struct Cap<O = Object> {
    /// Objeto referenciado (conta uma referência).
    pub object: O,
    /// Direitos sobre o objeto.
    pub rights: Rights,
    /// Badge entregue ao servidor junto com as mensagens (seção 6.2).
    pub badge: Badge,
}

/// O que `cap_info` revela de uma capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapInfo {
    /// Tipo do objeto.
    pub object_type: ObjectType,
    /// Direitos.
    pub rights: Rights,
    /// Badge (zero se nenhum).
    pub badge: Badge,
}

/// Um slot da tabela: a capability, a geração e os elos da árvore de
/// derivação, todos por índice (`NIL` = nenhum).
#[derive(Debug)]
struct Slot<O> {
    cap: Option<Cap<O>>,
    generation: u8,
    /// Pai na árvore de derivação (`NIL`: raiz, de `obj_create`/`insert`).
    parent: u32,
    first_child: u32,
    /// Próximo irmão; num slot livre, o próximo da lista livre.
    next: u32,
    prev: u32,
    /// Marcador (ADR 0028): capability apagada que ainda tem descendentes
    /// remotos; sem `cap`, mas ocupa o slot e segue na árvore.
    tomb: bool,
}

impl<O> Slot<O> {
    const fn empty() -> Self {
        Self {
            cap: None,
            generation: 0,
            parent: NIL,
            first_child: NIL,
            next: NIL,
            prev: NIL,
            tomb: false,
        }
    }
}

/// Tabela de capabilities com `N` slots por nível.
#[derive(Debug)]
pub struct CapSpace<const N: usize = CAPSPACE_SLOTS_PER_LEVEL, O: CapObject = Object> {
    /// Cobrança do objeto mais as folhas.
    charge: Charge,
    leaves: Vec<Box<[Slot<O>]>>,
    /// Primeiro índice nunca usado.
    fresh: u32,
    /// Topo da lista de slots livres.
    free: u32,
    live: u32,
    /// Slot cuja revogação está em andamento.
    revoking: Option<u32>,
    /// Elos remotos, por índice de slot crescente (ADR 0028).
    xlinks: Vec<xlink::XLinks<N, O>>,
    /// O processo que esta tabela representa (ADR 0035, item 1): threads
    /// vivas, registro e evento de morte.
    process: Process,
    /// Nó da lista de destruição, até a tabela morrer ([`teardown`]).
    remains: Option<Box<Remains<O>>>,
}

impl<const N: usize, O: CapObject> CapSpace<N, O> {
    /// Slots ao todo: `N` folhas de `N` slots, cabendo nos 24 bits do handle.
    #[allow(
        clippy::cast_possible_truncation,
        reason = "o assert limita N * N a 2^24"
    )]
    pub const CAPACITY: u32 = {
        assert!(N >= 2 && N * N <= Handle::MAX_INDEX as usize + 1);
        (N * N) as u32
    };
    /// Bytes cobrados pela tabela vazia: o objeto mais o nó de destruição.
    const OBJECT_BYTES: u64 = object_bytes::<SpinLock<Self>>() + size_of::<Remains<O>>() as u64;
    /// Bytes cobrados por folha: os slots mais a entrada na raiz.
    pub const LEAF_BYTES: u64 = (N * size_of::<Slot<O>>() + size_of::<Box<[Slot<O>]>>()) as u64;

    /// Tabela vazia, cobrando de `quota` o tamanho do objeto.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem bytes na cota.
    pub fn new(quota: &Arc<MemoryQuota>) -> Result<Self, Error> {
        Ok(Self {
            charge: quota.charge(Self::OBJECT_BYTES)?,
            leaves: Vec::new(),
            fresh: 1,
            free: NIL,
            live: 0,
            revoking: None,
            xlinks: Vec::new(),
            process: Process::default(),
            remains: Some(Box::new(Remains::empty())),
        })
    }

    /// O processo desta tabela (ADR 0035, item 1).
    #[must_use]
    pub const fn process(&self) -> &Process {
        &self.process
    }

    /// O processo desta tabela, para mudar (com a trava da tabela).
    pub const fn process_mut(&mut self) -> &mut Process {
        &mut self.process
    }

    /// O handle da primeira capability viva a partir do índice `*cursor`
    /// (fora o alvo de uma revogação em andamento), avançando o cursor para
    /// depois dela: o encerramento do processo esvazia a tabela assim, um
    /// slot por vez e sem a trava entre um e outro.
    pub fn next_live(&self, cursor: &mut u32) -> Option<Handle> {
        let start = (*cursor).max(1);
        for index in start..self.fresh {
            if self.slot(index).cap.is_some() && self.revoking != Some(index) {
                *cursor = index + 1;
                return Some(self.handle(index));
            }
        }
        *cursor = self.fresh;
        None
    }

    /// Capabilities vivas.
    #[must_use]
    pub const fn len(&self) -> u32 {
        self.live
    }

    /// Verdadeiro sem capabilities.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Bytes cobrados da cota: objeto mais folhas.
    #[must_use]
    pub const fn charged(&self) -> u64 {
        self.charge.bytes()
    }

    fn slot(&self, index: u32) -> &Slot<O> {
        &self.leaves[index as usize / N][index as usize % N]
    }

    fn slot_mut(&mut self, index: u32) -> &mut Slot<O> {
        &mut self.leaves[index as usize / N][index as usize % N]
    }

    /// Índice do slot de `h`, se ele estiver ocupado na mesma geração.
    fn index_of(&self, h: Handle) -> Result<u32, Error> {
        let index = h.index();
        if index == 0 || index >= self.fresh {
            return Err(Error::InvalidHandle);
        }
        let slot = self.slot(index);
        if slot.cap.is_none() || slot.generation != h.generation() {
            return Err(Error::InvalidHandle);
        }
        Ok(index)
    }

    fn handle(&self, index: u32) -> Handle {
        Handle::new(index, self.slot(index).generation).unwrap_or(Handle::from_raw(0))
    }

    /// Acrescenta uma folha, cobrando-a da cota; falha sem mudar nada.
    fn grow(&mut self) -> Result<(), Error> {
        self.charge.grow(Self::LEAF_BYTES)?;
        let mut leaf = Vec::new();
        if leaf.try_reserve_exact(N).is_err() || self.leaves.try_reserve_exact(1).is_err() {
            self.charge.shrink(Self::LEAF_BYTES);
            return Err(Error::QuotaExceeded);
        }
        leaf.resize_with(N, Slot::empty);
        self.leaves.push(leaf.into_boxed_slice());
        Ok(())
    }

    /// Reserva um slot livre (sem capability ainda).
    fn alloc_slot(&mut self) -> Result<u32, Error> {
        if self.free != NIL {
            let index = self.free;
            self.free = self.slot(index).next;
            return Ok(index);
        }
        if self.fresh >= Self::CAPACITY {
            return Err(Error::QuotaExceeded);
        }
        if self.fresh as usize >= self.leaves.len() * N {
            self.grow()?;
        }
        self.fresh += 1;
        Ok(self.fresh - 1)
    }

    /// Ocupa um slot com `cap`, sem pai e sem filhos, e devolve o handle.
    fn occupy(&mut self, index: u32, cap: Cap<O>) -> Handle {
        let slot = self.slot_mut(index);
        *slot = Slot {
            cap: Some(cap),
            generation: slot.generation,
            ..Slot::empty()
        };
        self.live += 1;
        self.handle(index)
    }

    /// Esvazia o slot (já fora da árvore), avança a geração e o devolve à
    /// lista livre (ou o aposenta). Devolve a capability que estava nele
    /// (nenhuma num marcador).
    fn release(&mut self, index: u32) -> Option<Cap<O>> {
        let free = self.free;
        let slot = self.slot_mut(index);
        let tomb = core::mem::take(&mut slot.tomb);
        let cap = slot.cap.take();
        if cap.is_none() && !tomb {
            return None;
        }
        let generation = slot.generation + 1;
        let retired = generation == RETIRED_GENERATION;
        *slot = Slot {
            generation,
            next: if retired { NIL } else { free },
            ..Slot::empty()
        };
        if !retired {
            self.free = index;
        }
        if cap.is_some() {
            self.live -= 1;
        }
        cap
    }

    /// Guarda uma capability sem pai (a de `obj_create` ou uma inicial).
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] se a tabela estiver cheia ou a cota não
    /// cobrir uma folha nova.
    pub fn insert(&mut self, cap: Cap<O>) -> Result<Handle, Error> {
        let index = self.alloc_slot()?;
        Ok(self.occupy(index, cap))
    }

    /// A capability de `h`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`] se `h` não aponta para um slot ocupado na
    /// mesma geração.
    pub fn get(&self, h: Handle) -> Result<&Cap<O>, Error> {
        let index = self.index_of(h)?;
        self.slot(index).cap.as_ref().ok_or(Error::InvalidHandle)
    }

    /// `cap_info`: tipo, direitos e badge.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`] como em [`get`](Self::get).
    pub fn info(&self, h: Handle) -> Result<CapInfo, Error> {
        let cap = self.get(h)?;
        Ok(CapInfo {
            object_type: cap.object.object_type(),
            rights: cap.rights,
            badge: cap.badge,
        })
    }

    /// `cap_mint`: cópia de `src`, filha dela na árvore de derivação, com os
    /// direitos de `src` reduzidos por `mask` e, opcionalmente, um badge.
    ///
    /// Os direitos da cópia são `src.rights.derive(mask)`, sempre contidos
    /// nos de `src`. Só uma capability sem badge (badge 0) recebe badge:
    /// trocar o badge de outra forjaria a identidade que o servidor vê.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`] para `src` inválido; [`Error::Busy`] se `src`
    /// estiver numa subárvore em revogação; [`Error::InvalidArgument`] além
    /// de [`MAX_DERIVATION_DEPTH`]; [`Error::AccessDenied`] para badge sobre
    /// capability que já tem um; [`Error::QuotaExceeded`] sem slot.
    pub fn mint(
        &mut self,
        src: Handle,
        mask: Rights,
        badge: Option<Badge>,
    ) -> Result<Handle, Error> {
        let src = self.index_of(src)?;
        self.check_mint_parent(src)?;
        let parent = self.slot(src).cap.as_ref().ok_or(Error::InvalidHandle)?;
        let badge = match badge {
            Some(_) if parent.badge != 0 => return Err(Error::AccessDenied),
            Some(b) => b,
            None => parent.badge,
        };
        // O slot vem antes da cópia: falhar não cria nem destrói referência.
        let index = self.alloc_slot()?;
        let parent = self.slot(src).cap.as_ref().ok_or(Error::InvalidHandle)?;
        let cap = Cap {
            object: parent.object.clone(),
            rights: parent.rights.derive(mask),
            badge,
        };
        let h = self.occupy(index, cap);
        self.link_child(src, index);
        Ok(h)
    }

    /// `cap_delete`: libera o slot de `h` e devolve a capability, para quem
    /// chama destruí-la (e talvez o objeto) depois de soltar a trava. Os
    /// filhos sobem para o avô (ou viram raízes); os direitos deles seguem
    /// contidos nos do novo pai, por transitividade.
    ///
    /// Só para capabilities sem elos remotos; as outras passam por
    /// [`crate::cap::xcdt::delete`].
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`] como em [`get`](Self::get); [`Error::Busy`]
    /// se `h` for o alvo de uma revogação em andamento ou tiver elos
    /// remotos.
    pub fn delete(&mut self, h: Handle) -> Result<Cap<O>, Error> {
        let index = self.index_of(h)?;
        if self.revoking == Some(index) || self.has_xlinks(index) {
            return Err(Error::Busy);
        }
        self.unlink_lifting_children(index);
        self.release(index).ok_or(Error::InvalidHandle)
    }
}

/// Direitos de um `MemoryObject` de páginas grandes: os de sempre sem
/// `EXEC`, que ele nunca aceita (ADR 0082, item 4).
fn large_rights() -> Rights {
    default_rights(ObjectType::MemoryObject)
        .intersection(Rights::READ | Rights::WRITE | Rights::MAP)
}

impl<const N: usize> CapSpace<N, Object> {
    /// `obj_create` pela capability `quota` desta tabela: cria o objeto e
    /// guarda a capability dele, com os direitos de [`default_rights`].
    ///
    /// Exige `CREATE` na cota, e também `SPLIT` para criar uma cota filha.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`], [`Error::WrongType`] se `quota` não for uma
    /// cota, [`Error::AccessDenied`] sem os direitos e os erros de
    /// [`obj_create`].
    pub fn obj_create(
        &mut self,
        quota: Handle,
        ty: ObjectType,
        args: u64,
    ) -> Result<Handle, Error> {
        self.obj_create_with(quota, ty, args, 0)
    }

    /// Como [`obj_create`](Self::obj_create), com as `flags` de `r10`: só
    /// `MemoryObject` aceita uma, [`kabi::mem::LAZY`] (ADR 0038, item 1),
    /// e o criador recebe também `EVICT`.
    ///
    /// # Errors
    ///
    /// Os de `obj_create`; [`Error::InvalidArgument`] para flags fora do
    /// domínio.
    pub fn obj_create_with(
        &mut self,
        quota: Handle,
        ty: ObjectType,
        args: u64,
        flags: u64,
    ) -> Result<Handle, Error> {
        let lazy = match (ty, flags) {
            (_, 0) => false,
            (ObjectType::MemoryObject, kabi::mem::LAZY) => true,
            _ => return Err(Error::InvalidArgument),
        };
        let cap = self.get(quota)?;
        let q = Arc::clone(cap.object.as_quota()?);
        let needed = if ty == ObjectType::MemoryQuota {
            Rights::CREATE | Rights::SPLIT
        } else {
            Rights::CREATE
        };
        if !cap.rights.contains(needed) {
            return Err(Error::AccessDenied);
        }
        let (object, rights) = if lazy {
            let object = super::object::new_memory_object(&q, args, true)?;
            (object, default_rights(ty) | Rights::EVICT)
        } else if ty == ObjectType::DmaDomain && q.is_device() {
            // `dma_attach` (`BIND`) só para quem tem a cota de dispositivo:
            // o `devmgr` (ADR 0044, item 3). O driver recebe só `MAP`.
            (obj_create(&q, ty, args)?, default_rights(ty) | Rights::BIND)
        } else if ty == ObjectType::MemoryObject && q.is_pages() {
            (obj_create(&q, ty, args)?, large_rights())
        } else {
            (obj_create(&q, ty, args)?, default_rights(ty))
        };
        self.insert(Cap {
            object,
            rights,
            badge: 0,
        })
    }
}

impl CapSpace {
    /// A cota de `quota` se for a de páginas grandes, com `CREATE`
    /// conferido: a syscall cria o objeto dela em fatias, sem esta tabela
    /// trancada, e o guarda com [`insert_large`](Self::insert_large).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`], [`Error::WrongType`] se não for uma cota e
    /// [`Error::AccessDenied`] sem `CREATE`.
    pub fn pages_quota(&self, quota: Handle) -> Result<Option<Arc<MemoryQuota>>, Error> {
        let cap = self.get(quota)?;
        let q = cap.object.as_quota()?;
        if !q.is_pages() {
            return Ok(None);
        }
        if !cap.rights.contains(Rights::CREATE) {
            return Err(Error::AccessDenied);
        }
        Ok(Some(Arc::clone(q)))
    }

    /// Guarda o objeto de páginas grandes `memory`, já zerado.
    ///
    /// # Errors
    ///
    /// Os de [`insert`](Self::insert).
    pub fn insert_large(&mut self, memory: Arc<MemoryObject>) -> Result<Handle, Error> {
        self.insert(Cap {
            object: Object::MemoryObject(memory),
            rights: large_rights(),
            badge: 0,
        })
    }

    /// `obj_create(quota, MemoryObject, bytes, mem::DEVICE, base)` (ADR
    /// 0043, item 3; T-402): objeto de MMIO sobre `[base, base + bytes)`.
    /// A cota tem de ser a de dispositivo; o objeto nasce sem `EXEC`.
    ///
    /// # Errors
    ///
    /// Os de `obj_create` e os de [`MemoryObject::new_device`].
    pub fn obj_create_device(
        &mut self,
        quota: Handle,
        base: u64,
        bytes: u64,
    ) -> Result<Handle, Error> {
        let cap = self.get(quota)?;
        let q = Arc::clone(cap.object.as_quota()?);
        if !cap.rights.contains(Rights::CREATE) {
            return Err(Error::AccessDenied);
        }
        let object = super::object::new_device_memory(&q, base, bytes)?;
        let rights = default_rights(ObjectType::MemoryObject)
            .intersection(Rights::READ | Rights::WRITE | Rights::MAP);
        self.insert(Cap {
            object,
            rights,
            badge: 0,
        })
    }

    /// `obj_create(quota, Interrupt)` (ADR 0042, item 4; T-404): um vetor
    /// de MSI ou MSI-X, só com a cota de dispositivo. Devolve o handle e o
    /// endereço e o dado que o dispositivo escreve para disparar o vetor.
    /// `source` é o BDF que vai disparar (ADR 0044, item 6).
    ///
    /// # Errors
    ///
    /// [`Error::AccessDenied`] sem `CREATE` ou com cota comum; os de
    /// [`Platform::msi`](crate::platform::Platform::msi).
    pub fn obj_create_msi(
        &mut self,
        quota: Handle,
        source: Option<u16>,
    ) -> Result<(Handle, u64, u64), Error> {
        let cap = self.get(quota)?;
        let q = Arc::clone(cap.object.as_quota()?);
        if !cap.rights.contains(Rights::CREATE) {
            return Err(Error::AccessDenied);
        }
        q.require_device()?;
        let platform = crate::platform::get().ok_or(Error::NotSupported)?;
        let (irq, address, data) = platform.msi(&q, source)?;
        let h = self.insert(Cap {
            object: super::Object::Interrupt(irq),
            rights: default_rights(ObjectType::Interrupt),
            badge: 0,
        })?;
        Ok((h, address, data))
    }
}

impl CapSpace {
    /// `obj_create(quota, Interrupt, 0, 0, irq::ISA | n)` (ADR 0049, item
    /// 5): a IRQ ISA `irq`, só com a cota de dispositivo.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para a IRQ 0 e a 2; [`Error::AccessDenied`]
    /// sem `CREATE` ou com cota comum; os de
    /// [`Platform::isa_irq`](crate::platform::Platform::isa_irq).
    pub fn obj_create_isa(&mut self, quota: Handle, irq: u8) -> Result<Handle, Error> {
        if irq == 0 || irq == 2 || irq > 15 {
            return Err(Error::InvalidArgument);
        }
        let cap = self.get(quota)?;
        let q = Arc::clone(cap.object.as_quota()?);
        if !cap.rights.contains(Rights::CREATE) {
            return Err(Error::AccessDenied);
        }
        q.require_device()?;
        let platform = crate::platform::get().ok_or(Error::NotSupported)?;
        let object = super::Object::Interrupt(platform.isa_irq(&q, irq)?);
        self.insert(Cap {
            object,
            rights: default_rights(ObjectType::Interrupt),
            badge: 0,
        })
    }

    /// `obj_create(quota, IoPortRange, base, count)` (ADR 0049, item 1):
    /// só com a cota de dispositivo; nasce com `READ | WRITE`.
    ///
    /// # Errors
    ///
    /// [`Error::AccessDenied`] sem `CREATE` ou com cota comum; os de
    /// [`IoPortRange::new`](crate::ioport::IoPortRange::new).
    pub fn obj_create_io(&mut self, quota: Handle, base: u64, count: u64) -> Result<Handle, Error> {
        let cap = self.get(quota)?;
        let q = Arc::clone(cap.object.as_quota()?);
        if !cap.rights.contains(Rights::CREATE) {
            return Err(Error::AccessDenied);
        }
        q.require_device()?;
        let range = crate::ioport::IoPortRange::new(&q, base, count)?;
        self.insert(Cap {
            object: super::Object::IoPortRange(Arc::new(range)),
            rights: default_rights(ObjectType::IoPortRange),
            badge: 0,
        })
    }
}

#[cfg(kani)]
mod proofs;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cdt;
