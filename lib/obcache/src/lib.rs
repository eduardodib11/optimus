//! `obcache` (T-521; ADR 0056, item 7): o cache de blocos do `optfs`, em
//! texto claro, acima da cifra. Nunca guarda mais blocos que a cota dele
//! (`capacity`), despeja o menos recente quando enche e devolve memória sob
//! pressão ([`BlockCache::trim`]), que é o que o `memd` pede ao `optfs`.
//!
//! Os blocos moram em "slots" ([`Slots`]): no heap ([`HeapSlots`]) ou, na
//! imagem, num `MemoryObject` `LAZY` (`memd::cache::LazySlots`, T-733), de onde o
//! `memd` pode tirar páginas sob pressão (ADR 0038, item 6; ADR 0056, item
//! 7). Como o cache é todo limpo (write-through), perder um slot só custa
//! uma releitura. Cada entrada guarda uma soma do conteúdo; o slot que
//! o `memd` levou volta zerado, a soma não bate e a leitura vira falha de
//! cache ([`Stats::dropped`]), nunca dado errado.
//!
//! Sem `unsafe`: um mapa endereço → entrada e um índice por "carimbo de uso"
//! dão o LRU em `O(log n)`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

/// Bytes de um bloco.
pub const BLOCK_SIZE: usize = 4096;

/// Onde ficam os dados dos blocos: `capacity` slots de [`BLOCK_SIZE`] bytes.
pub trait Slots {
    /// Se o dono do slot (o `memd`) pode levar o conteúdo a qualquer
    /// momento. Então a leitura confere a soma depois de copiar.
    const VOLATILE: bool;

    /// O conteúdo do slot `slot`.
    fn page(&mut self, slot: usize) -> &mut [u8; BLOCK_SIZE];

    /// O slot `slot` não guarda mais nada: devolve a memória dele.
    fn release(&mut self, slot: usize);
}

/// Slots no heap: um `Box` por slot em uso.
#[derive(Default)]
pub struct HeapSlots {
    pages: Vec<Option<Box<[u8; BLOCK_SIZE]>>>,
}

impl Slots for HeapSlots {
    const VOLATILE: bool = false;

    fn page(&mut self, slot: usize) -> &mut [u8; BLOCK_SIZE] {
        if self.pages.len() <= slot {
            self.pages.resize_with(slot + 1, || None);
        }
        self.pages[slot].get_or_insert_with(|| Box::new([0; BLOCK_SIZE]))
    }

    fn release(&mut self, slot: usize) {
        if let Some(p) = self.pages.get_mut(slot) {
            *p = None;
        }
    }
}

/// Soma de 64 bits do bloco, para notar um slot levado ou pela metade.
#[must_use]
pub fn checksum(block: &[u8; BLOCK_SIZE]) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for w in block.chunks_exact(8) {
        let w = u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]);
        h = (h.rotate_left(23) ^ w).wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    }
    h ^ (h >> 32)
}

struct Entry {
    slot: usize,
    sum: u64,
    stamp: u64,
}

/// Contadores do cache.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Leituras atendidas pelo cache.
    pub hits: u64,
    /// Leituras que não estavam no cache.
    pub misses: u64,
    /// Blocos despejados (por falta de espaço ou por [`BlockCache::trim`]).
    pub evictions: u64,
    /// Blocos que o `memd` levou do slot (T-733): contam também em `misses`.
    pub dropped: u64,
}

/// Cache LRU de blocos limitado a `capacity` blocos.
pub struct BlockCache<S: Slots = HeapSlots> {
    map: BTreeMap<u64, Entry>,
    /// Carimbo de uso → endereço; o menor carimbo é o menos recente.
    order: BTreeMap<u64, u64>,
    slots: S,
    /// Slots liberados, prontos para reuso.
    free: Vec<usize>,
    /// Primeiro slot nunca usado.
    fresh: usize,
    /// Slots que o `slots` tem; o limite de `capacity` nunca passa disso.
    max: usize,
    capacity: usize,
    clock: u64,
    stats: Stats,
}

impl BlockCache {
    /// Cache que cabe em `quota_bytes` de memória (blocos inteiros).
    #[must_use]
    pub fn with_quota(quota_bytes: usize) -> Self {
        Self::with_capacity(quota_bytes / BLOCK_SIZE)
    }

    /// Cache de até `capacity` blocos; com zero não guarda nada.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_slots(HeapSlots::default(), capacity)
    }

    /// O bloco `addr`, se estiver no cache; conta como uso recente.
    pub fn get(&mut self, addr: u64) -> Option<&[u8; BLOCK_SIZE]> {
        let stamp = self.tick();
        let Some(e) = self.map.get_mut(&addr) else {
            self.stats.misses += 1;
            return None;
        };
        self.order.remove(&e.stamp);
        e.stamp = stamp;
        self.order.insert(stamp, addr);
        self.stats.hits += 1;
        Some(&*self.slots.page(e.slot))
    }
}

impl<S: Slots> BlockCache<S> {
    /// Cache de até `capacity` blocos nos `capacity` primeiros slots de
    /// `slots` (que tem de ter ao menos isso).
    #[must_use]
    pub fn with_slots(slots: S, capacity: usize) -> Self {
        Self {
            map: BTreeMap::new(),
            order: BTreeMap::new(),
            slots,
            free: Vec::new(),
            fresh: 0,
            max: capacity,
            capacity,
            clock: 0,
            stats: Stats::default(),
        }
    }

    /// Os slots, para o dono ver o objeto de trás.
    #[must_use]
    pub fn slots(&self) -> &S {
        &self.slots
    }

    /// Blocos no cache agora.
    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Se o cache está vazio.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Limite de blocos.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Bytes de dados em uso.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.map.len() * BLOCK_SIZE
    }

    /// Contadores.
    #[must_use]
    pub fn stats(&self) -> Stats {
        self.stats
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Copia o bloco `addr` para `out`, se estiver no cache (conta como uso
    /// recente). Com slots voláteis, confere a soma **depois** de copiar: um
    /// slot que o `memd` levou (ou levou no meio da cópia) vira falha de
    /// cache e libera o slot, e `out` não deve ser usado.
    pub fn read(&mut self, addr: u64, out: &mut [u8; BLOCK_SIZE]) -> bool {
        let stamp = self.tick();
        let Some(e) = self.map.get_mut(&addr) else {
            self.stats.misses += 1;
            return false;
        };
        out.copy_from_slice(self.slots.page(e.slot));
        if S::VOLATILE && checksum(out) != e.sum {
            self.stats.misses += 1;
            self.stats.dropped += 1;
            // Solta o slot: o `DECOMMIT` devolve a página zerada que a
            // leitura acabou de trazer.
            self.invalidate(addr);
            return false;
        }
        self.order.remove(&e.stamp);
        e.stamp = stamp;
        self.order.insert(stamp, addr);
        self.stats.hits += 1;
        true
    }

    /// Guarda (ou troca) o bloco `addr`, despejando o menos recente se o
    /// cache está cheio.
    pub fn insert(&mut self, addr: u64, data: &[u8; BLOCK_SIZE]) {
        if self.capacity == 0 {
            return;
        }
        let stamp = self.tick();
        let sum = if S::VOLATILE { checksum(data) } else { 0 };
        if let Some(e) = self.map.get_mut(&addr) {
            self.slots.page(e.slot).copy_from_slice(data);
            self.order.remove(&e.stamp);
            e.sum = sum;
            e.stamp = stamp;
            self.order.insert(stamp, addr);
            return;
        }
        while self.map.len() >= self.capacity {
            if !self.evict_one() {
                break;
            }
        }
        let Some(slot) = self.free.pop().or_else(|| {
            (self.fresh < self.max).then(|| {
                self.fresh += 1;
                self.fresh - 1
            })
        }) else {
            return;
        };
        self.slots.page(slot).copy_from_slice(data);
        self.map.insert(addr, Entry { slot, sum, stamp });
        self.order.insert(stamp, addr);
    }

    /// Tira `addr` do cache (o bloco foi liberado ou mudou por fora).
    pub fn invalidate(&mut self, addr: u64) {
        if let Some(e) = self.map.remove(&addr) {
            self.order.remove(&e.stamp);
            self.free.push(e.slot);
            self.slots.release(e.slot);
        }
    }

    fn evict_one(&mut self) -> bool {
        let Some((_, addr)) = self.order.pop_first() else {
            return false;
        };
        if let Some(e) = self.map.remove(&addr) {
            self.free.push(e.slot);
            self.slots.release(e.slot);
        }
        self.stats.evictions += 1;
        true
    }

    /// Pressão de memória: despeja os menos recentes até sobrarem no máximo
    /// `keep` blocos e baixa o limite para `keep` (o `memd` devolve a cota).
    /// Devolve quantos blocos saíram.
    pub fn trim(&mut self, keep: usize) -> usize {
        let before = self.map.len();
        self.capacity = self.capacity.min(keep);
        while self.map.len() > keep {
            if !self.evict_one() {
                break;
            }
        }
        before - self.map.len()
    }

    /// Sobe o limite (a cota voltou a crescer), sem passar de `max`.
    pub fn grow(&mut self, capacity: usize, max: usize) {
        self.capacity = capacity.min(max).min(self.max);
    }
}

#[cfg(test)]
mod tests;
