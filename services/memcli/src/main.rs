//! `memcli` (T-749): o aceite do despejo sob pressão na imagem. Registra no
//! `memd` um cache de blocos `LAZY` (`optimus.mem.Mem@1`), enche-o, aloca
//! memória até os quadros livres passarem do limiar baixo do kernel e
//! espera o `memd` soltar as páginas. Depois libera o lastro e confere que o
//! cache nunca devolveu dado errado e volta a encher.
//!
//! Antes disso, lê a página de contadores do kernel (T-813), que o
//! `svcmgr` lhe entrega por `kernel:stats` no manifesto.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

extern crate alloc;

mod mem_cliente;
mod paginas;
// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../surfcli/src/sessao.rs"]
mod sessao;

use alloc::vec::Vec;
use core::time::Duration;

use mem_cliente::{MemCliente, RegionKind};
use memd::cache::LazySlots;
use obcache::{BLOCK_SIZE, BlockCache};
use ostd::kabi::{Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const CACHE_VA: u64 = 0x30_0000_0000;
/// A região que o `memcli` deixa registrada ao sair (T-855).
const ORPHAN_VA: u64 = 0x31_0000_0000;
/// A região que o `memcli` toca sem registrar (T-921).
const DENIED_VA: u64 = 0x32_0000_0000;
/// Onde fica a página de contadores.
const STATS_VA: u64 = 0x2F_0000_0000;
/// Blocos do cache (1 MiB).
const BLOCKS: usize = 256;
/// Cada pedaço do lastro.
const CHUNK: u64 = 1 << 20;
/// Quanto abaixo do limiar baixo (1/8 livre) o lastro deixa a máquina. Fica
/// longe do crítico (1/32).
const MARGIN: u64 = 1 << 20;

fn block(i: u64) -> [u8; BLOCK_SIZE] {
    let mut b = [0u8; BLOCK_SIZE];
    for (j, x) in (0u64..).zip(b.iter_mut()) {
        *x = (i.wrapping_mul(7).wrapping_add(j) % 251) as u8 | 1;
    }
    b
}

/// `(certos, perdidos, errados)` entre os blocos do cache.
fn check(c: &mut BlockCache<LazySlots>) -> (usize, usize, usize) {
    let mut out = [0u8; BLOCK_SIZE];
    let (mut ok, mut lost, mut wrong) = (0, 0, 0);
    for i in 0..BLOCKS as u64 {
        if !c.read(i, &mut out) {
            lost += 1;
        } else if out == block(i) {
            ok += 1;
        } else {
            wrong += 1;
        }
    }
    (ok, lost, wrong)
}

fn fill(c: &mut BlockCache<LazySlots>) {
    for i in 0..BLOCKS as u64 {
        c.insert(i, &block(i));
    }
}

fn stats() -> Result<ostd::mem::Stats, &'static str> {
    ostd::mem::stats().map_err(|_| "sys_info")
}

/// Aloca pedaços até os quadros livres caírem abaixo do limiar baixo.
fn ballast(quota: Handle, held: &mut Vec<Handle>) -> Result<(), &'static str> {
    loop {
        let s = stats()?;
        let target = (s.total / 8).saturating_sub(MARGIN / 4096);
        if s.free < target {
            return Ok(());
        }
        let bytes = ((s.free - target + 1) * 4096).min(CHUNK);
        let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes)
            .map_err(|_| "sem cota para o lastro")?;
        held.push(obj);
    }
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.mem.Mem@1").map_err(|_| "sem o memd")?;
    let slots = LazySlots::new(quota, CACHE_VA, BLOCKS).map_err(|_| "LazySlots")?;
    let object = slots.object();
    let mut cache = BlockCache::with_slots(slots, BLOCKS);
    ostd::thread::set_exception_handler(ostd::thread::SELF, Some(ep))
        .map_err(|_| "endpoint de exceções")?;
    let mem = MemCliente::new(ep);
    let len = (BLOCKS * BLOCK_SIZE) as u64;
    let region = mem
        .manage(&mut s.buffer, object, CACHE_VA, len, RegionKind::Cache, 0)
        .map_err(|_| "chamada manage")?
        .map_err(|_| "manage recusado")?;
    fill(&mut cache);
    if check(&mut cache) != (BLOCKS, 0, 0) {
        return Err("o cache cheio devia acertar tudo");
    }
    let before = stats()?;
    let mut held = Vec::new();
    ballast(quota, &mut held)?;
    let low = stats()?;
    ostd::debug::print_fmt(format_args!(
        "memcli: {} quadros livres de {} (cache com {} páginas, lastro de {} pedaços)",
        low.free,
        low.total,
        before.lazy_committed,
        held.len()
    ));
    let mut left = low.lazy_committed;
    for _ in 0..100 {
        ostd::time::sleep(Duration::from_millis(50));
        left = stats()?.lazy_committed;
        if left <= BLOCKS as u64 / 4 {
            break;
        }
    }
    for h in held.drain(..) {
        let _ = ostd::cap::delete(h);
    }
    if left > BLOCKS as u64 / 4 {
        return Err("o memd não soltou o cache");
    }
    let (ok, lost, wrong) = check(&mut cache);
    if wrong != 0 || lost == 0 {
        return Err("o cache devia perder blocos e nunca errar");
    }
    fill(&mut cache);
    if check(&mut cache) != (BLOCKS, 0, 0) {
        return Err("o cache devia voltar a encher");
    }
    mem.unmanage(&mut s.buffer, region)
        .map_err(|_| "chamada unmanage")?
        .map_err(|_| "unmanage recusado")?;
    ostd::debug::print_fmt(format_args!(
        "memcli: despejo sob pressão ok (páginas {} -> {left}; {ok} blocos certos, {lost} perdidos, 0 errados)",
        low.lazy_committed
    ));
    denied(ep, quota)?;
    orphan(s, &mem, quota)
}

/// T-921: uma thread toca uma região que ninguém registrou; o `memd` nega, a
/// thread morre e o `svcmgr` registra o aviso.
fn denied(ep: Handle, quota: Handle) -> Result<(), &'static str> {
    let thread = ostd::thread::Builder::new()
        .exception_endpoint(ep)
        .spawn(move || {
            if let Ok(slots) = LazySlots::new(quota, DENIED_VA, 1) {
                BlockCache::with_slots(slots, 1).insert(0, &block(0));
            }
        })
        .map_err(|_| "thread da falta negada")?;
    if thread.join_status().is_ok() {
        return Err("a falta sem região devia matar a thread");
    }
    Ok(())
}

/// T-855: sai com uma região registrada e sem `unmanage`; o `memd` tem de
/// soltá-la sozinho (o `xtask` confere o prazo pelos dois `t=`).
fn orphan(s: &mut Session, mem: &MemCliente, quota: Handle) -> Result<(), &'static str> {
    let slots = LazySlots::new(quota, ORPHAN_VA, 1).map_err(|_| "LazySlots")?;
    mem.manage(
        &mut s.buffer,
        slots.object(),
        ORPHAN_VA,
        BLOCK_SIZE as u64,
        RegionKind::Anon,
        0,
    )
    .map_err(|_| "chamada manage")?
    .map_err(|_| "manage recusado")?;
    ostd::debug::print_fmt(format_args!(
        "memcli: saindo com uma região registrada (t={})",
        ostd::time::now_ns()
    ));
    Ok(())
}

/// A página de contadores chegou pelo manifesto e a CPU 0 está nela.
fn counters(s: &Session) -> Result<(), &'static str> {
    let page = sessao::kernel_cap(s, b"stats").ok_or("sem kernel:stats")?;
    let stats = ostd::stats::Stats::new(ostd::vm::SELF, page, STATS_VA)
        .map_err(|_| "página de contadores")?;
    let cpu = stats.cpu(0).ok_or("contadores da CPU 0")?;
    if cpu.on_ns == 0 {
        return Err("a CPU 0 aparece desligada");
    }
    ostd::debug::print_fmt(format_args!(
        "memcli: contadores ok ({} CPU(s))",
        stats.cpus()
    ));
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    // Com `mem:pages:` no manifesto, o teste é o das páginas de 2 MiB (T-812).
    let done = match s.boot.pages() {
        Some(h) => paginas::run(Handle::from_raw(h)),
        None => counters(&s).and_then(|()| run(&mut s)),
    };
    if let Err(e) = done {
        ostd::debug::print_fmt(format_args!("memcli: falhou: {e}"));
    }
    ostd::thread::exit()
}
