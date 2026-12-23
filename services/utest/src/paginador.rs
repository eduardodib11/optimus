//! Testes do `memd` (T-361; ADR 0038, item 3): o tratador de faltas roda na
//! thread do teste e atende as faltas de uma thread cliente do mesmo
//! processo, que tem o endpoint dele como endpoint de exceções.

#![allow(
    clippy::cast_possible_truncation,
    reason = "índices pequenos em x86-64"
)]
use memd::{Decision, Denial, Kind, MemError, NULL_LIMIT, Pager, Pressure};
use ostd::cap::{create, delete, mint};
use ostd::kabi::exit::CAUSE_FAULTED;
use ostd::kabi::fault::PAGE_FAULT;
use ostd::kabi::vm::{LAZY, PAGE_SIZE, WRITE};
use ostd::kabi::{ObjectType, Rights};
use ostd::mem;
use ostd::thread::Builder;
use ostd::vm::{Mapping, SELF};

use crate::{Ctx, Outcome, child_quota};

/// Badge do endpoint de exceções: o `id` do "processo" cliente.
const OWNER: u64 = 0x2a;
/// Onde o objeto gerenciado é mapeado.
const VA: u64 = 0x2_0000_0000;
/// Onde o teste de acesso inválido mapeia o objeto dele: o cliente morre
/// sem desmapear, então o teste desmapeia depois do `join`.
const VA_INVALID: u64 = 0x3_0000_0000;
/// Heap gerenciado de 64 MiB.
const HEAP: u64 = 64 << 20;
/// Páginas tocadas, uma a cada MiB.
const TOUCHED: u64 = 64;

/// Endpoint, `Reply` e a capability de envio com o badge do cliente.
struct Wire {
    ep: ostd::kabi::Handle,
    reply: ostd::kabi::Handle,
    exc: ostd::kabi::Handle,
}

impl Wire {
    fn new(ctx: &Ctx) -> Result<Self, &'static str> {
        let ep = create(ctx.quota, ObjectType::Endpoint, 0).map_err(|_| "create(ep)")?;
        let reply = create(ctx.quota, ObjectType::Reply, 0).map_err(|_| "create(reply)")?;
        let exc = mint(ep, Rights::SEND, OWNER, None).map_err(|_| "mint")?;
        Ok(Self { ep, reply, exc })
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        let _ = (delete(self.exc), delete(self.ep), delete(self.reply));
    }
}

/// Aceite da T-361: um heap de 64 MiB tocado esparsamente consome só as
/// páginas tocadas, e o conteúdo escrito volta na leitura.
pub fn heap_esparso(ctx: &Ctx) -> Outcome {
    let q = child_quota(ctx, 4 << 20)?;
    let obj = mem::create_lazy(q, HEAP).map_err(|_| "create_lazy")?;
    let verdict = heap_com(ctx, obj);
    let _ = (delete(obj), delete(q));
    verdict
}

fn heap_com(ctx: &Ctx, obj: ostd::kabi::Handle) -> Outcome {
    let mut map = Mapping::new(SELF, obj, VA, HEAP, WRITE | LAZY).map_err(|_| "vm_map")?;
    let wire = Wire::new(ctx)?;
    let mut pager = Pager::new();
    let owner = memd::owner_of(OWNER);
    pager
        .manage(owner, obj, VA, HEAP, Kind::Heap)
        .map_err(|_| "manage")?;
    if pager.manage(owner, obj, VA + PAGE_SIZE, PAGE_SIZE, Kind::Anon)
        != Err(MemError::InvalidArgument)
    {
        return Err("manage sobreposto devia dar InvalidArgument");
    }
    let before = mem::stats().map_err(|_| "sys_info(3)")?.lazy_committed;
    let client = Builder::new()
        .exception_endpoint(wire.exc)
        .spawn(move || {
            let bytes = map.bytes_mut().expect("gravável");
            let step = (HEAP / TOUCHED) as usize;
            for i in 0..TOUCHED as usize {
                bytes[i * step + 8] = i as u8;
            }
            (0..TOUCHED as usize).all(|i| bytes[i * step + 8] == i as u8)
        })
        .map_err(|_| "spawn")?;
    memd::serve(&mut pager, wire.ep, wire.reply, 0, |p| {
        p.served + p.denied >= TOUCHED
    })
    .map_err(|_| "serve")?;
    let ok = client.join().map_err(|_| "o cliente morreu")?;
    let after = mem::stats().map_err(|_| "sys_info(3)")?.lazy_committed;
    if !ok {
        return Err("o conteúdo não voltou");
    }
    if pager.served != TOUCHED || pager.denied != 0 {
        return Err("o memd devia atender exatamente as páginas tocadas");
    }
    let used = after.saturating_sub(before);
    ostd::debug::print_fmt(format_args!(
        "utest: memd: heap de 64 MiB, {TOUCHED} páginas tocadas, {used} comprometidas"
    ));
    if !(TOUCHED..=TOUCHED + 8).contains(&used) {
        return Err("o heap esparso comprometeu páginas demais");
    }
    Ok(())
}

/// Acesso fora das regiões encerra a thread (`Faulted`, vetor 14), e as
/// regras de negação valem para nulo, proteção e execução.
pub fn acesso_invalido_encerra(ctx: &Ctx) -> Outcome {
    let q = child_quota(ctx, 1 << 20)?;
    let obj = mem::create_lazy(q, 2 * PAGE_SIZE).map_err(|_| "create_lazy")?;
    let verdict = invalido_com(ctx, obj);
    let _ = (delete(obj), delete(q));
    verdict
}

fn invalido_com(ctx: &Ctx, obj: ostd::kabi::Handle) -> Outcome {
    let mut map =
        Mapping::new(SELF, obj, VA_INVALID, 2 * PAGE_SIZE, WRITE | LAZY).map_err(|_| "vm_map")?;
    let wire = Wire::new(ctx)?;
    let mut pager = Pager::new();
    let owner = memd::owner_of(OWNER);
    // Só a primeira página é gerenciada; a segunda fica fora.
    pager
        .manage(owner, obj, VA_INVALID, PAGE_SIZE, Kind::Stack)
        .map_err(|_| "manage")?;
    let rules = [
        (0x10, 0b110, Denial::Null),
        (VA_INVALID, 0b111, Denial::Protection),
        (VA_INVALID, 0b1_0100, Denial::Exec),
        (VA_INVALID + PAGE_SIZE, 0b110, Denial::Unmanaged),
    ];
    for (addr, err, want) in rules {
        if pager.decide(owner, PAGE_FAULT, err, addr) != Decision::Deny(want) {
            return Err("regra de negação errada");
        }
    }
    if pager.decide(owner, 6, 0, VA_INVALID) != Decision::Deny(Denial::NotPageFault)
        || pager.decide(owner + 1, PAGE_FAULT, 0b110, VA_INVALID)
            != Decision::Deny(Denial::Unmanaged)
        || NULL_LIMIT != 0x1_0000
    {
        return Err("exceção comum ou outro processo deviam ser negados");
    }
    let client = Builder::new()
        .exception_endpoint(wire.exc)
        .spawn(move || {
            let bytes = map.bytes_mut().expect("gravável");
            bytes[0] = 1;
            bytes[PAGE_SIZE as usize] = 2;
        })
        .map_err(|_| "spawn")?;
    memd::serve(&mut pager, wire.ep, wire.reply, 0, |p| p.denied >= 1).map_err(|_| "serve")?;
    let joined = client.join_status();
    let _ = ostd::vm::unmap(SELF, VA_INVALID, 2 * PAGE_SIZE);
    match joined {
        Err(d)
            if d.cause == CAUSE_FAULTED
                && d.code == PAGE_FAULT
                && d.aux == VA_INVALID + PAGE_SIZE => {}
        _ => return Err("o cliente devia morrer Faulted no endereço fora da região"),
    }
    if pager.served != 1
        || pager.last_denial.map(|(_, a, d)| (a, d))
            != Some((VA_INVALID + PAGE_SIZE, Denial::Unmanaged))
    {
        return Err("contagem do memd errada");
    }
    Ok(())
}

/// Onde o teste de compressão mapeia o objeto para o cliente e a visão
/// `RAW` do `memd`.
const VA_PACKED: u64 = 0x4_0000_0000;
const VA_RAW: u64 = 0x5_0000_0000;

/// Aceite da T-364: uma carga que excede a cota física em 1,5× roda até o
/// fim sem OOM (o `memd` despeja comprimindo e restaura na falta), com a
/// razão de compressão e a latência de falta no relatório.
pub fn comprimida_1_5x(ctx: &Ctx) -> Outcome {
    const QUOTA: u64 = 1 << 20;
    let q = child_quota(ctx, QUOTA)?;
    let len = QUOTA + QUOTA / 2;
    let obj = mem::create_lazy(q, len).map_err(|_| "create_lazy")?;
    let verdict = comprimida_com(ctx, obj, len);
    let _ = (delete(obj), delete(q));
    verdict
}

fn comprimida_com(ctx: &Ctx, obj: ostd::kabi::Handle, len: u64) -> Outcome {
    use alloc::sync::Arc;
    use core::sync::atomic::{AtomicBool, Ordering};
    let mut map = Mapping::new(SELF, obj, VA_PACKED, len, WRITE | LAZY).map_err(|_| "vm_map")?;
    let wire = Wire::new(ctx)?;
    let mut pager = Pager::new();
    let owner = memd::owner_of(OWNER);
    let id = pager
        .manage(owner, obj, VA_PACKED, len, Kind::Heap)
        .map_err(|_| "manage")?;
    pager
        .enable_compression(owner, id, VA_RAW, len)
        .map_err(|_| "enable_compression")?;
    let done = Arc::new(AtomicBool::new(false));
    let flag = done.clone();
    let npages = (len / PAGE_SIZE) as usize;
    let client = Builder::new()
        .exception_endpoint(wire.exc)
        .spawn(move || {
            let bytes = map.bytes_mut().expect("gravável");
            let fill = |page: &mut [u8], i: usize| {
                page[..8].copy_from_slice(&(i as u64).to_le_bytes());
                for (j, b) in page[64..512].iter_mut().enumerate() {
                    *b = (i + j / 16) as u8;
                }
            };
            for i in 0..npages {
                fill(&mut bytes[i * 4096..(i + 1) * 4096], i);
            }
            let mut want = [0u8; 4096];
            let ok = (0..npages).all(|i| {
                want.fill(0);
                fill(&mut want, i);
                bytes[i * 4096..(i + 1) * 4096] == want
            });
            flag.store(true, Ordering::Release);
            ok
        })
        .map_err(|_| "spawn")?;
    let t0 = ostd::time::now_ns();
    memd::serve(&mut pager, wire.ep, wire.reply, 200_000_000, |p| {
        p.denied > 0 || done.load(Ordering::Acquire)
    })
    .map_err(|_| "serve")?;
    let ok = client.join().map_err(|_| "o cliente morreu (OOM?)")?;
    let elapsed = ostd::time::now_ns() - t0;
    let s = pager
        .compression_stats(owner, id)
        .ok_or("sem estatísticas")?;
    let ratio_x100 = (s.original_bytes * 100)
        .checked_div(s.packed_bytes)
        .unwrap_or(0);
    let restore_us = s.restore_ns.checked_div(s.restored).unwrap_or(0) / 1000;
    let fault_us = elapsed.checked_div(pager.served).unwrap_or(0) / 1000;
    let p = |args: core::fmt::Arguments<'_>| ostd::debug::print_fmt(args);
    p(format_args!("utest: memd: {npages} pág., cota 256"));
    p(format_args!("utest: memd: {} faltas", pager.served));
    p(format_args!("utest: memd: {} despejos", s.evicted));
    p(format_args!("utest: memd: {} restaurações", s.restored));
    p(format_args!(
        "utest: memd: razão {}.{:02}x",
        ratio_x100 / 100,
        ratio_x100 % 100
    ));
    p(format_args!("utest: memd: restauração {restore_us} µs"));
    p(format_args!("utest: memd: falta média {fault_us} µs"));
    if !ok {
        return Err("o conteúdo restaurado não bate");
    }
    if pager.denied != 0 || s.corrupt != 0 {
        return Err("o memd negou falta ou achou hash errado");
    }
    if s.evicted == 0 || s.restored == 0 {
        return Err("a carga devia forçar despejo e restauração");
    }
    Ok(())
}

/// Onde o teste do cache mapeia os slots `LAZY`.
const VA_CACHE: u64 = 0x6_0000_0000;

/// Conteúdo de teste do bloco `i` (nunca zero, para o zerado não passar por
/// ele).
fn bloco(i: u64) -> [u8; 4096] {
    let mut b = [0u8; 4096];
    for (j, x) in b.iter_mut().enumerate() {
        *x = (i as u8).wrapping_mul(7).wrapping_add(j as u8) | 1;
    }
    b
}

/// Lê os blocos `0..n` do cache; devolve `(acertos certos, perdidos, errados)`.
fn confere(c: &mut obcache::BlockCache<memd::cache::LazySlots>, n: u64) -> (u32, u32, u32) {
    let mut out = [0u8; 4096];
    let (mut ok, mut lost, mut wrong) = (0, 0, 0);
    for i in 0..n {
        if !c.read(i, &mut out) {
            lost += 1;
        } else if out == bloco(i) {
            ok += 1;
        } else {
            wrong += 1;
        }
    }
    (ok, lost, wrong)
}

/// Aceite da T-733 (parte 1): o `memd` solta as páginas frias do cache de
/// blocos (`Low`) e depois todas (`Critical`); o cache nunca devolve dado
/// errado, conta o que perdeu como falha e volta a encher.
pub fn cache_cede_sob_pressao(ctx: &Ctx) -> Outcome {
    let q = child_quota(ctx, 1 << 20)?;
    let verdict = cache_pressao_com(ctx, q);
    let _ = delete(q);
    verdict
}

fn cache_pressao_com(ctx: &Ctx, q: ostd::kabi::Handle) -> Outcome {
    use alloc::sync::Arc;
    use core::sync::atomic::{AtomicU32, Ordering};
    use memd::cache::LazySlots;
    use obcache::BlockCache;
    const N: u64 = 64;
    let slots = LazySlots::new(q, VA_CACHE, N as usize).map_err(|_| "LazySlots")?;
    let obj = slots.object();
    let mut cache = BlockCache::with_slots(slots, N as usize);
    let wire = Wire::new(ctx)?;
    let mut pager = Pager::new();
    let owner = memd::owner_of(OWNER);
    pager
        .manage(owner, obj, VA_CACHE, N * PAGE_SIZE, Kind::Cache)
        .map_err(|_| "manage")?;
    let phase = Arc::new(AtomicU32::new(0));
    let ph = phase.clone();
    let wait = move |n: u32| {
        while ph.load(Ordering::Acquire) < n {
            ostd::thread::yield_now();
        }
    };
    let set = phase.clone();
    let client = Builder::new()
        .exception_endpoint(wire.exc)
        .spawn(move || {
            for i in 0..N {
                cache.insert(i, &bloco(i));
            }
            let cheio = confere(&mut cache, N);
            set.store(1, Ordering::Release); // main: pressão baixa sem nada frio
            wait(2);
            // Só a primeira metade é usada: a outra esfria.
            let metade = confere(&mut cache, N / 2);
            set.store(3, Ordering::Release); // main: pressão baixa, a metade fria cai
            wait(4);
            let depois_baixa = confere(&mut cache, N);
            set.store(5, Ordering::Release); // main: pressão crítica
            wait(6);
            let depois_critica = confere(&mut cache, N);
            for i in 0..N {
                cache.insert(i, &bloco(i));
            }
            let refeito = confere(&mut cache, N);
            set.store(7, Ordering::Release);
            (cheio, metade, depois_baixa, depois_critica, refeito)
        })
        .map_err(|_| "spawn")?;
    let go = |pager: &mut Pager, n: u32| {
        memd::serve(pager, wire.ep, wire.reply, 20_000_000, |_| {
            phase.load(Ordering::Acquire) == n
        })
    };
    go(&mut pager, 1).map_err(|_| "serve 1")?;
    let committed = |what| mem::stats().map(|s| s.lazy_committed).map_err(|_| what);
    let n1 = pager.shed(Pressure::Low, 256).map_err(|_| "shed 1")?;
    phase.store(2, Ordering::Release);
    go(&mut pager, 3).map_err(|_| "serve 3")?;
    let antes_baixa = committed("stats")?;
    let n2 = pager.shed(Pressure::Low, 256).map_err(|_| "shed 2")?;
    let depois_baixa = committed("stats")?;
    phase.store(4, Ordering::Release);
    go(&mut pager, 5).map_err(|_| "serve 5")?;
    let antes_critica = committed("stats")?;
    let n3 = pager.shed(Pressure::Critical, 0).map_err(|_| "shed 3")?;
    let depois_critica = committed("stats")?;
    phase.store(6, Ordering::Release);
    memd::serve(&mut pager, wire.ep, wire.reply, 20_000_000, |p| {
        phase.load(Ordering::Acquire) == 7 || p.denied > 0
    })
    .map_err(|_| "serve fim")?;
    let (cheio, metade, baixa, critica, refeito) = client.join().map_err(|_| "o cliente morreu")?;
    let p = |args: core::fmt::Arguments<'_>| ostd::debug::print_fmt(args);
    p(format_args!(
        "utest: cache: baixa {n1}+{n2} págs ({antes_baixa}->{depois_baixa} quadros), crítica {n3} ({antes_critica}->{depois_critica})"
    ));
    if pager.denied != 0 {
        return Err("o memd negou falta do cache");
    }
    if cheio != (N as u32, 0, 0) || metade != (N as u32 / 2, 0, 0) {
        return Err("o cache cheio devia acertar tudo");
    }
    if baixa.2 + critica.2 + refeito.2 != 0 {
        return Err("o cache devolveu dado errado");
    }
    if n2 == 0 || depois_baixa >= antes_baixa || baixa.1 == 0 || baixa.0 < N as u32 / 4 {
        return Err("a pressão baixa devia soltar só as páginas frias");
    }
    if n3 < N || antes_critica < depois_critica + N / 2 || critica.0 != 0 {
        return Err("a pressão crítica devia soltar tudo");
    }
    if refeito != (N as u32, 0, 0) {
        return Err("o cache devia voltar a encher depois da pressão");
    }
    Ok(())
}

/// Aceite da T-733 (parte 2): o cache maior que a cota do objeto `LAZY` não
/// estoura: o `memd` solta páginas frias da própria região em vez de negar a
/// falta, e o que sobra confere.
pub fn cache_nao_passa_da_cota(ctx: &Ctx) -> Outcome {
    const QUOTA: u64 = 1 << 20;
    let q = child_quota(ctx, QUOTA)?;
    let verdict = cache_cota_com(ctx, q, QUOTA / PAGE_SIZE * 3 / 2);
    let _ = delete(q);
    verdict
}

fn cache_cota_com(ctx: &Ctx, q: ostd::kabi::Handle, n: u64) -> Outcome {
    use memd::cache::LazySlots;
    use obcache::BlockCache;
    let slots = LazySlots::new(q, VA_CACHE, n as usize).map_err(|_| "LazySlots")?;
    let obj = slots.object();
    let mut cache = BlockCache::with_slots(slots, n as usize);
    let wire = Wire::new(ctx)?;
    let mut pager = Pager::new();
    let owner = memd::owner_of(OWNER);
    pager
        .manage(owner, obj, VA_CACHE, n * PAGE_SIZE, Kind::Cache)
        .map_err(|_| "manage")?;
    let done = alloc::sync::Arc::new(core::sync::atomic::AtomicBool::new(false));
    let flag = done.clone();
    let client = Builder::new()
        .exception_endpoint(wire.exc)
        .spawn(move || {
            for i in 0..n {
                cache.insert(i, &bloco(i));
            }
            let r = confere(&mut cache, n);
            flag.store(true, core::sync::atomic::Ordering::Release);
            r
        })
        .map_err(|_| "spawn")?;
    memd::serve(&mut pager, wire.ep, wire.reply, 20_000_000, |p| {
        p.denied > 0 || done.load(core::sync::atomic::Ordering::Acquire)
    })
    .map_err(|_| "serve")?;
    let (ok, lost, wrong) = client.join().map_err(|_| "o cliente morreu (cota?)")?;
    ostd::debug::print_fmt(format_args!(
        "utest: cache: {n} blocos em cota de {} quadros: {ok} acertos, {lost} perdidos, {} páginas soltas",
        (1 << 20) / PAGE_SIZE,
        pager.shed_pages
    ));
    if pager.denied != 0 || wrong != 0 {
        return Err("o memd negou falta ou o cache devolveu dado errado");
    }
    if pager.shed_pages == 0 || lost == 0 || ok == 0 {
        return Err("a cota devia forçar a soltura de páginas e deixar acertos");
    }
    Ok(())
}
