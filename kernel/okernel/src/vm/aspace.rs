//! `AddressSpace` e as syscalls `vm_map`, `vm_unmap` e `vm_protect` (T-205).

use alloc::boxed::Box;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::fmt;
use core::mem::size_of;

use kabi::vm::{PAGE_SIZE, USER_END, USER_START};
use kabi::{Error, Rights};

use super::{MemoryObject, Perms};
use crate::cap::object::object_bytes;
use crate::cap::{Cap, Charge, MemoryQuota};
use crate::mm::PhysAddr;
use crate::mm::paging::{ENTRIES, MapError, PageSize, PageTables, Table, TableMemory};
use crate::platform::Platform;
use crate::sync::SpinLock;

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
    const BYTES: u64 = (size_of::<Self>() + size_of::<Weak<SharedAddressSpace>>()) as u64;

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

/// Espaço de endereçamento de um processo.
pub struct AddressSpace {
    /// Objeto, tabelas vivas e regiões.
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
    fn reserve_regions(&mut self, extra: u64) -> Result<(), Error> {
        self.charge.grow(extra * Region::BYTES)?;
        let more = usize::try_from(extra).unwrap_or(usize::MAX);
        if self.regions.try_reserve(more).is_err() {
            self.charge.shrink(extra * Region::BYTES);
            return Err(Error::QuotaExceeded);
        }
        Ok(())
    }

    /// Invalida as traduções de `[start, end)` em toda CPU de uma vez (ADR
    /// 0031, item 7).
    fn flush(&self, start: u64, end: u64) {
        self.platform
            .flush(self.root(), start, (end - start) / PAGE_SIZE);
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
    /// frame fica sem mapeamento, e as tabelas da faixa toda ficam cobradas
    /// para as páginas que forem publicadas depois.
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
            exec: max.exec && !object.is_large(),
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
            let (platform, root) = (self.platform, self.root());
            let freed = self.tables.free_empty_tables(start, end, &mut || {
                platform.flush(root, start, len / PAGE_SIZE);
            });
            self.charge.shrink(freed * PAGE_SIZE);
        }
        let needed = self.tables.tables_needed(start, end, size);
        self.charge.grow(needed * PAGE_SIZE)?;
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
                None if lazy => Ok(()),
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
        if !lazy || failed.is_some() {
            self.charge.shrink(needed.saturating_sub(used) * PAGE_SIZE);
        }
        if let Some(e) = failed {
            let stop = start + done * PAGE_SIZE;
            if clear(&mut self.tables, start, stop, size) {
                self.flush(start, stop);
            }
            self.charge.shrink(Region::BYTES);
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
        Ok(())
    }

    /// Verdadeiro se alguma região mostra `object`.
    pub(super) fn shows(&self, object: &MemoryObject) -> bool {
        self.regions
            .iter()
            .any(|r| core::ptr::eq(Arc::as_ptr(&r.object), object))
    }

    /// Instala `frame`, a página `page` de `object` (`LAZY`, com a trava
    /// dele na mão), nas visões `RAW` (com `raw`) ou nas normais que a
    /// mostram; o que já está mapeado fica. As tabelas já foram cobradas no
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
        let root = self.root();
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
        let root = self.root();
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
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] para faixa inválida ou que corte uma
    /// página de 2 MiB; [`Error::QuotaExceeded`] se for preciso partir uma região em duas
    /// sem cota para isso. Nada muda em caso de erro.
    pub fn unmap(&mut self, start: u64, len: u64) -> Result<(), Error> {
        let end = user_range(start, len)?;
        if self.cuts_page(start) || self.cuts_page(end) {
            return Err(Error::InvalidArgument);
        }
        let splits = self
            .regions
            .iter()
            .any(|r| r.start < start && end < r.end());
        if splits {
            self.reserve_regions(1)?;
        }
        // As regiões (e talvez os objetos, com os frames) só saem depois do
        // shootdown.
        self.unmap_regions(start, end);
        let mut i = 0;
        while i < self.regions.len() {
            let r = &self.regions[i];
            let (rs, re) = (r.start, r.end());
            if re <= start || end <= rs {
                i += 1;
                continue;
            }
            match (rs < start, end < re) {
                (true, true) => {
                    let tail = r.sub(end, re);
                    self.regions[i] = r.sub(rs, start);
                    self.regions.insert(i + 1, tail);
                    i += 2;
                }
                (true, false) => {
                    self.regions[i] = r.sub(rs, start);
                    i += 1;
                }
                (false, true) => {
                    self.regions[i] = r.sub(end, re);
                    i += 1;
                }
                (false, false) => {
                    self.regions.remove(i);
                    self.charge.shrink(Region::BYTES);
                }
            }
        }
        Ok(())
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
        let extra = u64::from(inside(start)) + u64::from(inside(end));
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

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // O escalonador nunca deixa no CR3 um espaço sem referências, então
        // não há TLB a invalidar. As regiões (e talvez os objetos) morrem
        // depois, já sem nada mapeado.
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

/// `vm_unmap`: exige `UNMAP` no espaço.
///
/// # Errors
///
/// [`Error::WrongType`], [`Error::AccessDenied`] e os de
/// [`AddressSpace::unmap`].
pub fn vm_unmap(aspace: &Cap, start: u64, len: u64) -> Result<(), Error> {
    let space = aspace.object.as_address_space()?;
    if !aspace.rights.contains(Rights::UNMAP) {
        return Err(Error::AccessDenied);
    }
    space.lock().unmap(start, len)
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
mod tests;
