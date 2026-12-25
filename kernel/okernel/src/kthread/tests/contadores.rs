//! Aceite da T-813: os contadores de uma CPU ocupada e de outra ociosa
//! (ADR 0089, item 1).

use core::sync::atomic::Ordering;

use kabi::stats::CpuStats;
use kabi::vm::{PAGE_SIZE, WRITE};
use okernel::vm::vm_map;

use super::super::{UserEntry, start_on};
use super::smp::{LIMIT, MS, gone, wait_for};
use super::{DATA_VA, Page, delete, pin, process, settled, thread, user_symbol};
use crate::kcap::root_quota;
use crate::kstats::tests::read;
use crate::ktest::Outcome;
use crate::{ksmp, ktime};

unsafe extern "C" {
    static user_spin_flag: u8;
}

/// Onde a thread que gira mapeia a página com o pedido de parar.
const SPIN_VA: u64 = 0x70_0000;
/// Janela da medida.
const WINDOW: u64 = 500 * MS;

/// Tempo ocioso entre `a` (em `t0`) e `b` (em `t1`), em milésimos.
fn idle_share(a: &CpuStats, t0: u64, b: &CpuStats, t1: u64) -> u64 {
    (b.idle_at(t1) - a.idle_at(t0)) * 1000 / (t1 - t0).max(1)
}

/// Uma thread gira no último AP enquanto a outra CPU (outro AP, ou o BSP com
/// só duas) não tem o que fazer: a primeira não ganha tempo ocioso e a
/// segunda passa quase a janela toda nele.
pub fn ocupada_e_ociosa() -> Outcome {
    let online = ksmp::start::online_count();
    if online < 2 {
        info!("ktest: · só uma CPU; nada a comparar");
        return Ok(());
    }
    let busy = u32::try_from(online - 1).map_err(|_| "id")?;
    let free = usize::from(online > 2);
    let quota = root_quota().ok_or("sem cota raiz")?;
    let used0 = quota.used();
    {
        let proc = process(1)?;
        let stop = Page::new(&proc)?;
        ensure!(vm_map(&proc.aspace, &stop.cap, SPIN_VA, 0, PAGE_SIZE, WRITE).is_ok());
        let (handle, spinner) = thread(&proc)?;
        pin(&spinner, busy)?;
        let entry = UserEntry {
            rip: user_symbol(&raw const user_spin_flag),
            rsp: DATA_VA + PAGE_SIZE,
            args: [SPIN_VA, 0, 0],
        };
        let before = read(busy as usize).ok_or("sem registro")?;
        ensure!(start_on(&spinner, &entry, busy).is_ok());
        let running = wait_for(LIMIT, || stop.word(1).load(Ordering::Acquire) == 1);
        let sample = || Some((read(busy as usize)?, read(free)?, ktime::now_ns()));
        let first = sample();
        let _ = wait_for(WINDOW, || false);
        let last = sample();
        stop.word(0).store(1, Ordering::Release);
        ensure!(running && wait_for(LIMIT, || gone(&spinner)));
        // De volta ao ocioso, ela publica as duas trocas da thread.
        ensure!(wait_for(LIMIT, || read(busy as usize)
            .is_some_and(|s| s.idle && s.switches >= before.switches + 2)));
        let ((b0, f0, t0), (b1, f1, t1)) = first.zip(last).ok_or("sem registro")?;
        let (busy_share, free_share) = (idle_share(&b0, t0, &b1, t1), idle_share(&f0, t0, &f1, t1));
        info!(
            "ktest: · em {} ms: cpu{busy} ocupada com {busy_share}‰ ociosos, cpu{free} livre com {free_share}‰",
            (t1 - t0) / MS
        );
        ensure!(!b0.idle && !b1.idle && busy_share == 0);
        // Folga para o TCG, em que cada tick do ocioso custa caro.
        ensure!((700..=1000).contains(&free_share));
        drop(spinner);
        delete(&proc, &[handle, stop.handle])?;
    }
    ensure!(settled(&quota, used0));
    Ok(())
}
