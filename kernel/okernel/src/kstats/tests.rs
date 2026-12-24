//! Testes de kernel da página de contadores (T-813; ADR 0089). O aceite com
//! uma CPU ocupada e outra ociosa está em `kthread::tests::contadores`.

use core::sync::atomic::{Ordering, fence};

use kabi::Rights;
use kabi::stats::{CpuStats, MAGIC, MAX_RECORDS, OFF_COUNT, VERSION};

use super::{capability, page};
use crate::arch::x86_64::{cpu, percpu};
use crate::ktest::{Outcome, Test};
use crate::{ksmp, ktime};

/// Testes de kernel da página de contadores.
pub const TESTS: &[Test] = &[
    Test {
        name: "contadores.pagina_so_de_leitura",
        run: pagina,
    },
    Test {
        name: "contadores.ocioso_so_no_hlt",
        run: so_no_hlt,
    },
];

const MS: u64 = 1_000_000;

/// O registro da CPU `cpu`, inteiro: relê enquanto a escrita estiver no meio.
pub fn read(cpu: usize) -> Option<CpuStats> {
    let r = page()?.records.get(cpu)?;
    loop {
        let seq = r.seq.load(Ordering::Acquire);
        let stats = CpuStats {
            idle: r.idle.load(Ordering::Relaxed) != 0,
            idle_ns: r.idle_ns.load(Ordering::Relaxed),
            on_ns: r.on_ns.load(Ordering::Relaxed),
            switches: r.switches.load(Ordering::Relaxed),
        };
        fence(Ordering::Acquire);
        if seq.is_multiple_of(2) && r.seq.load(Ordering::Relaxed) == seq {
            return Some(stats);
        }
        core::hint::spin_loop();
    }
}

fn pagina() -> Outcome {
    let cap = capability().ok_or("sem página")?;
    ensure!(cap.rights == Rights::READ | Rights::MAP);
    let head = &page().ok_or("sem página")?.header;
    let word = |i: usize| head[i].load(Ordering::Relaxed);
    ensure!(word(0) == MAGIC && word(1) == VERSION);
    ensure!(word(OFF_COUNT / 4) as usize == ksmp::count().min(MAX_RECORDS));
    ensure!((3..head.len()).all(|i| word(i) == 0));
    // Toda CPU ligada tem registro, mesmo sem nunca ter dormido.
    let on = |cpu| read(cpu).is_some_and(|s| s.on_ns != 0);
    ensure!((0..ksmp::count().min(MAX_RECORDS)).all(|c| on(c) == ksmp::start::is_online(c)));
    Ok(())
}

/// O BSP girando não acumula tempo ocioso; dormindo em `hlt`, acumula.
fn so_no_hlt() -> Outcome {
    let me = percpu::cpu_id() as usize;
    let idle = || read(me).map(|s| s.idle_at(ktime::now_ns()));
    let a = idle().ok_or("sem registro")?;
    let until = ktime::now_ns() + 20 * MS;
    while ktime::now_ns() < until {
        ksmp::ipi::poll();
        core::hint::spin_loop();
    }
    let b = idle().ok_or("sem registro")?;
    let t0 = ktime::now_ns();
    while ktime::now_ns() < t0 + 100 * MS {
        ktime::arm_by(ktime::now_ns() + 10 * MS);
        cpu::wait_for_interrupt();
    }
    let slept = ktime::now_ns() - t0;
    let c = idle().ok_or("sem registro")?;
    let s = read(me).ok_or("sem registro")?;
    info!(
        "ktest: · girando: {} us ociosos; em hlt por {} us: {} us ociosos",
        (b - a) / 1000,
        slept / 1000,
        (c - b) / 1000
    );
    ensure!(a == b);
    ensure!(c > b && c - b <= slept && c - b >= slept / 2);
    ensure!(!s.idle && s.on_ns <= ktime::now_ns() && s.on_ns >= t0);
    Ok(())
}
