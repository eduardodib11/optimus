//! `AddressSpace` e as syscalls `vm_map`, `vm_unmap` e `vm_protect` (T-205).

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::mem::size_of;
use core::sync::atomic::{AtomicU64, Ordering};

use kabi::vm::{PAGE_SIZE, USER_END, USER_START};
use kabi::{Error, Rights};

use super::lazy::Listed;
use super::{MemoryObject, Perms};
use crate::cap::object::object_bytes;
use crate::cap::{Cap, Charge, MemoryQuota};
use crate::mm::PhysAddr;
use crate::mm::paging::{ENTRIES, MapError, PageSize, PageTables, Table, TableMemory};
use crate::platform::Platform;
use crate::sync::SpinLock;
use crate::tlb::SPACE_TAGS;

/// `AddressSpace` compartilhado; a trava vem depois da do `CapSpace` e da
/// do objeto na ordem da seção 6.9.
pub type SharedAddressSpace = SpinLock<AddressSpace>;

/// Tabelas de um espaço, contando as vivas para cobrá-las da cota.
struct Counted {
    inner: Box<dyn TableMemory + Send>,
    live: u64,
}

impl TableMemory for Counted {
    fn table(&mut self, phys: PhysAddr) -> &mut Table {
        self.inner.table(phys)
    }

    fn alloc_table(&mut self) -> Option<PhysAddr> {
        let table = self.inner.alloc_table()?;
        self.live += 1;
        Some(table)
    }

    fn free_table(&mut self, phys: PhysAddr) {
        self.live -= 1;
        self.inner.free_table(phys);
    }
}

/// Faixa contínua mapeada de um mesmo objeto.
#[derive(Clone, Debug)]
struct Region {
    start: u64,
    pages: u64,
    object: Arc<MemoryObject>,
    /// Página do objeto mapeada em `start`.
    first: u64,
    perms: Perms,
    /// Permissões máximas, dadas pela capability do objeto no `vm_map`.
    max: Perms,
}

impl Region {
    /// A região e a entrada que ela pode ocupar na lista de espaços de um
    /// objeto `LAZY` (ADR 0038, item 1: cobrada da cota do espaço).
    const BYTES: u64 = (size_of::<Self>() + Listed::BYTES) as u64;

    const fn end(&self) -> u64 {
        self.start + self.pages * PAGE_SIZE
    }

    /// Verdadeiro se a região é uma visão `RAW` (ou normal, sem `raw`) da
    /// página `page` de `object`.
    fn shows(&self, object: &MemoryObject, page: u64, raw: bool) -> bool {
        core::ptr::eq(Arc::as_ptr(&self.object), object)
            && self.perms.raw == raw
            && (self.first..self.first + self.pages).contains(&page)
    }

    /// O pedaço `[start, end)` desta região.
    fn sub(&self, start: u64, end: u64) -> Self {
        Self {
            start,
            pages: (end - start) / PAGE_SIZE,
            object: Arc::clone(&self.object),
            first: self.first + (start - self.start) / PAGE_SIZE,
            perms: self.perms,
            max: self.max,
        }
    }
}

/// Próximo [`AddressSpace::id`].
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Espaço de endereçamento de um processo.
pub struct AddressSpace {
    /// Identidade nas listas dos objetos `LAZY`; nunca se repete.
    id: u64,
    /// Regiões de objetos `LAZY` já mapeadas aqui, contando as que saíram.
    lazy_maps: u64,
    /// Etiqueta das traduções dele na TLB (PCID; 0: nenhuma).
    tag: u16,
    /// Objeto, tabelas vivas e a capacidade do vetor de regiões.
    charge: Charge,
    tables: PageTables<Counted>,
    platform: &'static dyn Platform,
    /// Regiões em ordem de endereço, sem sobreposição.
    regions: Vec<Region>,
}

impl fmt::Debug for AddressSpace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "AddressSpace(raiz {:#x}, {} regiões)",
            self.tables.root().0,
            self.regions.len()
        )
    }
}

fn map_error(e: MapError) -> Error {
    match e {
        MapError::OutOfFrames => Error::QuotaExceeded,
        _ => Error::InvalidArgument,
    }
}

/// Endereços das páginas de tamanho `size` de `[start, end)`.
fn pages_of(start: u64, end: u64, size: PageSize) -> impl Iterator<Item = u64> {
    let bytes = size.bytes();
    (0..(end - start) / bytes).map(move |i| start + i * bytes)
}

/// Tira as folhas de tamanho `size` de `[start, end)`; verdadeiro se havia
/// alguma. Quem chama invalida a faixa ([`Platform::flush`]).
fn clear(tables: &mut PageTables<Counted>, start: u64, end: u64, size: PageSize) -> bool {
    let mut any = false;
    for page in pages_of(start, end, size) {
        any |= tables.unmap(page, size).is_ok();
    }
    any
}

/// Confere uma faixa de usuário alinhada e não vazia; devolve o fim.
fn user_range(start: u64, len: u64) -> Result<u64, Error> {
    let end = start.checked_add(len).ok_or(Error::InvalidArgument)?;
    let aligned = start.is_multiple_of(PAGE_SIZE) && len.is_multiple_of(PAGE_SIZE);
    if !aligned || len == 0 || start < USER_START || end > USER_END {
        return Err(Error::InvalidArgument);
    }
    Ok(end)
}

impl AddressSpace {
    /// Espaço vazio com a metade alta do kernel, cobrado de `quota`.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota ou sem frame para o PML4.
    pub fn new(quota: &Arc<MemoryQuota>, platform: &'static dyn Platform) -> Result<Self, Error> {
        let charge = quota.charge(object_bytes::<SharedAddressSpace>() + PAGE_SIZE)?;
        let mut mem = Counted {
            inner: platform.tables(),
            live: 0,
        };
        let root = mem.alloc_table().ok_or(Error::QuotaExceeded)?;
        // As entradas da metade alta do PML4 do kernel existem todas desde
        // o boot e não mudam: copiá-las compartilha as tabelas de baixo.
        let kernel = platform.kernel_root();
        for i in ENTRIES / 2..ENTRIES {
            let entry = mem.table(kernel)[i];
            mem.table(root)[i] = entry;
        }
        Ok(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            lazy_maps: 0,
            tag: SPACE_TAGS.take(),
            charge,
            tables: PageTables::new(root, mem),
            platform,
            regions: Vec::new(),
        })
    }

    /// Endereço físico do PML4, para o CR3.
    #[must_use]
    pub const fn root(&self) -> PhysAddr {
        self.tables.root()
    }

    /// Valor do CR3: o PML4 e a etiqueta.
    #[must_use]
    pub const fn cr3(&self) -> PhysAddr {
        PhysAddr(self.tables.root().0 | self.tag as u64)
    }

    /// Identidade do espaço nas listas dos objetos `LAZY`.
    pub(super) const fn id(&self) -> u64 {
        self.id
    }

    /// Quantas regiões de objetos `LAZY` já entraram aqui: a ordem entre um
    /// mapeamento e um [`unmap`](Self::unmap) ([`Gone`]).
    pub(super) const fn lazy_maps(&self) -> u64 {
        self.lazy_maps
    }

    /// Bytes cobrados: objeto, tabelas e regiões.
    #[must_use]
    pub const fn charged(&self) -> u64 {
        self.charge.bytes()
    }

    /// Tabelas de página vivas, PML4 incluído.
    #[must_use]
    pub fn live_tables(&mut self) -> u64 {
        self.tables.memory().live
    }

    /// Regiões mapeadas.
    #[must_use]
    pub fn regions(&self) -> usize {
        self.regions.len()
    }

    /// Permissões da página em `virt`, se mapeada.
    #[must_use]
    pub fn query(&mut self, virt: u64) -> Option<(PhysAddr, Perms)> {
        let m = self.tables.translate(virt)?;
        Some((
            m.phys,
            Perms {
                write: m.flags.write,
                exec: m.flags.exec,
                raw: false,
                uncached: m.flags.uncached,
            },
        ))
    }

    /// Reserva cota e espaço no vetor para `extra` regiões novas.
    fn reserve_regions(&mut self, extra: usize) -> Result<(), Error> {
        self.charge.reserve(&mut self.regions, extra, Region::BYTES)
    }

    /// Devolve ao heap e à cota a sobra do vetor de regiões: um espaço vivo
    /// que desmapeou tudo não pode segurar memória sem pagar (T-869).
    fn release_regions(&mut self) {
        self.charge.release_spare(&mut self.regions, Region::BYTES);
    }

    /// Invalida as traduções de `[start, end)` em toda CPU de uma vez (ADR
    /// 0031, item 7).
    fn flush(&self, start: u64, end: u64) {
        self.platform
            .flush(self.cr3(), start, (end - start) / PAGE_SIZE);
    }

    /// Desmapeia o que as regiões mostram em `[start, end)`, com um
    /// shootdown por chamada, antes que qualquer objeto que saia do espaço
    /// possa morrer.
    fn unmap_regions(&mut self, start: u64, end: u64) {
        let mut any = false;
        for r in &self.regions {
            let (from, to) = (r.start.max(start), r.end().min(end));
            if from < to {
                any |= clear(&mut self.tables, from, to, r.object.page_size());
            }
        }
        if any {
            self.flush(start, end);
        }
    }

    /// Verdadeiro se `at` cai no meio de uma página de 2 MiB mapeada: ela
    /// não se parte (ADR 0082, item 4).
    fn cuts_page(&self, at: u64) -> bool {
        self.regions.iter().any(|r| {
            r.start < at && at < r.end() && !at.is_multiple_of(r.object.page_size().bytes())
        })
    }

    /// Mapeia `len` bytes de `object`, a partir do byte `offset` dele, em
    /// `start`, com `perms` (que não podem passar de `max`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para faixa fora do usuário, desalinhada,
    /// além do objeto ou sobre região já mapeada, tudo em múltiplos de 2 MiB
    /// num objeto de páginas grandes; [`Error::AccessDenied`] se `perms`
    /// passar de `max` ou pedir execução num desses;
    /// [`Error::QuotaExceeded`] sem cota para tabelas e região. Nada muda em
    /// caso de erro.
    pub fn map(
        &mut self,
        start: u64,
        object: &Arc<MemoryObject>,
        offset: u64,
        len: u64,
        perms: Perms,
        max: Perms,
    ) -> Result<(), Error> {
        if object.is_lazy() {
            // A trava do objeto vem antes desta: `MemoryObject::map_into`.
            return Err(Error::InvalidArgument);
        }
        let lookup = |page| object.frame(page);
        self.map_with(start, object, offset, len, perms, max, &lookup)
    }

    /// Como [`map`](Self::map), com o frame de cada página dado por
    /// `frames`. Num objeto `LAZY` (com a trava dele na mão), a página sem
    /// frame fica sem mapeamento, mas as tabelas da faixa toda já são
    /// criadas, para as páginas que forem publicadas depois: o que se cobra
    /// é sempre tabela viva, e mapear de novo a mesma faixa não cobra outra
    /// vez (T-882).
    #[expect(clippy::too_many_arguments, reason = "os de `vm_map` mais a busca")]
    pub(super) fn map_with(
        &mut self,
        start: u64,
        object: &Arc<MemoryObject>,
        offset: u64,
        len: u64,
        perms: Perms,
        max: Perms,
        frames: &dyn Fn(u64) -> Option<PhysAddr>,
    ) -> Result<(), Error> {
        let lazy = object.is_lazy();
        let end = user_range(start, len)?;
        let size = object.page_size();
        let max = Perms {
            // Pesos nunca viram código (ADR 0082, item 4).
            exec: max.exec && !object.is_large() && !object.is_boot_image(),
            // Nem se grava no bootfs (ADR 0096, item 3).
            write: max.write && !object.is_boot_image(),
            ..max
        };
        if !perms.within(max) {
            return Err(Error::AccessDenied);
        }
        // MMIO (T-402): sem cache e nunca executável.
        if object.is_device() && perms.exec {
            return Err(Error::InvalidArgument);
        }
        let perms = Perms {
            uncached: object.is_device(),
            ..perms
        };
        let (first, pages) = (offset / PAGE_SIZE, len / PAGE_SIZE);
        let fits = first
            .checked_add(pages)
            .is_some_and(|last| last <= object.pages());
        let aligned = [start, offset, len]
            .iter()
            .all(|v| v.is_multiple_of(size.bytes()));
        if !aligned || !fits {
            return Err(Error::InvalidArgument);
        }
        if self
            .regions
            .iter()
            .any(|r| r.start < end && start < r.end())
        {
            return Err(Error::InvalidArgument);
        }
        if size == PageSize::Size2M {
            // Tabelas vazias de páginas de 4 KiB que já saíram daqui
            // ocupariam o lugar das folhas grandes.
            let (platform, root) = (self.platform, self.cr3());
            let freed = self.tables.free_empty_tables(start, end, &mut || {
                platform.flush(root, start, len / PAGE_SIZE);
            });
            self.charge.shrink(freed * PAGE_SIZE);
        }
        let needed = self.tables.tables_needed(start, end, size);
        self.charge.grow(needed * PAGE_SIZE)?;
        let room = self.regions.capacity();
        if let Err(e) = self.reserve_regions(1) {
            self.charge.shrink(needed * PAGE_SIZE);
            return Err(e);
        }
        let before = self.live_tables();
        let mut failed = None;
        let mut done = 0;
        while done < pages {
            let virt = start + done * PAGE_SIZE;
            let mapped = match frames(first + done) {
                Some(f) => self.tables.map(virt, f, size, perms.page_flags()),
                None if lazy => self.tables.ensure(virt, size, perms.page_flags().user),
                None => Err(MapError::NotMapped),
            };
            match mapped {
                Ok(()) => done += size.bytes() / PAGE_SIZE,
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        let used = self.live_tables() - before;
        self.charge.shrink(needed.saturating_sub(used) * PAGE_SIZE);
        if let Some(e) = failed {
            let stop = start + done * PAGE_SIZE;
            if clear(&mut self.tables, start, stop, size) {
                self.flush(start, stop);
            }
            self.charge
                .unreserve(&mut self.regions, room, Region::BYTES);
            return Err(map_error(e));
        }
        let at = self.regions.partition_point(|r| r.start < start);
        self.regions.insert(
            at,
            Region {
                start,
                pages,
                object: Arc::clone(object),
                first,
                perms,
                max,
            },
        );
        self.lazy_maps += u64::from(lazy);
        Ok(())
    }

    /// Instala `frame`, a página `page` de `object` (`LAZY`, com a trava
    /// dele na mão), nas visões `RAW` (com `raw`) ou nas normais que a
    /// mostram; o que já está mapeado fica. As tabelas já foram criadas no
    /// `map_with`.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem frame para uma tabela.
    pub(super) fn install(
        &mut self,
        object: &MemoryObject,
        page: u64,
        frame: PhysAddr,
        raw: bool,
    ) -> Result<(), Error> {
        for r in &self.regions {
            if !r.shows(object, page, raw) {
                continue;
            }
            let virt = r.start + (page - r.first) * PAGE_SIZE;
            match self
                .tables
                .map(virt, frame, PageSize::Size4K, r.perms.page_flags())
            {
                Ok(()) | Err(MapError::AlreadyMapped) => {}
                Err(e) => return Err(map_error(e)),
            }
        }
        Ok(())
    }

    /// Tira a página `page` de `object` (`LAZY`, com a trava dele na mão)
    /// das visões normais e, com `raw_too`, também das `RAW`, e só volta
    /// depois do shootdown de cada endereço (ADR 0031, item 7).
    pub(super) fn remove(&mut self, object: &MemoryObject, page: u64, raw_too: bool) {
        let root = self.cr3();
        for r in &self.regions {
            if !(r.shows(object, page, false) || raw_too && r.shows(object, page, true)) {
                continue;
            }
            let virt = r.start + (page - r.first) * PAGE_SIZE;
            if self.tables.unmap(virt, PageSize::Size4K).is_ok() {
                self.platform.flush(root, virt, 1);
            }
        }
    }

    /// Lê e limpa o bit de acesso da página `page` de `object` nas visões
    /// normais, com invalidação; verdadeiro se alguma a usou.
    pub(super) fn take_accessed(&mut self, object: &MemoryObject, page: u64) -> bool {
        let root = self.cr3();
        let mut used = false;
        for r in &self.regions {
            if !r.shows(object, page, false) {
                continue;
            }
            let virt = r.start + (page - r.first) * PAGE_SIZE;
            if self.tables.take_accessed(virt) == Some(true) {
                used = true;
                self.platform.flush(root, virt, 1);
            }
        }
        used
    }

    /// Desmapeia as páginas de `[start, start + len)`; páginas sem
    /// mapeamento são ignoradas. Os objetos sem outras referências morrem.
    /// Quem chama solta a trava do espaço e tira das listas dos objetos
    /// `LAZY` o que saiu ([`Gone::unlist`]), como faz [`unmap_from`]. Sem
    /// memória para a lista do que sai, só uma parte sai, até
    /// [`Gone::end`]: liberar memória não pode depender de ter memória.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para faixa inválida ou que corte uma
    /// página de 2 MiB; [`Error::QuotaExceeded`] sem cota para partir uma
    /// região em duas. Nada muda em caso de erro.
    pub(super) fn unmap(&mut self, start: u64, len: u64) -> Result<Gone, Error> {
        let end = user_range(start, len)?;
        if self.cuts_page(start) || self.cuts_page(end) {
            return Err(Error::InvalidArgument);
        }
        // As regiões estão em ordem e não se sobrepõem: as que a faixa toca
        // são `[first, last)`, e só as das pontas podem sair em parte.
        let first = self.regions.partition_point(|r| r.end() <= start);
        let last = self.regions.partition_point(|r| r.start < end);
        let touched = self.regions.get(first..last).unwrap_or_default();
        let head = touched.first().is_some_and(|r| r.start < start);
        let tail = touched.last().is_some_and(|r| end < r.end());
        let splits = head && tail && touched.len() == 1;
        let whole = if splits {
            first..first
        } else {
            first + usize::from(head)..last - usize::from(tail)
        };
        let mut lazy = self.regions[whole.clone()]
            .iter()
            .filter(|r| r.object.is_lazy());
        let second = lazy.nth(1).map(|r| r.start);
        let mut gone = Gone::new(self, end);
        if let Some(second) = second
            && !gone.reserve(2 + lazy.count())
        {
            // Uma região `LAZY` por vez: a lista de uma não usa o heap.
            return self.unmap(start, second - start);
        }
        if splits {
            self.reserve_regions(1)?;
        }
        // As regiões (e talvez os objetos, com os frames) só saem depois do
        // shootdown.
        self.unmap_regions(start, end);
        if splits {
            let r = &self.regions[first];
            let (left, right) = (r.sub(r.start, start), r.sub(end, r.end()));
            self.regions[first] = left;
            self.regions.insert(first + 1, right);
            return Ok(gone);
        }
        if head {
            let r = &self.regions[first];
            self.regions[first] = r.sub(r.start, start);
        }
        if tail {
            let r = &self.regions[last - 1];
            self.regions[last - 1] = r.sub(end, r.end());
        }
        gone.take(self.regions.drain(whole));
        gone.mark_shown(&self.regions);
        self.release_regions();
        Ok(gone)
    }

    /// Parte a região que contém `addr` no meio (se houver uma).
    fn split_at(&mut self, addr: u64) {
        if let Some(i) = self
            .regions
            .iter()
            .position(|r| r.start < addr && addr < r.end())
        {
            let r = &self.regions[i];
            let tail = r.sub(addr, r.end());
            self.regions[i] = r.sub(r.start, addr);
            self.regions.insert(i + 1, tail);
        }
    }

    /// Troca as permissões das páginas de `[start, start + len)`, que
    /// precisam estar todas mapeadas.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para faixa inválida, com buracos ou que
    /// corte uma página de 2 MiB;
    /// [`Error::AccessDenied`] se `perms` passar do máximo de alguma
    /// região; [`Error::QuotaExceeded`] sem cota para partir regiões. Nada
    /// muda em caso de erro.
    pub fn protect(&mut self, start: u64, len: u64, perms: Perms) -> Result<(), Error> {
        let end = user_range(start, len)?;
        let mut cursor = start;
        for r in self
            .regions
            .iter()
            .filter(|r| start < r.end() && r.start < end)
        {
            if r.start > cursor {
                return Err(Error::InvalidArgument);
            }
            if !perms.within(r.max) {
                return Err(Error::AccessDenied);
            }
            cursor = r.end();
        }
        if cursor < end || self.cuts_page(start) || self.cuts_page(end) {
            return Err(Error::InvalidArgument);
        }
        let inside = |a: u64| self.regions.iter().any(|r| r.start < a && a < r.end());
        let extra = usize::from(inside(start)) + usize::from(inside(end));
        self.reserve_regions(extra)?;
        self.split_at(start);
        self.split_at(end);
        for r in &mut self.regions {
            if start <= r.start && r.end() <= end {
                r.perms = Perms {
                    raw: r.perms.raw,
                    uncached: r.perms.uncached,
                    ..perms
                };
                // Toda página da faixa está mapeada (conferido acima).
                let size = r.object.page_size();
                for page in pages_of(r.start, r.end(), size) {
                    let _ = self.tables.protect(page, size, r.perms.page_flags());
                }
            }
        }
        // Uma rodada para a faixa toda, mesmo quando só amplia: uma tradução
        // velha mais restrita daria falta espúria.
        self.flush(start, end);
        Ok(())
    }
}

/// Objetos `LAZY` que um [`AddressSpace::unmap`] deixou sem região no
/// espaço. A trava do objeto vem antes da do espaço, então as listas só
/// mudam depois de soltar a do espaço (ADR 0038, item 1).
pub(super) struct Gone {
    /// Fim do que saiu.
    end: u64,
    space: u64,
    /// [`AddressSpace::lazy_maps`] na hora do `unmap`.
    maps: u64,
    /// Cada objeto e se o espaço ainda o mostra noutra região. Um só fica
    /// em `one`, sem usar o heap.
    one: Option<(Arc<MemoryObject>, bool)>,
    many: Vec<(Arc<MemoryObject>, bool)>,
}

impl Gone {
    /// Lista vazia, com lugar para um objeto, do que sai de `space` até
    /// `end`.
    const fn new(space: &AddressSpace, end: u64) -> Self {
        Self {
            end,
            space: space.id,
            maps: space.lazy_maps,
            one: None,
            many: Vec::new(),
        }
    }

    /// Garante lugar para `count` objetos; falso sem memória.
    fn reserve(&mut self, count: usize) -> bool {
        #[cfg(test)]
        if tests::NO_MEMORY.get() {
            return false;
        }
        self.many.try_reserve_exact(count).is_ok()
    }

    /// Guarda os objetos `LAZY` das regiões que saíram, um de cada.
    fn take(&mut self, regions: impl Iterator<Item = Region>) {
        let mut objects = regions
            .filter(|r| r.object.is_lazy())
            .map(|r| (r.object, false));
        if self.many.capacity() == 0 {
            self.one = objects.next();
            // O resto, só de objetos comuns, morre aqui.
            debug_assert!(objects.next().is_none());
            return;
        }
        self.many.extend(objects);
        self.many
            .sort_unstable_by_key(|(o, _)| Arc::as_ptr(o).addr());
        self.many.dedup_by(|(a, _), (b, _)| Arc::ptr_eq(a, b));
    }

    /// Marca os objetos que `regions`, as que ficaram, ainda mostram.
    fn mark_shown(&mut self, regions: &[Region]) {
        let objects = if self.many.is_empty() {
            self.one.as_mut_slice()
        } else {
            &mut self.many
        };
        if objects.is_empty() {
            return;
        }
        for r in regions {
            let at = Arc::as_ptr(&r.object).addr();
            if let Ok(i) = objects.binary_search_by_key(&at, |(o, _)| Arc::as_ptr(o).addr()) {
                objects[i].1 = true;
            }
        }
    }

    /// Tira o espaço das listas dos objetos que ele deixou de mostrar e
    /// devolve o fim do que saiu. Só sem a trava de nenhum espaço na mão.
    pub(super) fn unlist(self) -> u64 {
        for (object, shown) in self.one.iter().chain(&self.many) {
            if !shown {
                object.unlist(self.space, self.maps);
            }
        }
        self.end
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // Antes de a cobrança das regiões voltar: a entrada na lista de um
        // objeto seguraria no heap o bloco deste espaço (T-869).
        for r in &self.regions {
            r.object.unlist_dead(self.id);
        }
        // O escalonador nunca deixa no CR3 um espaço sem referências, então
        // não há TLB a invalidar. As regiões (e talvez os objetos) morrem
        // depois, já sem nada mapeado.
        SPACE_TAGS.give(self.tag);
        self.tables.free_user_half();
        let root = self.root();
        self.tables.memory().free_table(root);
    }
}

/// `vm_map`: mapeia `len` bytes do objeto de `object`, do byte `offset`,
/// em `start` do espaço de `aspace`, com as `flags` de [`kabi::vm`].
///
/// Exige `MAP` no espaço e `MAP` e `READ` no objeto, mais `WRITE` ou `EXEC`
/// conforme as flags. W^X vale sempre.
///
/// Um objeto `LAZY` só entra com [`kabi::vm::LAZY`] ou [`kabi::vm::RAW`]
/// (ADR 0079): a página ausente falta em quem lê, e o dono pode tirar
/// páginas a qualquer momento, então quem mapeia tem de aceitar isso.
///
/// # Errors
///
/// [`Error::WrongType`], [`Error::AccessDenied`], [`Error::NotSupported`]
/// para objeto `LAZY` sem consentimento e os de [`AddressSpace::map`].
pub fn vm_map(
    aspace: &Cap,
    object: &Cap,
    start: u64,
    offset: u64,
    len: u64,
    flags: u64,
) -> Result<(), Error> {
    let space = aspace.object.as_address_space()?;
    let memory = object.object.as_memory_object()?;
    let perms = Perms::from_flags(flags)?;
    if !aspace.rights.contains(Rights::MAP) || !object.rights.contains(perms.rights()) {
        return Err(Error::AccessDenied);
    }
    if memory.is_lazy() && flags & (kabi::vm::LAZY | kabi::vm::RAW) == 0 {
        return Err(Error::NotSupported);
    }
    let max = Perms::allowed_by(object.rights);
    memory.map_into(space, start, offset, len, perms, max)
}

/// Desmapeia `[start, start + len)` de `space` e o tira da lista de cada
/// objeto `LAZY` que ele deixou de mostrar.
///
/// # Errors
///
/// [`Error::InvalidArgument`] para faixa inválida ou que corte uma página
/// de 2 MiB; [`Error::QuotaExceeded`] sem cota para partir uma região em
/// duas. Nada muda em caso de erro.
pub fn unmap_from(space: &SharedAddressSpace, start: u64, len: u64) -> Result<(), Error> {
    let end = user_range(start, len)?;
    let mut at = start;
    while at < end {
        let gone = space.lock().unmap(at, end - at)?;
        at = gone.unlist();
    }
    Ok(())
}

/// `vm_unmap`: exige `UNMAP` no espaço.
///
/// # Errors
///
/// [`Error::WrongType`], [`Error::AccessDenied`] e os de
/// [`unmap_from`].
pub fn vm_unmap(aspace: &Cap, start: u64, len: u64) -> Result<(), Error> {
    let space = aspace.object.as_address_space()?;
    if !aspace.rights.contains(Rights::UNMAP) {
        return Err(Error::AccessDenied);
    }
    unmap_from(space, start, len)
}

/// `vm_protect`: exige `MAP` no espaço; as permissões novas não passam das
/// que o objeto de cada região permitia no `vm_map`.
///
/// # Errors
///
/// [`Error::WrongType`], [`Error::AccessDenied`] e os de
/// [`AddressSpace::protect`].
pub fn vm_protect(aspace: &Cap, start: u64, len: u64, flags: u64) -> Result<(), Error> {
    let space = aspace.object.as_address_space()?;
    if flags & (kabi::vm::RAW | kabi::vm::LAZY) != 0 {
        // A visão crua e o consentimento são da região, dados no `vm_map`.
        return Err(Error::InvalidArgument);
    }
    let perms = Perms::from_flags(flags)?;
    if !aspace.rights.contains(Rights::MAP) {
        return Err(Error::AccessDenied);
    }
    space.lock().protect(start, len, perms)
}

#[cfg(test)]
pub(crate) mod tests;
