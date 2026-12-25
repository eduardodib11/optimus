//! Página de contadores do kernel (T-813; ADR 0089, itens 1 e 2).
//!
//! Um `MemoryObject` de uma página, criado no boot e vivo até o fim, com um
//! registro por CPU: tempo ocioso, tempo ligado e trocas de contexto. O
//! layout é o de [`kabi::stats`]. O kernel escreve pelo mapa direto; a
//! capability que chega ao `root` pela tabela de partida ([`capability`]) só
//! tem `READ | MAP`, e o `svcmgr` a repassa a quem tem `kernel:stats` no
//! manifesto.
//!
//! Só a própria CPU escreve o registro dela, com as interrupções desligadas,
//! então basta um contador de sequência para quem lê. Ela escreve ao ligar
//! ([`online`]), ao dormir ([`enter_idle`]) e ao acordar ([`leave_idle`]): na volta do `hlt` ou, se a
//! interrupção que a acordou já trocou para uma thread, nessa troca. O
//! caminho rápido do IPC vai de thread a thread e não passa por aqui.
//!
//! # Unsafe
//!
//! A referência aos registros pelo mapa direto, no quadro de um objeto que
//! nunca é solto.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};

use kabi::stats::{HEADER_BYTES, MAGIC, MAX_RECORDS, RECORD_BYTES, VERSION};
use kabi::vm::PAGE_SIZE;
use kabi::{ObjectType, Rights};
use okernel::cap::{Cap, Object, obj_create};
use okernel::sync::{LockClass, SpinLock};

use crate::arch::x86_64::percpu;
use crate::{kcap, kmem, ksmp, kthread, ktime};

pub mod tests;
pub use tests::TESTS;

/// Um registro, com os campos de [`kabi::stats`].
#[repr(C)]
struct Record {
    seq: AtomicU32,
    idle: AtomicU32,
    idle_ns: AtomicU64,
    on_ns: AtomicU64,
    switches: AtomicU64,
}

/// A página: cabeçalho e registros.
#[repr(C)]
struct Page {
    /// Mágico, versão, quantidade de registros e zeros.
    header: [AtomicU32; HEADER_BYTES / 4],
    records: [Record; MAX_RECORDS],
}

const _: () = assert!(size_of::<Record>() == RECORD_BYTES);
const _: () = assert!(size_of::<Page>() as u64 == PAGE_SIZE);

/// Endereço da página no mapa direto (0 = ainda não criada).
static PAGE: AtomicU64 = AtomicU64::new(0);

/// O objeto da página, que mantém o quadro dela vivo.
static OBJECT: SpinLock<Option<Object>> = SpinLock::with_class(LockClass::Object, None);

fn page() -> Option<&'static Page> {
    let addr = PAGE.load(Ordering::Acquire);
    // SAFETY: só `create` grava `PAGE`, com o mapa direto do quadro de um
    // objeto que `OBJECT` guarda para sempre: alinhado a 4 KiB, do tamanho
    // de `Page` (conferido acima) e com todo campo atômico.
    (addr != 0).then(|| unsafe { &*(addr as *const Page) })
}

/// Cria a página, cobrada da cota raiz, e escreve o cabeçalho. Chamar uma
/// vez, com a topologia lida e antes de ligar os APs. Sem ela (só um aviso),
/// o sistema sobe sem contadores.
pub fn init() {
    if let Err(e) = create() {
        warn!("okernel: sem página de contadores: {e}");
    }
}

fn create() -> Result<(), &'static str> {
    let quota = kcap::root_quota().ok_or("sem cota raiz")?;
    let object =
        obj_create(&quota, ObjectType::MemoryObject, PAGE_SIZE).map_err(|_| "obj_create")?;
    let memory = Arc::clone(object.as_memory_object().map_err(|_| "tipo")?);
    let addr = kmem::direct(memory.frame(0).ok_or("quadro")?);
    let mut slot = OBJECT.lock();
    if slot.is_some() {
        return Err("já criada");
    }
    *slot = Some(object);
    PAGE.store(addr, Ordering::Release);
    drop(slot);
    let cpus = ksmp::count();
    if cpus > MAX_RECORDS {
        warn!("okernel: contadores só das {MAX_RECORDS} primeiras de {cpus} CPUs");
    }
    let count = u32::try_from(cpus.min(MAX_RECORDS)).map_err(|_| "CPUs")?;
    if let Some(p) = page() {
        for (word, v) in p.header.iter().zip([MAGIC, VERSION, count]) {
            word.store(v, Ordering::Relaxed);
        }
    }
    // O BSP já está ligado; cada AP faz o mesmo ao ligar.
    online();
    Ok(())
}

/// Esta CPU ligou: primeiro registro dela, ocupada. Sem isto, uma CPU que
/// nunca dormiu pareceria desligada.
pub fn online() {
    if let Some((cpu, r)) = mine() {
        write(cpu, r, false, 0, ktime::now_ns());
    }
}

/// Capability da página, só com `READ | MAP`, para a tabela de partida.
pub fn capability() -> Option<Cap> {
    Some(Cap {
        object: OBJECT.lock().clone()?,
        rights: Rights::READ | Rights::MAP,
        badge: 0,
    })
}

/// O registro desta CPU, se ela tem um.
fn mine() -> Option<(usize, &'static Record)> {
    let cpu = percpu::cpu_id() as usize;
    Some((cpu, page()?.records.get(cpu)?))
}

/// Escreve o registro `r` da CPU `cpu`, que é esta: `idle` a partir de `now`,
/// com `idle_ns` de tempo ocioso até aqui.
fn write(cpu: usize, r: &Record, idle: bool, idle_ns: u64, now: u64) {
    let seq = r.seq.load(Ordering::Relaxed);
    r.seq.store(seq.wrapping_add(1), Ordering::Relaxed);
    // A sequência ímpar aparece antes de qualquer campo novo.
    fence(Ordering::Release);
    r.idle.store(u32::from(idle), Ordering::Relaxed);
    r.idle_ns.store(idle_ns, Ordering::Relaxed);
    r.on_ns.store(now, Ordering::Relaxed);
    r.switches.store(kthread::switches(cpu), Ordering::Relaxed);
    r.seq.store(seq.wrapping_add(2), Ordering::Release);
}

/// Esta CPU vai dormir. Com as interrupções desligadas.
pub fn enter_idle() {
    if let Some((cpu, r)) = mine() {
        let idle_ns = r.idle_ns.load(Ordering::Relaxed);
        write(cpu, r, true, idle_ns, ktime::now_ns());
    }
}

/// Esta CPU deixou o ocioso; sem efeito se já tinha deixado. Com as
/// interrupções desligadas.
pub fn leave_idle() {
    if let Some((cpu, r)) = mine()
        && r.idle.load(Ordering::Relaxed) != 0
    {
        let now = ktime::now_ns();
        let slept = now.saturating_sub(r.on_ns.load(Ordering::Relaxed));
        let idle_ns = r.idle_ns.load(Ordering::Relaxed).saturating_add(slept);
        write(cpu, r, false, idle_ns, now);
    }
}
