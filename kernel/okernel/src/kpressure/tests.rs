//! Testes de kernel da pressão de memória (T-360; ADR 0038, item 5).

use alloc::sync::Arc;

use kabi::Error;
use okernel::notify::Notification;

use super::{create, deliver_all, freeze, note, signal};
use crate::kcap::root_quota;
use crate::kmem;
use crate::ktest::{Outcome, Test};
use crate::ktime;

/// Testes de kernel da pressão de memória.
pub const TESTS: &[Test] = &[Test {
    name: "pressao.limiar_dispara_a_notificacao",
    run: limiar,
}];

/// Gira até `done`, com prazo largo: outra CPU pode estar no meio de uma
/// entrega e, sob TCG, a vCPU dela pode demorar a rodar de novo.
fn wait_until(done: impl Fn() -> bool) -> bool {
    let deadline = ktime::now_ns() + 5_000_000_000;
    while !done() {
        if ktime::now_ns() > deadline {
            return false;
        }
        okernel::sync::relax();
    }
    true
}

/// Entrega a mudança, espera o bit `want` e devolve a palavra: o
/// [`poll`](super::poll) de outra CPU pode ter consumido a mudança antes
/// deste [`signal`] e ainda estar a caminho da notificação.
fn signal_and_take(ntfy: &Notification, want: u64) -> u64 {
    signal();
    wait_until(|| ntfy.pending() & want != 0);
    ntfy.poll()
}

/// Aceite da T-360: cruzar o limiar baixo dispara o bit ligado à linha
/// baixa, e só ele; o `ack` com o nível ainda afirmado dispara de novo; o
/// crítico dispara o outro bit; a histerese desafirma e o `ack` deixa de
/// disparar. Os quadros livres são simulados ([`note`]) com um total fixo.
fn limiar() -> Outcome {
    const TOTAL: usize = 32_000;
    let quota = root_quota().ok_or("sem cota raiz")?;
    let used0 = quota.used();
    let ntfy = Arc::new(Notification::new(&quota).map_err(|_| "Notification")?);
    let [low, critical] = create(&quota).map_err(|_| "create")?;
    ensure!(create(&quota).err() == Some(Error::Busy));
    low.bind(Arc::clone(&ntfy), 0).map_err(|_| "bind")?;
    critical.bind(Arc::clone(&ntfy), 1).map_err(|_| "bind")?;
    let was = freeze(true);
    // Nada abaixo dos limiares.
    note(TOTAL / 2, TOTAL);
    signal();
    let first = ntfy.poll();
    // Baixo: < 1/8.
    note(TOTAL / 8 - 1, TOTAL);
    let low_only = signal_and_take(&ntfy, 0b01);
    // O `ack` com o nível afirmado dispara de novo.
    let again = low.ack().is_some();
    // Crítico: < 1/32.
    note(TOTAL / 32 - 1, TOTAL);
    let both = signal_and_take(&ntfy, 0b10);
    // Acima de 1/8 + 1/16: tudo desafirmado; o `ack` não dispara mais. Sem
    // bit para esperar, as linhas recebem o nível daqui, e não de outra CPU
    // que tenha consumido a mudança.
    note(TOTAL / 8 + TOTAL / 16 + 1, TOTAL);
    signal();
    deliver_all();
    let quiet = ntfy.poll();
    let after_ack = low.ack().is_some() || critical.ack().is_some();
    // O estado real volta antes de qualquer `ensure!`.
    freeze(was);
    let (free, total) = kmem::frame_stats();
    note(free, total);
    signal();
    info!(
        "ktest: · bits: {first:#b}, {low_only:#b}, {both:#b}, {quiet:#b}; ack de novo: {again}, depois: {after_ack}"
    );
    ensure!(first == 0 && low_only == 0b01 && again);
    // A baixa ainda mascarada; a crítica dispara.
    ensure!(both == 0b10);
    ensure!(quiet == 0 && !after_ack);
    drop((low, critical, ntfy));
    // Outra CPU no meio de uma entrega ainda segura uma referência.
    ensure!(wait_until(|| quota.used() == used0));
    // Sem as linhas, a criação volta a valer.
    let lines = create(&quota).map_err(|_| "create de novo")?;
    drop(lines);
    ensure!(wait_until(|| quota.used() == used0));
    Ok(())
}
