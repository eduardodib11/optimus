//! Página de contadores do kernel vista do anel 3 (T-813; ADR 0089).

use core::time::Duration;

use ostd::kabi::Error;
use ostd::kabi::vm::{PAGE_SIZE, WRITE};
use ostd::stats::Stats;
use ostd::time::{now_ns, sleep};
use ostd::vm::{Mapping, SELF};

use crate::{Ctx, Outcome};

/// Onde os testes mapeiam a página.
const PAGE_VA: u64 = 0x7300_0000;

/// Tempo ocioso somado de todas as CPUs até agora.
fn idle(s: &Stats) -> Option<u64> {
    (0..s.cpus())
        .map(|c| Some(s.cpu(c)?.idle_at(now_ns())))
        .sum()
}

/// A tabela de partida traz a página; dormindo, alguma CPU fica ociosa, e o
/// relógio e as trocas de contexto dela andam.
pub fn andam(ctx: &Ctx) -> Outcome {
    let page = ctx.stats.ok_or("sem a página na tabela de partida")?;
    let s = Stats::new(SELF, page, PAGE_VA).map_err(|_| "mapear a página")?;
    if s.cpus() == 0 || s.cpu(s.cpus()).is_some() {
        return Err("quantidade de CPUs");
    }
    let sum = |s: &Stats| -> Option<(u64, u64)> {
        (0..s.cpus()).try_fold((0, 0), |(on, sw), c| {
            let r = s.cpu(c)?;
            Some((on + r.on_ns, sw + r.switches))
        })
    };
    let (idle0, sum0, t0) = (idle(&s), sum(&s), now_ns());
    sleep(Duration::from_millis(100));
    let (idle1, sum1, t1) = (idle(&s), sum(&s), now_ns());
    let (idle0, idle1) = idle0.zip(idle1).ok_or("registro ilegível")?;
    let (sum0, sum1) = sum0.zip(sum1).ok_or("registro ilegível")?;
    ostd::debug::print_fmt(format_args!(
        "utest: · {} CPU(s): {} ms ociosos em {} ms, {} trocas",
        s.cpus(),
        idle1.saturating_sub(idle0) / 1_000_000,
        (t1 - t0) / 1_000_000,
        sum1.1.saturating_sub(sum0.1)
    ));
    if idle1.saturating_sub(idle0) < 50_000_000 {
        return Err("100 ms dormindo sem tempo ocioso");
    }
    if sum1.0 <= sum0.0 || sum1.1 <= sum0.1 {
        return Err("tempo ligado ou trocas parados");
    }
    Ok(())
}

/// O kernel recusa mapear a página para escrita.
pub fn so_leitura(ctx: &Ctx) -> Outcome {
    let page = ctx.stats.ok_or("sem a página na tabela de partida")?;
    match Mapping::new(SELF, page, PAGE_VA, PAGE_SIZE, WRITE) {
        Err(Error::AccessDenied) => Ok(()),
        Err(_) => Err("erro inesperado"),
        Ok(_) => Err("página mapeada para escrita"),
    }
}
