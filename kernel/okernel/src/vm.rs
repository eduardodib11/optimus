//! Memória virtual de usuário: `MemoryObject`, `AddressSpace` e
//! `vm_map`/`vm_unmap`/`vm_protect` (T-205; SDD v1.0, seções 6.1 e 6.4).
//!
//! Um [`MemoryObject`] é um conjunto de frames zerados do buddy, cobrados da
//! cota (bytes das páginas mais a lista de frames). Um [`AddressSpace`] é
//! um PML4 próprio cuja metade alta é cópia da do kernel (as tabelas abaixo
//! dela são compartilhadas) e cuja metade baixa só recebe páginas de
//! usuário em `[USER_START, USER_END)`. Cada tabela de página e cada região
//! mapeada é cobrada da cota do espaço; as regiões guardam uma referência ao
//! objeto, que só morre (devolvendo os frames) depois de desmapeado.
//!
//! Um objeto `LAZY` (ADR 0038, item 1) nasce sem frames, cobrado só pelos
//! metadados; `mem_op` compromete as páginas sob demanda, debitando a cota
//! do dono, e as publica nos espaços em que o objeto está mapeado (o
//! objeto guarda a lista deles).
//!
//! Um objeto de páginas grandes (ADR 0082; T-811) é feito de blocos de
//! 2 MiB da reserva do boot, cobrados da classe de cota deles, e nasce por
//! um [`LargeDraft`], que o zera em fatias. Ele só se mapeia em folhas de
//! 2 MiB (T-812): endereço, deslocamento e tamanho são múltiplos de 2 MiB,
//! também ao cortar a região em `vm_unmap` e `vm_protect`, e nunca com
//! `EXEC`.
//!
//! W^X vale sempre: nenhuma página é gravável e executável ao mesmo tempo.
//! As permissões de uma região nunca passam das que a capability do objeto
//! dava no `vm_map` (o máximo guardado na região, conferido no
//! `vm_protect`).

#![forbid(unsafe_code)]

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::mem::size_of;
use core::sync::atomic::{AtomicU64, Ordering};

use kabi::vm::{ALL_FLAGS, EXEC, PAGE_SIZE, RAW, WRITE};
use kabi::{Error, Rights};

use crate::cap::object::object_bytes;
use crate::cap::{Charge, MemoryQuota};
use crate::mm::PhysAddr;
use crate::mm::paging::{Flags, PageSize};
use crate::mm::reserve::{BLOCK_BYTES, BLOCK_PAGES};
use crate::platform::Platform;

mod aspace;
mod lazy;
pub use aspace::{AddressSpace, SharedAddressSpace, unmap_from, vm_map, vm_protect, vm_unmap};
use lazy::{COMMITTED, Lazy, PRESENT, SharedLazy};

/// Permissões de uma página de usuário além da leitura.
#[expect(
    clippy::struct_excessive_bools,
    reason = "um bit de folha por campo, como nas flags da tabela"
)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Perms {
    /// Gravável.
    pub write: bool,
    /// Executável.
    pub exec: bool,
    /// Visão crua de um objeto `LAZY` (mostra as páginas ocultas).
    pub raw: bool,
    /// Sem cache: posto pelo kernel nas regiões de objetos de MMIO
    /// (T-402), nunca vem das flags de quem chama.
    pub uncached: bool,
}

impl Perms {
    /// Lê as flags de `vm_map`/`vm_protect` ([`kabi::vm`]).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para bits desconhecidos, W e X juntos ou
    /// `RAW` com X.
    pub const fn from_flags(flags: u64) -> Result<Self, Error> {
        if flags & !ALL_FLAGS != 0
            || flags & (WRITE | EXEC) == WRITE | EXEC
            || flags & (RAW | EXEC) == RAW | EXEC
        {
            return Err(Error::InvalidArgument);
        }
        Ok(Self {
            write: flags & WRITE != 0,
            exec: flags & EXEC != 0,
            raw: flags & RAW != 0,
            uncached: false,
        })
    }

    /// Direitos que a capability do objeto precisa ter para mapear assim.
    #[must_use]
    pub const fn rights(self) -> Rights {
        let mut bits = Rights::MAP.bits() | Rights::READ.bits();
        if self.write {
            bits |= Rights::WRITE.bits();
        }
        if self.exec {
            bits |= Rights::EXEC.bits();
        }
        if self.raw {
            bits |= Rights::EVICT.bits();
        }
        match Rights::from_bits(bits) {
            Some(r) => r,
            None => Rights::NONE,
        }
    }

    /// O máximo que `rights` permite.
    #[must_use]
    pub const fn allowed_by(rights: Rights) -> Self {
        Self {
            write: rights.contains(Rights::WRITE),
            exec: rights.contains(Rights::EXEC),
            raw: rights.contains(Rights::EVICT),
            uncached: false,
        }
    }

    /// Verdadeiro se `self` não passa de `max`.
    #[must_use]
    pub const fn within(self, max: Self) -> bool {
        (!self.write || max.write) && (!self.exec || max.exec) && (!self.raw || max.raw)
    }

    /// Flags da folha de usuário com estas permissões.
    #[must_use]
    pub const fn page_flags(self) -> Flags {
        Flags {
            write: self.write,
            exec: self.exec,
            user: true,
            uncached: self.uncached,
            ..Flags::READ
        }
    }
}

/// Frames comprometidos de objetos `LAZY`, em todo o sistema (`sys_info`
/// de memória, ADR 0038, item 5).
static LAZY_COMMITTED: AtomicU64 = AtomicU64::new(0);

/// Frames comprometidos de objetos `LAZY` vivos.
#[must_use]
pub fn lazy_committed() -> u64 {
    LAZY_COMMITTED.load(Ordering::Relaxed)
}

enum Store {
    /// Todas as páginas presentes desde a criação.
    Eager {
        charge: Charge,
        frames: Vec<PhysAddr>,
    },
    /// Comprometido sob demanda (`mem_op`).
    Lazy(SharedLazy),
    /// Blocos de 2 MiB da reserva (ADR 0082), todos presentes.
    Large {
        charge: Charge,
        blocks: Vec<PhysAddr>,
    },
    /// Faixa física de MMIO (`mem::DEVICE`; T-402): contígua, sem cache,
    /// fora da RAM; nenhum frame é do objeto.
    Device { charge: Charge, base: PhysAddr },
    /// A imagem do bootfs onde o optboot a deixou (ADR 0096): contígua, em
    /// RAM que nunca foi do alocador; nenhum frame é do objeto.
    BootImage { charge: Charge, base: PhysAddr },
}

/// Conjunto de páginas físicas: zeradas e todas presentes desde a criação
/// ou, com `LAZY`, comprometidas sob demanda por `mem_op`.
pub struct MemoryObject {
    pages: u64,
    store: Store,
    platform: &'static dyn Platform,
}

impl fmt::Debug for MemoryObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemoryObject({} páginas)", self.pages)
    }
}

/// Páginas de `bytes` (múltiplo de 4 KiB, não zero) e o custo delas com
/// `per_page` bytes cada mais o objeto.
fn sized(bytes: u64, per_page: u64) -> Result<(u64, usize, u64), Error> {
    if bytes == 0 || !bytes.is_multiple_of(PAGE_SIZE) {
        return Err(Error::InvalidArgument);
    }
    let pages = bytes / PAGE_SIZE;
    let cost = pages
        .checked_mul(per_page)
        .and_then(|b| b.checked_add(object_bytes::<MemoryObject>()))
        .ok_or(Error::InvalidArgument)?;
    let count = usize::try_from(pages).map_err(|_| Error::InvalidArgument)?;
    Ok((pages, count, cost))
}

impl MemoryObject {
    /// Objeto de `bytes` (múltiplo de 4 KiB, não zero) com frames zerados,
    /// cobrado de `quota`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para tamanho inválido;
    /// [`Error::QuotaExceeded`] sem cota ou sem frames livres.
    pub fn new(
        quota: &Arc<MemoryQuota>,
        bytes: u64,
        platform: &'static dyn Platform,
    ) -> Result<Self, Error> {
        let (pages, count, cost) = sized(bytes, PAGE_SIZE + size_of::<PhysAddr>() as u64)?;
        let charge = quota.charge(cost)?;
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(count)
            .map_err(|_| Error::QuotaExceeded)?;
        let mut object = Self {
            pages,
            store: Store::Eager { charge, frames },
            platform,
        };
        for _ in 0..count {
            // Se faltar frame, o `Drop` devolve os que já vieram.
            let frame = platform.alloc_frame().ok_or(Error::QuotaExceeded)?;
            if let Store::Eager { frames, .. } = &mut object.store {
                frames.push(frame);
            }
        }
        Ok(object)
    }

    /// Objeto `LAZY` de `bytes` (ADR 0038, item 1): todas as páginas
    /// ausentes, cobrado de `quota` só pelos metadados; cada `COMMIT`
    /// debita uma página da mesma cota (a do dono).
    ///
    /// # Errors
    ///
    /// Os de [`new`](Self::new).
    pub fn new_lazy(
        quota: &Arc<MemoryQuota>,
        bytes: u64,
        platform: &'static dyn Platform,
    ) -> Result<Self, Error> {
        let (pages, count, cost) = sized(bytes, size_of::<u64>() as u64)?;
        let charge = quota.charge(cost)?;
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(count)
            .map_err(|_| Error::QuotaExceeded)?;
        slots.resize(count, 0);
        Ok(Self {
            pages,
            store: Store::Lazy(SharedLazy::new(charge, slots)),
            platform,
        })
    }

    /// Objeto de MMIO com `bytes` a partir de `base` (`mem::DEVICE`; ADR
    /// 0043, item 3; T-402), cobrado de `quota` só pelos metadados.
    ///
    /// # Errors
    ///
    /// [`Error::AccessDenied`] se `quota` não for a de dispositivo
    /// ([`Error::WrongType`] se for a de páginas grandes);
    /// [`Error::InvalidArgument`] para tamanho ou base desalinhados, ou
    /// faixa que a plataforma recusa (RAM, kernel, janela de MSI);
    /// [`Error::QuotaExceeded`] sem cota.
    pub fn new_device(
        quota: &Arc<MemoryQuota>,
        base: u64,
        bytes: u64,
        platform: &'static dyn Platform,
    ) -> Result<Self, Error> {
        quota.require_device()?;
        let (pages, _, cost) = sized(bytes, 0)?;
        if !base.is_multiple_of(PAGE_SIZE) || !platform.device_range_ok(base, bytes) {
            return Err(Error::InvalidArgument);
        }
        let charge = quota.charge(cost)?;
        Ok(Self {
            pages,
            store: Store::Device {
                charge,
                base: PhysAddr(base),
            },
            platform,
        })
    }

    /// Objeto só de leitura sobre a imagem do bootfs, `bytes` a partir de
    /// `base`, cobrado de `quota` só pelos metadados (ADR 0096). Só o boot o
    /// cria: quem chama garante que a faixa inteira é a do bootfs, que não
    /// volta ao alocador e não tem nada além da imagem e de zeros.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para tamanho ou base desalinhados;
    /// [`Error::QuotaExceeded`] sem cota.
    pub fn new_boot_image(
        quota: &Arc<MemoryQuota>,
        base: PhysAddr,
        bytes: u64,
        platform: &'static dyn Platform,
    ) -> Result<Self, Error> {
        let (pages, _, cost) = sized(bytes, 0)?;
        if !base.0.is_multiple_of(PAGE_SIZE) {
            return Err(Error::InvalidArgument);
        }
        let charge = quota.charge(cost)?;
        Ok(Self {
            pages,
            store: Store::BootImage { charge, base },
            platform,
        })
    }

    /// Objeto de `bytes` (múltiplo de 2 MiB, não zero) em blocos da reserva
    /// (ADR 0082), cobrado de `quota` só pelos blocos: os metadados são da
    /// folga do kernel no heap. O objeto só existe depois de zerado; quem
    /// chama avança o rascunho em fatias.
    ///
    /// # Errors
    ///
    /// [`Error::WrongType`] se `quota` não for a de páginas grandes;
    /// [`Error::InvalidArgument`] para tamanho inválido;
    /// [`Error::QuotaExceeded`] sem cota.
    pub fn new_large(
        quota: &Arc<MemoryQuota>,
        bytes: u64,
        platform: &'static dyn Platform,
    ) -> Result<LargeDraft, Error> {
        let charge = quota.charge_pages(bytes)?;
        let count = usize::try_from(bytes / BLOCK_BYTES).map_err(|_| Error::InvalidArgument)?;
        let mut blocks = Vec::new();
        blocks
            .try_reserve_exact(count)
            .map_err(|_| Error::QuotaExceeded)?;
        Ok(LargeDraft {
            object: Self {
                pages: bytes / PAGE_SIZE,
                store: Store::Large { charge, blocks },
                platform,
            },
            zeroed: 0,
        })
    }

    /// Verdadeiro para objeto de páginas de 2 MiB.
    #[must_use]
    pub const fn is_large(&self) -> bool {
        matches!(self.store, Store::Large { .. })
    }

    /// Tamanho das folhas que o mapeiam.
    #[must_use]
    pub const fn page_size(&self) -> PageSize {
        if self.is_large() {
            PageSize::Size2M
        } else {
            PageSize::Size4K
        }
    }

    /// Verdadeiro para objeto de MMIO: mapeado sem cache e sem `mem_op`.
    #[must_use]
    pub const fn is_device(&self) -> bool {
        matches!(self.store, Store::Device { .. })
    }

    /// Verdadeiro para a imagem do bootfs: só mapeada para leitura, seja
    /// qual for a capability.
    #[must_use]
    pub const fn is_boot_image(&self) -> bool {
        matches!(self.store, Store::BootImage { .. })
    }

    /// Verdadeiro para objeto `LAZY`.
    #[must_use]
    pub const fn is_lazy(&self) -> bool {
        matches!(self.store, Store::Lazy(_))
    }

    /// Páginas do objeto.
    #[must_use]
    pub const fn pages(&self) -> u64 {
        self.pages
    }

    /// Frame da página `page`, se presente. Num objeto `LAZY` toma a trava
    /// do objeto: nunca com a de um `AddressSpace` na mão.
    #[must_use]
    pub fn frame(&self, page: u64) -> Option<PhysAddr> {
        match &self.store {
            Store::Eager { frames, .. } => frames.get(usize::try_from(page).ok()?).copied(),
            Store::Lazy(lazy) => lazy.lock().present(page),
            Store::Large { blocks, .. } => large_frame(blocks, page),
            Store::Device { base, .. } | Store::BootImage { base, .. } => {
                (page < self.pages).then(|| PhysAddr(base.0 + page * PAGE_SIZE))
            }
        }
    }

    /// Bytes cobrados da cota.
    #[must_use]
    pub fn charged(&self) -> u64 {
        match &self.store {
            Store::Eager { charge, .. }
            | Store::Large { charge, .. }
            | Store::Device { charge, .. }
            | Store::BootImage { charge, .. } => charge.bytes(),
            Store::Lazy(lazy) => lazy.lock().charge.bytes(),
        }
    }

    /// Mapeia `len` bytes do objeto, do byte `offset`, em `start` de
    /// `space` (ver [`AddressSpace::map`]). Num objeto `LAZY` só as páginas
    /// presentes entram já; o espaço passa para a lista do objeto, que
    /// publica nele as páginas que vierem depois.
    ///
    /// # Errors
    ///
    /// Os de [`AddressSpace::map`].
    pub fn map_into(
        self: &Arc<Self>,
        space: &Arc<SharedAddressSpace>,
        start: u64,
        offset: u64,
        len: u64,
        perms: Perms,
        max: Perms,
    ) -> Result<(), Error> {
        let Store::Lazy(lazy) = &self.store else {
            return space.lock().map(start, self, offset, len, perms, max);
        };
        let mut l = lazy.lock();
        l.reserve_space()?;
        let lookup = |page| l.visible(page, perms.raw);
        let mapped = {
            let mut s = space.lock();
            s.map_with(start, self, offset, len, perms, max, &lookup)
                .map(|()| (s.id(), s.lazy_maps()))
        };
        match mapped {
            Ok((id, maps)) => l.list(space, id, maps),
            Err(_) => l.release_spare(),
        }
        mapped.map(drop)
    }

    /// Tira o espaço `id` da lista do objeto, se ele não o mapeou de novo
    /// depois de `maps`. Nunca com a trava de um `AddressSpace` na mão.
    fn unlist(&self, id: u64, maps: u64) {
        if let Store::Lazy(lazy) = &self.store {
            lazy.lock().unlist(id, maps);
        }
    }

    /// Tira da lista do objeto o espaço `id`, que está morrendo. Vale com
    /// qualquer trava na mão.
    fn unlist_dead(&self, id: u64) {
        if let Store::Lazy(lazy) = &self.store {
            lazy.unlist_dead(id);
        }
    }

    /// `COMMIT` das páginas `[first, first + count)` (já conferidas):
    /// ausente → oculta, zerada, debitando a cota do dono; com `publish`,
    /// a página fica presente e entra nos mapeamentos. Num objeto sem
    /// `LAZY`, nada muda. Idempotente por página: num erro, as anteriores
    /// ficam comprometidas.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota no dono, sem frame livre ou sem
    /// frame para as tabelas de um mapeamento.
    pub fn commit(&self, first: u64, count: u64, publish: bool) -> Result<(), Error> {
        let Store::Lazy(lazy) = &self.store else {
            return Ok(());
        };
        let mut l = lazy.lock();
        for page in first..first + count {
            let i = usize::try_from(page).map_err(|_| Error::InvalidArgument)?;
            if l.slots[i] & COMMITTED == 0 {
                l.charge.grow(PAGE_SIZE)?;
                let Some(frame) = self.platform.alloc_frame() else {
                    l.charge.shrink(PAGE_SIZE);
                    return Err(Error::QuotaExceeded);
                };
                l.slots[i] = frame.0 | COMMITTED;
                LAZY_COMMITTED.fetch_add(1, Ordering::Relaxed);
                // Oculta: só as visões `RAW` a mostram.
                for space in l.spaces() {
                    space.lock().install(self, page, frame, true)?;
                }
            }
            if publish {
                self.publish_one(&mut l, i)?;
            }
        }
        Ok(())
    }

    /// `PUBLISH` de `[first, first + count)`: oculta → presente, em todos
    /// os mapeamentos. Página ausente é recusada.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para página ausente;
    /// [`Error::QuotaExceeded`] sem frame para as tabelas.
    pub fn publish(&self, first: u64, count: u64) -> Result<(), Error> {
        let Store::Lazy(lazy) = &self.store else {
            return Ok(());
        };
        let mut l = lazy.lock();
        for page in first..first + count {
            let i = usize::try_from(page).map_err(|_| Error::InvalidArgument)?;
            if l.slots[i] & COMMITTED == 0 {
                return Err(Error::InvalidArgument);
            }
            self.publish_one(&mut l, i)?;
        }
        Ok(())
    }

    /// Marca a página `i` (comprometida) presente e a instala em cada
    /// espaço da lista; repetir só refaz o que faltou. Não há o que
    /// invalidar: a tradução sai de ausente para presente.
    fn publish_one(&self, l: &mut Lazy, i: usize) -> Result<(), Error> {
        l.slots[i] |= PRESENT;
        let frame = PhysAddr(l.slots[i] & !(PAGE_SIZE - 1));
        for space in l.spaces() {
            space.lock().install(self, i as u64, frame, false)?;
        }
        Ok(())
    }

    /// `HIDE` de `[first, first + count)`: presente → oculta. Cada página
    /// sai das visões normais de todo espaço, e só depois do shootdown
    /// (ADR 0031) a próxima é tratada; o frame fica.
    ///
    /// # Errors
    ///
    /// [`Error::NotSupported`] num objeto sem `LAZY`.
    pub fn hide(&self, first: u64, count: u64) -> Result<(), Error> {
        let Store::Lazy(lazy) = &self.store else {
            return Err(Error::NotSupported);
        };
        let mut l = lazy.lock();
        for page in first..first + count {
            Self::hide_one(&mut l, self, page);
        }
        Ok(())
    }

    fn hide_one(l: &mut Lazy, object: &Self, page: u64) {
        let i = usize::try_from(page).unwrap_or(usize::MAX);
        if l.slots.get(i).is_some_and(|s| s & PRESENT != 0) {
            l.slots[i] &= !PRESENT;
            for space in l.spaces() {
                space.lock().remove(object, page, false);
            }
        }
    }

    /// `DECOMMIT` de `[first, first + count)`: a página (presente é
    /// ocultada antes) sai também das visões `RAW`, com shootdown; só então
    /// o frame volta ao alocador e a cota do dono é creditada (ADR 0038,
    /// invariante 1). Página ausente fica como está.
    ///
    /// # Errors
    ///
    /// [`Error::NotSupported`] num objeto sem `LAZY`.
    pub fn decommit(&self, first: u64, count: u64) -> Result<(), Error> {
        let Store::Lazy(lazy) = &self.store else {
            return Err(Error::NotSupported);
        };
        let mut l = lazy.lock();
        for page in first..first + count {
            let i = usize::try_from(page).unwrap_or(usize::MAX);
            let Some(&slot) = l.slots.get(i) else {
                continue;
            };
            if slot & COMMITTED == 0 {
                continue;
            }
            Self::hide_one(&mut l, self, page);
            for space in l.spaces() {
                space.lock().remove(self, page, true);
            }
            l.slots[i] = 0;
            self.platform.free_frame(PhysAddr(slot & !(PAGE_SIZE - 1)));
            l.charge.shrink(PAGE_SIZE);
            LAZY_COMMITTED.fetch_sub(1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// `AGE` de `[first, first + count)` (`count` ≤ 64): o mapa de bits das
    /// páginas presentes usadas (bit de acesso ligado numa visão normal)
    /// desde a última chamada; os bits são limpos, com invalidação.
    ///
    /// # Errors
    ///
    /// [`Error::NotSupported`] num objeto sem `LAZY`.
    pub fn age(&self, first: u64, count: u64) -> Result<u64, Error> {
        let Store::Lazy(lazy) = &self.store else {
            return Err(Error::NotSupported);
        };
        let l = lazy.lock();
        let mut used = 0;
        for (bit, page) in (first..first + count.min(64)).enumerate() {
            let present = usize::try_from(page)
                .ok()
                .and_then(|i| l.slots.get(i))
                .is_some_and(|s| s & PRESENT != 0);
            if !present {
                continue;
            }
            let mut hit = false;
            for space in l.spaces() {
                hit |= space.lock().take_accessed(self, page);
            }
            if hit {
                used |= 1 << bit;
            }
        }
        Ok(used)
    }

    /// `ZERO` de `[first, first + count)`: zera as páginas comprometidas
    /// (as ausentes já leem zero quando vierem).
    pub fn zero(&self, first: u64, count: u64) {
        let to = |p: u64| usize::try_from(p).unwrap_or(usize::MAX);
        let span = to(first)..to(first.saturating_add(count));
        match &self.store {
            Store::Eager { frames, .. } => {
                for &frame in frames.get(span).unwrap_or_default() {
                    self.platform.zero_frame(frame);
                }
            }
            Store::Lazy(lazy) => {
                let l = lazy.lock();
                for &slot in l.slots.get(span).unwrap_or_default() {
                    if slot & COMMITTED != 0 {
                        self.platform.zero_frame(PhysAddr(slot & !(PAGE_SIZE - 1)));
                    }
                }
            }
            Store::Large { blocks, .. } => {
                let end = first.saturating_add(count).min(self.pages);
                for frame in (first..end).filter_map(|p| large_frame(blocks, p)) {
                    self.platform.zero_frame(frame);
                }
            }
            // Registradores de dispositivo e a imagem do bootfs: `mem_op` já
            // recusa.
            Store::Device { .. } | Store::BootImage { .. } => {}
        }
    }
}

/// Frame de 4 KiB da página `page` num objeto feito de `blocks`.
fn large_frame(blocks: &[PhysAddr], page: u64) -> Option<PhysAddr> {
    let block = blocks.get(usize::try_from(page / BLOCK_PAGES).ok()?)?;
    Some(PhysAddr(block.0 + page % BLOCK_PAGES * PAGE_SIZE))
}

/// Objeto de páginas grandes ainda sendo zerado ([`MemoryObject::new_large`];
/// ADR 0082, item 5). Ninguém alcança o conteúdo velho dos blocos: o objeto
/// só sai daqui, por [`finish`](Self::finish), inteiro zerado. Desistir no
/// meio devolve os blocos e a cota.
#[derive(Debug)]
pub struct LargeDraft {
    object: MemoryObject,
    /// Páginas de 4 KiB já zeradas, do começo.
    zeroed: u64,
}

impl LargeDraft {
    /// Zera mais até `pages` páginas de 4 KiB, tirando cada bloco da reserva
    /// quando chega a vez dele; verdadeiro quando não falta nada.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem bloco na reserva, o que a cota impede.
    pub fn step(&mut self, pages: u64) -> Result<bool, Error> {
        let total = self.object.pages;
        let platform = self.object.platform;
        let Store::Large { blocks, .. } = &mut self.object.store else {
            return Ok(true);
        };
        let end = self.zeroed.saturating_add(pages).min(total);
        while self.zeroed < end {
            let frame = if let Some(f) = large_frame(blocks, self.zeroed) {
                f
            } else {
                let block = platform.alloc_large().ok_or(Error::QuotaExceeded)?;
                blocks.push(block);
                block
            };
            platform.zero_frame(frame);
            self.zeroed += 1;
        }
        Ok(self.zeroed == total)
    }

    /// Zera o que falta, sem ponto de preempção, e entrega o objeto.
    ///
    /// # Errors
    ///
    /// Os de [`step`](Self::step).
    pub fn finish(mut self) -> Result<MemoryObject, Error> {
        while !self.step(BLOCK_PAGES)? {}
        Ok(self.object)
    }
}

impl Drop for MemoryObject {
    fn drop(&mut self) {
        // Sem travar: o `Drop` pode rodar com a trava de um `AddressSpace`
        // na mão (a última região saiu no `vm_unmap`).
        match &mut self.store {
            Store::Eager { frames, .. } => {
                for &frame in frames.iter() {
                    self.platform.free_frame(frame);
                }
            }
            Store::Lazy(lazy) => {
                let l = lazy.get_mut();
                let mut freed = 0;
                for &slot in l.slots.iter().filter(|&&s| s & COMMITTED != 0) {
                    self.platform.free_frame(PhysAddr(slot & !(PAGE_SIZE - 1)));
                    freed += 1;
                }
                LAZY_COMMITTED.fetch_sub(freed, Ordering::Relaxed);
            }
            // De volta à reserva antes de a cota ser creditada (o `Charge`
            // morre depois deste `Drop`): quem cobrar acha o bloco lá.
            Store::Large { blocks, .. } => self.platform.free_large(blocks),
            // A faixa física não é do objeto: nada volta ao alocador.
            Store::Device { .. } | Store::BootImage { .. } => {}
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
