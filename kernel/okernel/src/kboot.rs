//! O boot por slot do lado do kernel (T-555; ADR 0057, itens 9 a 12).
//!
//! O kernel cria a `kernel:boot`, uma `Notification` cuja única capability,
//! só com `SIGNAL`, chega ao `root` pela tabela de partida e dele ao
//! `svcmgr`. Cada disparo do timer, em qualquer CPU, olha os bits dela e o
//! prazo do boot de prova ([`tick`]): assim nem uma thread de usuário em laço
//! na maior prioridade segura o reinício. Só um kernel travado com as
//! interrupções desligadas escapa, em todas as CPUs ao mesmo tempo.
//!
//! Fora do boot por slot (a imagem de desenvolvimento), nada disto existe, e
//! o fim do `root` desliga a máquina como sempre.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use kabi::boot::{BootInfo, SLOT_A};
use kabi::{Error, Rights};
use okernel::cap::{Cap, MemoryQuota, Object};
use okernel::notify::Notification;
use okernel::sync::{LockClass, SpinLock};
use okernel::time::NS_PER_SEC;
use okernel::trial::{Verdict, deadline, verdict};

use crate::arch::x86_64::{QemuExit, qemu_exit, reset};
use crate::ktest::{Outcome, Test};
use crate::ktime;

/// O sistema partiu de um slot.
static BY_SLOT: AtomicBool = AtomicBool::new(false);
/// Quando o boot de prova vence, em ns ([`NEVER`]: sem prazo).
static DEADLINE: AtomicU64 = AtomicU64::new(NEVER);
const NEVER: u64 = u64::MAX;
/// A confirmação já foi para o log.
static CONFIRMED: AtomicBool = AtomicBool::new(false);
static NOTIFICATION: SpinLock<Option<Arc<Notification>>> =
    SpinLock::with_class(LockClass::Object, None);

/// O sistema partiu de um slot, e não da imagem de desenvolvimento.
pub fn by_slot() -> bool {
    BY_SLOT.load(Ordering::Relaxed)
}

/// Guarda de onde o sistema partiu. No boot, com a `BootInfo` já conferida.
pub fn init(info: &BootInfo) {
    BY_SLOT.store(info.origin().by_slot(), Ordering::Relaxed);
}

/// Começa a contar o prazo do boot de prova, se este for um. No boot, com o
/// relógio já calibrado.
pub fn arm(info: &BootInfo, cmdline: &str) {
    let origin = info.origin();
    if !origin.by_slot() {
        return;
    }
    let now = ktime::now_ns();
    let until = deadline(&origin, cmdline, now);
    DEADLINE.store(until.unwrap_or(NEVER), Ordering::Relaxed);
    let slot = if origin.slot == SLOT_A {
        "sys-a"
    } else {
        "sys-b"
    };
    info!(
        "okernel: boot {} por {slot}, optboot {}",
        origin.number, origin.optboot
    );
    if let Some(until) = until {
        let secs = (until - now) / NS_PER_SEC;
        info!("okernel: boot de prova: {secs} s para a confirmação");
    }
}

/// Cria a `kernel:boot`, cobrada de `quota`, e devolve a capability do
/// `root`; `None` fora do boot por slot.
///
/// # Errors
///
/// [`Error::QuotaExceeded`] sem cota.
pub fn capability(quota: &Arc<MemoryQuota>) -> Result<Option<Cap>, Error> {
    if !by_slot() {
        return Ok(None);
    }
    let ntfy = Arc::new(Notification::new(quota)?);
    *NOTIFICATION.lock() = Some(Arc::clone(&ntfy));
    Ok(Some(Cap {
        object: Object::Notification(ntfy),
        // Sem `WAIT`: ninguém consome os bits que o kernel espera.
        rights: Rights::SIGNAL,
        badge: 0,
    }))
}

/// Disparo do timer desta CPU, sem trava na mão: reinicia a máquina se o
/// sistema pediu ou se o boot de prova venceu.
pub fn tick() {
    if !by_slot() {
        return;
    }
    let ntfy = NOTIFICATION.lock().clone();
    let bits = ntfy.map_or(0, |n| n.pending());
    let until = Some(DEADLINE.load(Ordering::Relaxed)).filter(|&d| d != NEVER);
    match verdict(bits, until, ktime::now_ns()) {
        Verdict::Wait => {}
        Verdict::Confirmed => {
            if !CONFIRMED.swap(true, Ordering::Relaxed) {
                info!("okernel: boot confirmado");
            }
        }
        Verdict::Reboot => {
            info!("okernel: reinício pedido pelo sistema");
            reset()
        }
        Verdict::Expired => {
            error!("okernel: boot de prova sem confirmação no prazo; reiniciando");
            reset()
        }
    }
}

/// O sistema terminou. Num slot a máquina reinicia (ADR 0057, item 12); na
/// imagem de desenvolvimento, desliga com `code`.
pub fn end(code: QemuExit) -> ! {
    if by_slot() {
        // O reinício pedido logo antes do fim pode não ter visto um disparo.
        tick();
        error!("okernel: o sistema terminou sozinho; reiniciando");
        reset()
    }
    info!("okernel: desligando");
    qemu_exit(code)
}

/// Testes de kernel do boot por slot; os do prazo estão em
/// [`okernel::trial`], e os reinícios, no `cargo xtask test slot`.
pub const TESTS: &[Test] = &[
    Test {
        name: "boot.sys_info_da_partida",
        run: sys_info_da_partida,
    },
    Test {
        name: "boot.sem_slot_sem_kernel_boot",
        run: sem_slot_sem_kernel_boot,
    },
];

/// A `sys_info` de boot diz o que o optboot pôs na `BootInfo`; os testes
/// rodam na imagem de desenvolvimento, sem slot.
fn sys_info_da_partida() -> Outcome {
    use kabi::boot::BootOrigin;
    use kabi::sched::SYS_INFO_BOOT;
    let info = crate::bootinfo::get().ok_or("BootInfo ausente")?;
    let words = crate::kthread::sys_info(SYS_INFO_BOOT, 0).map_err(|_| "sys_info(7) falhou")?;
    let origin = BootOrigin::from_words(words);
    ensure!(origin == info.origin());
    ensure!(!origin.by_slot() && !origin.trial && origin.number == 0);
    ensure!(origin.optboot >= 1);
    ensure!(crate::kthread::sys_info(SYS_INFO_BOOT, 1) == Err(Error::InvalidArgument));
    Ok(())
}

/// A imagem de desenvolvimento não tem `kernel:boot`: ninguém nela reinicia a
/// máquina.
fn sem_slot_sem_kernel_boot() -> Outcome {
    let quota = crate::kcap::root_quota().ok_or("root_quota")?;
    ensure!(matches!(capability(&quota), Ok(None)));
    Ok(())
}
