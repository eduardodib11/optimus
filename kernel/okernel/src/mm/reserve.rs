//! Reserva de blocos de 2 MiB para os modelos (ADR 0082, itens 2 e 3;
//! T-811): quanto separar no boot e a lista dos blocos livres.
//!
//! Os blocos saem do buddy uma vez, antes de o `root` partir, e nunca
//! voltam a ele. A classe de cota própria
//! ([`MemoryQuota::pages`](crate::cap::MemoryQuota::pages)) tem o limite
//! igual ao tamanho da reserva, então um pedido dentro da cota sempre acha
//! bloco livre.

#![forbid(unsafe_code)]

use alloc::vec::Vec;

use super::slab::CLASSES;
use super::{FRAME_SIZE, PhysAddr};
use crate::cap::MemoryQuota;
use crate::cap::object::object_bytes;
use crate::cap::quota::MAX_PAGES_SPLITS;
use crate::vm::MemoryObject;

/// Ordem de um bloco no buddy.
pub const BLOCK_ORDER: usize = 9;
/// Frames de 4 KiB de um bloco.
pub const BLOCK_PAGES: u64 = 1 << BLOCK_ORDER;
/// Bytes de um bloco: 2 MiB.
pub const BLOCK_BYTES: u64 = BLOCK_PAGES * FRAME_SIZE;

/// RAM livre que fica fora da reserva padrão.
pub const DEFAULT_KEEP: u64 = 192 << 20;
/// O que sobra para o kernel além do limite do heap, mesmo com um
/// `paginas=` grande demais: pilhas, tabelas e partida dos APs.
pub const HEAP_MARGIN: u64 = 16 << 20;

/// Bytes que um objeto de `bytes` ocupa no slab.
const fn slab_bytes(bytes: u64) -> u64 {
    let class = bytes.next_power_of_two();
    // Os objetos do kernel contados aqui cabem todos no slab.
    assert!(class <= CLASSES[CLASSES.len() - 1] as u64);
    if class < CLASSES[0] as u64 {
        CLASSES[0] as u64
    } else {
        class
    }
}

/// Teto do que cada bloco da reserva custa ao heap do kernel, no pior caso:
/// um `MemoryObject` só dele, uma cota filha por nível de `SPLIT` e as
/// entradas nas listas de blocos (a do objeto e a da reserva, que ao
/// arredondar para a classe do slab ou para páginas chegam a 16 bytes
/// cada), mais 1/8 dos cabeçalhos dos slabs. Ninguém é cobrado por isso: a
/// reserva só cresce até onde a folga do kernel no heap cobre
/// ([`plan_blocks`]).
pub const META_PER_BLOCK: u64 = {
    let objects = slab_bytes(object_bytes::<MemoryObject>())
        + MAX_PAGES_SPLITS as u64 * slab_bytes(object_bytes::<MemoryQuota>())
        + 2 * 16;
    objects + objects / 8
};

/// Blocos a separar com `free` bytes livres, `wanted` bytes pedidos em
/// `paginas=` (`None`: o padrão, tudo menos [`DEFAULT_KEEP`]), o heap
/// limitado a `heap_limit` e `meta` bytes de folga nele para os metadados.
///
/// A memória que o heap e a cota comum prometem nunca entra na reserva.
#[must_use]
pub fn plan_blocks(free: u64, wanted: Option<u64>, heap_limit: u64, meta: u64) -> u64 {
    let floor = heap_limit.saturating_add(HEAP_MARGIN);
    let bytes = match wanted {
        Some(w) => w.min(free.saturating_sub(floor)),
        None => free.saturating_sub(floor.max(DEFAULT_KEEP)),
    };
    (bytes / BLOCK_BYTES).min(meta / META_PER_BLOCK)
}

/// Blocos livres da reserva. A lista nasce com espaço para todos, então
/// tomar e devolver nunca aloca.
#[derive(Debug)]
pub struct Reserve {
    free: Vec<PhysAddr>,
    total: usize,
}

impl Reserve {
    /// Reserva sem blocos.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            free: Vec::new(),
            total: 0,
        }
    }

    /// Reserva com `blocks`, todos livres e alinhados a 2 MiB.
    #[must_use]
    pub const fn new(blocks: Vec<PhysAddr>) -> Self {
        let total = blocks.len();
        Self {
            free: blocks,
            total,
        }
    }

    /// Blocos livres e ao todo.
    #[must_use]
    pub const fn stats(&self) -> (usize, usize) {
        (self.free.len(), self.total)
    }

    /// Tira um bloco, com o conteúdo de quem o usou antes.
    pub fn take(&mut self) -> Option<PhysAddr> {
        self.free.pop()
    }

    /// Devolve `blocks`; `false` se algum foi recusado, por não ser um bloco
    /// alinhado ou por passar do total (devolvido duas vezes).
    #[must_use]
    pub fn give(&mut self, blocks: &[PhysAddr]) -> bool {
        let mut all = true;
        for &b in blocks {
            if b.0.is_multiple_of(BLOCK_BYTES) && self.free.len() < self.total {
                self.free.push(b);
            } else {
                all = false;
            }
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    const HEAP: u64 = 92 * MIB;
    const ROOMY: u64 = u64::MAX;

    #[test]
    fn padrao_deixa_192_mib_e_arredonda_para_baixo() {
        let plan = |free| plan_blocks(free, None, HEAP, ROOMY);
        assert_eq!(plan(500 * MIB), 154);
        assert_eq!(plan(501 * MIB + 4096), 154);
        assert_eq!(plan(194 * MIB), 1);
        for small in [0, 90 * MIB, 192 * MIB, 194 * MIB - 1] {
            assert_eq!(plan(small), 0);
        }
        // Heap maior que o padrão: a parte dele também fica de fora.
        assert_eq!(plan_blocks(500 * MIB, None, 256 * MIB, ROOMY), 114);
    }

    #[test]
    fn paginas_na_linha_de_comando() {
        let plan = |mib: u64| plan_blocks(500 * MIB, Some(mib * MIB), HEAP, ROOMY);
        assert_eq!(plan(0), 0);
        assert_eq!(plan(65), 32);
        // Pode passar do padrão, mas não tomar o que o heap promete.
        assert_eq!(plan(340), 170);
        assert_eq!(plan(100_000), (500 - 92 - 16) / 2);
        assert_eq!(plan_blocks(64 * MIB, Some(32 * MIB), HEAP, ROOMY), 0);
        assert_eq!(plan_blocks(500 * MIB, Some(ROOMY), ROOMY, ROOMY), 0);
    }

    #[test]
    fn metadados_cabem_na_folga_do_kernel() {
        let free = 1 << 40;
        let n = plan_blocks(free, None, HEAP, 4 * MIB);
        assert!(n * META_PER_BLOCK <= 4 * MIB && (n + 1) * META_PER_BLOCK > 4 * MIB);
        // 8 GiB (ADR 0082, item 3) cabem em metade da folga do kernel no
        // heap padrão, de 6 MiB (`kcap`, T-888).
        const { assert!(4096 * META_PER_BLOCK <= 3 * MIB) };
    }

    #[test]
    fn blocos_vao_e_voltam_sem_alocar() {
        let blocks: Vec<_> = (1..=3).map(|i| PhysAddr(i * BLOCK_BYTES)).collect();
        let mut r = Reserve::new(blocks.clone());
        let cap = r.free.capacity();
        let mut got: Vec<_> = core::iter::from_fn(|| r.take()).collect();
        assert_eq!((r.stats(), r.take()), ((0, 3), None));
        got.sort_unstable();
        assert_eq!(got, blocks);
        assert!(!r.give(&[PhysAddr(4096)]));
        assert!(r.give(&got));
        assert_eq!((r.stats(), r.free.capacity()), ((3, 3), cap));
        assert!(!r.give(&got[..1]), "devolvido duas vezes");
        assert_eq!(r.stats(), (3, 3));
    }
}
