//! Boot de prova (T-555; ADR 0057, itens 10 a 12): até quando um slot ainda
//! não confirmado tem para se confirmar e o que o kernel faz com os bits da
//! `kernel:boot`.

use kabi::boot::{BOOT_CONFIRMED, BOOT_REBOOT, BootOrigin};

use crate::log::option;
use crate::time::NS_PER_SEC;

/// Prazo do boot de prova sem `prova=` na linha de comando, em segundos.
pub const TRIAL_SECS: u64 = 180;

/// Instante em que o boot de `origin`, começado em `now`, vence sem
/// confirmação; `None` se não há prazo: fora de um slot, slot já confirmado
/// ou resgate (`rescue` na linha de comando).
///
/// `prova=<segundos>` na linha de comando, que vem do manifesto do slot,
/// ajusta o prazo; zero ou ilegível vale [`TRIAL_SECS`].
#[must_use]
pub fn deadline(origin: &BootOrigin, cmdline: &str, now: u64) -> Option<u64> {
    let rescue = cmdline.split_ascii_whitespace().any(|w| w == "rescue");
    if !origin.by_slot() || !origin.trial || rescue {
        return None;
    }
    let secs = option(cmdline, "prova")
        .and_then(|s| s.parse().ok())
        .filter(|&s| s != 0)
        .unwrap_or(TRIAL_SECS);
    Some(now.saturating_add(secs.saturating_mul(NS_PER_SEC)))
}

/// O que fazer com o boot em curso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nada mudou.
    Wait,
    /// O boot foi confirmado: não há mais prazo.
    Confirmed,
    /// O sistema pediu o reinício.
    Reboot,
    /// O prazo venceu sem confirmação: reiniciar.
    Expired,
}

/// Decide com os `bits` já sinalizados na `kernel:boot`, que ninguém consome:
/// confirmado uma vez, confirmado até o fim.
#[must_use]
pub fn verdict(bits: u64, deadline: Option<u64>, now: u64) -> Verdict {
    if bits & BOOT_REBOOT != 0 {
        Verdict::Reboot
    } else if bits & BOOT_CONFIRMED != 0 {
        Verdict::Confirmed
    } else if deadline.is_some_and(|d| now >= d) {
        Verdict::Expired
    } else {
        Verdict::Wait
    }
}

#[cfg(test)]
mod tests;
