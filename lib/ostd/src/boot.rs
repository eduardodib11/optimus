//! O boot por slot visto do usuário (T-555; ADR 0057, itens 9 e 10): de onde
//! o sistema partiu, por `sys_info`, e os recados da `kernel:boot`, que só o
//! `svcmgr` tem.

use kabi::boot::{BOOT_CONFIRMED, BOOT_REBOOT, BootOrigin};
use kabi::{Error, Handle, Syscall};

use crate::cap::ntfy_signal;
use crate::sys::syscall;

/// Slot, número do boot, se é de prova e versão do `optboot` (`sys_info` com
/// `SYS_INFO_BOOT`).
///
/// # Errors
///
/// Os do kernel.
pub fn origin() -> Result<BootOrigin, Error> {
    let args = [kabi::sched::SYS_INFO_BOOT, 0, 0, 0, 0, 0];
    syscall(Syscall::SysInfo, args).map(BootOrigin::from_words)
}

/// Este boot partiu de um slot? Se o kernel não responde, não.
#[must_use]
pub fn by_slot() -> bool {
    origin().is_ok_and(|o| o.by_slot())
}

/// Confirma o boot na `kernel:boot`: o prazo do boot de prova deixa de valer.
///
/// # Errors
///
/// Os do kernel (`AccessDenied` sem `SIGNAL`).
pub fn confirm(kernel_boot: Handle) -> Result<(), Error> {
    ntfy_signal(kernel_boot, BOOT_CONFIRMED)
}

/// Pede na `kernel:boot` o reinício da máquina, que vem no próximo disparo do
/// timer, sem desligar serviço nenhum.
///
/// # Errors
///
/// Os do kernel (`AccessDenied` sem `SIGNAL`).
pub fn reboot(kernel_boot: Handle) -> Result<(), Error> {
    ntfy_signal(kernel_boot, BOOT_REBOOT)
}
