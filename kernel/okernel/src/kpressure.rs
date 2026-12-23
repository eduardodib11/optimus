//! Pressão de memória como dois `Interrupt`s sintéticos (T-360; ADR 0038,
//! item 5).
//!
//! O alocador de frames ([`crate::kmem`]) só marca, com a trava dele na
//! mão, que o buddy mudou ([`touch`], um atômico). O recálculo dos níveis
//! (com os livres do buddy e dos caches por CPU) e a sinalização ficam para
//! um ponto sem travas, [`poll`]: a volta ao usuário e a espera ociosa. Cada nível é
//! uma linha de nível: afirmada, dispara e fica mascarada até `irq_ack`, e
//! um `ack` com ela ainda afirmada dispara de novo.
//!
//! Várias CPUs passam por [`poll`] ao mesmo tempo. O recálculo é serializado
//! por [`FROZEN`], para uma contagem velha dos livres não valer por último; a
//! entrega não é, mas cada linha lê o nível atual com a trava dela na mão
//! ([`Interrupt::sync_level`]), então a última entrega traz o nível mais novo.
//!
//! O kernel cria as linhas ([`create`]); elas chegam ao `root` pela tabela
//! de handles de partida (ADR 0036, item 5; T-355), que as passa a quem tem
//! `kernel:mem-pressure` no manifesto.

use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicBool, Ordering};

use kabi::Error;
use okernel::cap::MemoryQuota;
use okernel::mm::pressure::Pressure;
use okernel::notify::Interrupt;
use okernel::sync::{LockClass, SpinLock};

use crate::kthread;

mod tests;
pub use tests::TESTS;

static STATE: Pressure = Pressure::new();

/// O buddy mudou desde o último recálculo.
static DIRTY: AtomicBool = AtomicBool::new(true);

/// Trava do recálculo (da contagem dos livres à troca dos níveis). Com
/// `true`, os testes simulam os quadros livres: sem recálculo pelo buddy.
static FROZEN: SpinLock<bool> = SpinLock::with_class(LockClass::Object, false);

static LINES: SpinLock<[Option<Weak<Interrupt>>; 2]> =
    SpinLock::with_class(LockClass::Object, [None, None]);

/// Cria as linhas baixa e crítica (nessa ordem), cobradas de `quota`. Os
/// "vetores" 0 e 1 só as identificam: não há IRQ de hardware por trás.
///
/// # Errors
///
/// [`Error::Busy`] se as linhas já existem; [`Error::QuotaExceeded`] sem
/// cota.
pub fn create(quota: &Arc<MemoryQuota>) -> Result<[Arc<Interrupt>; 2], Error> {
    let mut lines = LINES.lock();
    if lines.iter().flatten().any(|w| w.strong_count() > 0) {
        return Err(Error::Busy);
    }
    let made = [
        Arc::new(Interrupt::new(quota, 0)?),
        Arc::new(Interrupt::new(quota, 1)?),
    ];
    *lines = made.each_ref().map(|i| Some(Arc::downgrade(i)));
    drop(lines);
    // O estado atual vale para as linhas novas.
    for (level, irq) in made.iter().enumerate() {
        deliver(irq, level);
    }
    Ok(made)
}

/// O buddy mudou: [`poll`] recalcula os níveis.
pub fn touch() {
    DIRTY.store(true, Ordering::Relaxed);
}

/// Recalcula os níveis com `free` de `total` quadros livres.
pub fn note(free: usize, total: usize) {
    STATE.update(free, total);
}

/// Liga ou desliga o recálculo pelo buddy (testes); devolve o anterior. Na
/// volta, nenhum recálculo de outra CPU está no meio.
pub fn freeze(on: bool) -> bool {
    core::mem::replace(&mut *FROZEN.lock(), on)
}

fn deliver(irq: &Interrupt, level: usize) {
    if let Some((ntfy, bits)) = irq.sync_level(|| STATE.asserted(level))
        && let Some((thread, word)) = ntfy.signal(bits)
    {
        kthread::wake(thread, word);
    }
}

/// Ponto sem travas: recalcula os níveis se o buddy mudou e entrega às
/// linhas a mudança, se houver. Sem nada novo, custa duas leituras.
pub fn poll() {
    if DIRTY.load(Ordering::Relaxed) {
        let frozen = FROZEN.lock();
        if !*frozen && DIRTY.swap(false, Ordering::AcqRel) {
            let (free, total) = crate::kmem::frame_stats();
            note(free, total);
        }
    }
    signal();
}

/// Entrega às linhas a mudança de nível, se houver. Volta sem esperar uma
/// entrega que outra CPU já começou.
pub fn signal() {
    if STATE.take() {
        deliver_all();
    }
}

fn deliver_all() {
    let lines = LINES.lock().clone();
    for (level, line) in lines.iter().enumerate() {
        if let Some(irq) = line.as_ref().and_then(Weak::upgrade) {
            deliver(&irq, level);
        }
    }
}
