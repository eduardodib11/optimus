//! Reserva de páginas grandes no boot (T-811; ADR 0082, itens 2, 3 e 7).
//!
//! Depois do heap e da cota raiz e antes de tudo que fragmenta a memória, o
//! kernel tira do buddy os blocos de 2 MiB dos modelos: `paginas=<MiB>` na
//! linha de comando ou, sem ela, a RAM livre menos 192 MiB. O cálculo está
//! em [`okernel::mm::reserve`]. A cota de páginas grandes ([`quota`]) vale
//! exatamente o que a reserva tem; a cota raiz não muda, porque os metadados
//! dos objetos cabem na folga que o kernel já guarda no heap.

use alloc::sync::Arc;
use alloc::vec::Vec;

use okernel::cap::MemoryQuota;
use okernel::mm::PhysAddr;
use okernel::mm::reserve::{BLOCK_BYTES, BLOCK_ORDER, Reserve, plan_blocks};
use okernel::sync::{LockClass, SpinLock};

use crate::{kcap, kheap, kmem};

mod tests;
pub use tests::TESTS;

/// Blocos livres. Folha: com ela na mão não se aloca nem se toma o buddy.
static RESERVE: SpinLock<Reserve> = SpinLock::with_class(LockClass::Frames, Reserve::empty());

static QUOTA: SpinLock<Option<Arc<MemoryQuota>>> = SpinLock::with_class(LockClass::Object, None);

/// Fração da folga do kernel no heap que os metadados podem ocupar (1/2).
const META_SHIFT: u32 = 1;

/// Separa os blocos e cria a cota deles. Chamar uma vez, depois de
/// [`kcap::init`] e antes de partir os APs e o `root`.
pub fn init(cmdline: &str) {
    let wanted = okernel::log::option(cmdline, "paginas")
        .and_then(|v| v.parse::<u64>().ok())
        .map(|mib| mib.saturating_mul(1 << 20));
    let (limit, used) = kheap::usage();
    let promised = kcap::root_quota().map_or(0, |q| q.limit());
    let spare = limit.saturating_sub(used).saturating_sub(promised) >> META_SHIFT;
    let free = kmem::frame_stats().0 as u64 * okernel::mm::FRAME_SIZE;
    let count = plan_blocks(free, wanted, limit, spare);
    let reserve = set_aside(count);
    let blocks = reserve.stats().1 as u64;
    *RESERVE.lock() = reserve;
    *QUOTA.lock() = Some(MemoryQuota::pages(blocks * BLOCK_BYTES));
    info!(
        "okernel: reserva de {} MiB em páginas de 2 MiB",
        blocks * (BLOCK_BYTES >> 20)
    );
    if let Some(w) = wanted
        && w / BLOCK_BYTES > blocks
    {
        warn!("okernel: paginas={} não cabe nesta máquina", w >> 20);
    }
}

/// Até `count` blocos do buddy; menos, se a memória já nasceu em pedaços.
fn set_aside(count: u64) -> Reserve {
    let mut blocks = Vec::new();
    let count = usize::try_from(count).unwrap_or(0);
    if blocks.try_reserve_exact(count).is_err() {
        error!("okernel: heap sem espaço para a lista da reserva");
        return Reserve::empty();
    }
    blocks.extend(core::iter::from_fn(|| kmem::set_aside(BLOCK_ORDER)).take(count));
    Reserve::new(blocks)
}

/// A cota de páginas grandes do kernel, com o tamanho da reserva; `None`
/// antes de [`init`].
pub fn quota() -> Option<Arc<MemoryQuota>> {
    QUOTA.lock().clone()
}

/// Blocos livres e ao todo.
pub fn stats() -> (usize, usize) {
    RESERVE.lock().stats()
}

/// Tira um bloco da reserva, sem zerar.
pub fn take() -> Option<PhysAddr> {
    RESERVE.lock().take()
}

/// Devolve `blocks` à reserva.
pub fn give(blocks: &[PhysAddr]) {
    if !RESERVE.lock().give(blocks) {
        error!("okernel: bloco estranho devolvido à reserva de páginas grandes");
    }
}
