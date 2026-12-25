//! Testes de kernel da reserva e da cota de páginas grandes (T-811; ADR
//! 0082).

use alloc::sync::Arc;
use alloc::vec::Vec;

use kabi::{Error, ObjectType, Rights};
use okernel::cap::quota::MAX_PAGES_SPLITS;
use okernel::cap::{Cap, MemoryQuota, Object, default_rights, obj_create};
use okernel::mm::reserve::{BLOCK_BYTES, BLOCK_PAGES, META_PER_BLOCK};
use okernel::platform;
use okernel::sys::{MEM_OP_SLICE, invoke};
use okernel::vm::MemoryObject;

use super::{quota, stats};
use crate::kcap::{REVOKE_SLICE_BUDGET, root_cap_space, root_quota};
use crate::ktest::{Outcome, Test};
use crate::kthread::KernelEnv;
use crate::ktime::now_ns;
use crate::{kheap, kmem};

/// Testes de kernel das páginas grandes.
pub const TESTS: &[Test] = &[
    Test {
        name: "paginas.reserva_do_boot_fica_fora_da_pressao",
        run: fora_da_pressao,
    },
    Test {
        name: "paginas.split_reparte_e_devolve",
        run: split_reparte,
    },
    Test {
        name: "paginas.esgotar_a_reserva_nao_toca_a_cota_comum",
        run: esgotar,
    },
    Test {
        name: "paginas.bloco_devolvido_volta_zerado",
        run: volta_zerado,
    },
    Test {
        name: "paginas.tipo_errado_da_wrong_type",
        run: tipo_errado,
    },
    Test {
        name: "paginas.syscall_cria_em_fatias",
        run: syscall_em_fatias,
    },
];

const B: u64 = BLOCK_BYTES;

fn memory(q: &Arc<MemoryQuota>, blocks: u64) -> Result<Object, Error> {
    obj_create(q, ObjectType::MemoryObject, blocks * B)
}

/// A reserva existe na máquina de teste, vale o mesmo que a cota e não
/// conta no total de onde saem os níveis de pressão, vazia ou cheia.
fn fora_da_pressao() -> Outcome {
    let q = quota().ok_or("sem cota de páginas grandes")?;
    let (free, total) = stats();
    ensure!(total > 2 && free == total && q.used() == 0);
    ensure!(q.limit() == total as u64 * B);
    let (frames, managed) = kmem::frame_stats();
    info!(
        "ktest: · {total} blocos na reserva; fora dela, {} de {} MiB livres",
        frames >> 8,
        managed >> 8
    );
    ensure!(frames <= managed);
    let all = memory(&q, total as u64).map_err(|_| "reserva inteira")?;
    ensure!(stats().0 == 0 && kmem::frame_stats().1 == managed);
    // Só o objeto e a lista dele saem do buddy.
    ensure!(frames - kmem::frame_stats().0 <= 16);
    drop(all);
    ensure!(stats() == (total, total));
    Ok(())
}

fn split_reparte() -> Outcome {
    let q = quota().ok_or("sem cota de páginas grandes")?;
    let common = root_quota().ok_or("sem cota raiz")?;
    let used0 = common.used();
    let child = obj_create(&q, ObjectType::MemoryQuota, 2 * B).map_err(|_| "SPLIT")?;
    let c = child.as_quota().map_err(|_| "tipo")?;
    ensure!(c.is_pages() && c.limit() == 2 * B && q.used() == 2 * B);
    let one = memory(c, 1).map_err(|_| "um bloco")?;
    ensure!(memory(c, 2).err() == Some(Error::QuotaExceeded));
    // O bloco do objeto sai do orçamento da filha, já pago pela mãe.
    ensure!(c.used() == B && q.used() == 2 * B);
    for bad in [0, B / 2, B + 4096] {
        let e = obj_create(&q, ObjectType::MemoryQuota, bad).err();
        ensure!(e == Some(Error::InvalidArgument));
    }
    ensure!(common.used() == used0);
    // O objeto mantém a cota filha viva; só com ele o orçamento volta.
    drop(child);
    ensure!(q.used() == 2 * B);
    drop(one);
    ensure!(q.used() == 0 && stats().0 == stats().1);
    Ok(())
}

/// Um objeto de `q` no fim da maior cadeia de `SPLIT`s, todos de um bloco:
/// o mais que um bloco consegue ocupar no heap. O `Charge` de cada nível
/// mantém o de cima vivo.
fn deepest(q: &Arc<MemoryQuota>) -> Result<Object, Error> {
    let mut q = Arc::clone(q);
    for _ in 0..MAX_PAGES_SPLITS {
        let child = obj_create(&q, ObjectType::MemoryQuota, B)?;
        q = Arc::clone(child.as_quota()?);
    }
    if obj_create(&q, ObjectType::MemoryQuota, B).err() != Some(Error::InvalidArgument) {
        return Err(Error::Busy);
    }
    memory(&q, 1)
}

/// Um objeto por bloco até acabar, no pior caso dos metadados: nenhum pedido
/// dentro da cota falha, nem depois de soltar blocos salteados, a cota comum
/// não paga nada e o heap cresce no máximo o teto calculado.
fn esgotar() -> Outcome {
    let q = quota().ok_or("sem cota de páginas grandes")?;
    let common = root_quota().ok_or("sem cota raiz")?;
    let total = stats().1;
    let (limit0, used0) = (common.limit(), common.used());
    let mut held = Vec::with_capacity(total);
    let heap0 = kheap::usage().1;
    for _ in 0..total {
        held.push(Some(deepest(&q).map_err(|_| "pedido dentro da cota")?));
    }
    let heap = kheap::usage().1.saturating_sub(heap0);
    info!(
        "ktest: · {total} objetos de um bloco: {} KiB de heap, teto de {} KiB",
        heap >> 10,
        (total as u64 * META_PER_BLOCK) >> 10
    );
    // Mais um slab começado de cada um dos três tamanhos.
    ensure!(heap <= total as u64 * META_PER_BLOCK + 3 * 4096);
    ensure!(stats().0 == 0 && q.available() == 0);
    ensure!(memory(&q, 1).err() == Some(Error::QuotaExceeded));
    ensure!(obj_create(&q, ObjectType::MemoryQuota, B).err() == Some(Error::QuotaExceeded));
    // Blocos salteados servem a um objeto maior: não há fragmentação.
    let mut freed = 0;
    for slot in held.iter_mut().step_by(2) {
        *slot = None;
        freed += 1;
    }
    let big = memory(&q, freed).map_err(|_| "blocos salteados")?;
    ensure!(stats().0 == 0);
    ensure!((common.limit(), common.used()) == (limit0, used0));
    drop((big, held));
    ensure!(q.used() == 0 && stats() == (total, total));
    Ok(())
}

/// Primeira e última palavras de cada página de `m`.
fn words(m: &MemoryObject) -> impl Iterator<Item = *mut u64> + '_ {
    (0..m.pages()).filter_map(|p| m.frame(p)).flat_map(|f| {
        let page = kmem::direct(f);
        [page as *mut u64, (page + 4088) as *mut u64]
    })
}

fn volta_zerado() -> Outcome {
    let q = quota().ok_or("sem cota de páginas grandes")?;
    let total = stats().1 as u64;
    // A reserva inteira: o objeto novo pega os mesmos blocos.
    let first = memory(&q, total).map_err(|_| "primeiro")?;
    for w in words(first.as_memory_object().map_err(|_| "tipo")?) {
        // SAFETY: palavra alinhada de um frame que é só deste objeto, sem
        // mapeamento em processo nenhum, no mapa direto (RW).
        unsafe { w.write_volatile(0x5EC2_E75E) };
    }
    drop(first);
    let second = memory(&q, total).map_err(|_| "segundo")?;
    // SAFETY: como acima; aqui só leitura.
    let clean = words(second.as_memory_object().map_err(|_| "tipo")?)
        .all(|w| unsafe { w.read_volatile() } == 0);
    ensure!(clean);
    Ok(())
}

fn tipo_errado() -> Outcome {
    let q = quota().ok_or("sem cota de páginas grandes")?;
    for ty in [
        ObjectType::CapSpace,
        ObjectType::AddressSpace,
        ObjectType::Thread,
        ObjectType::SchedContext,
        ObjectType::Notification,
        ObjectType::Interrupt,
        ObjectType::Endpoint,
        ObjectType::Reply,
        ObjectType::Timer,
        ObjectType::DmaDomain,
        ObjectType::IoPortRange,
    ] {
        ensure!(obj_create(&q, ty, 0).err() == Some(Error::WrongType));
    }
    for bad in [0, 4096, B + 4096] {
        let e = obj_create(&q, ObjectType::MemoryObject, bad).err();
        ensure!(e == Some(Error::InvalidArgument));
    }
    // A cota comum não alcança a reserva, nem com um tamanho que serviria.
    let common = root_quota().ok_or("sem cota raiz")?;
    let platform = platform::get().ok_or("plataforma")?;
    let e = MemoryObject::new_large(&common, B, platform).err();
    ensure!(e == Some(Error::WrongType));
    let small = memory(&common, 1).map_err(|_| "2 MiB da cota comum")?;
    ensure!(!small.as_memory_object().map_err(|_| "tipo")?.is_large());
    ensure!(q.used() == 0 && stats().0 == stats().1);
    Ok(())
}

/// Pela syscall: o objeto nasce sem `EXEC`, `vm_map` só o aceita em
/// múltiplos de 2 MiB e apagar as capabilities devolve os blocos. O tempo de
/// cada fatia vai ao log.
fn syscall_em_fatias() -> Outcome {
    use kabi::Syscall::{CapDelete, ObjCreate, VmMap, VmUnmap};
    use kabi::vm::{EXEC, WRITE};
    let q = quota().ok_or("sem cota de páginas grandes")?;
    let (space, common) = root_cap_space().map_err(|_| "cspace")?;
    let pages = space
        .lock()
        .insert(Cap {
            object: Object::MemoryQuota(Arc::clone(&q)),
            rights: default_rights(ObjectType::MemoryQuota),
            badge: 0,
        })
        .map_err(|_| "cap da cota")?;
    let call = |c, a| invoke(&space, c, a, REVOKE_SLICE_BUDGET, &mut KernelEnv);
    let raw = |h: kabi::Handle| u64::from(h.raw());
    let ty = ObjectType::MemoryObject.to_raw();
    let [m, ..] = call(ObjCreate, [raw(pages), ty, 2 * B, 0, 0, 0]).map_err(|_| "obj_create")?;
    let h = kabi::Handle::from_raw(u32::try_from(m).map_err(|_| "handle")?);
    let rights = space.lock().info(h).map_err(|_| "cap_info")?.rights;
    ensure!(rights == Rights::READ | Rights::WRITE | Rights::MAP);
    ensure!(q.used() == 2 * B);
    let ty = ObjectType::AddressSpace.to_raw();
    let [a, ..] = call(ObjCreate, [raw(common), ty, 0, 0, 0, 0]).map_err(|_| "AddressSpace")?;
    let map = |va, off, len, flags| call(VmMap, [a, m, va, off, len, flags]).err();
    ensure!(map(B, 0, B, EXEC) == Some(Error::AccessDenied));
    ensure!(map(B, 0, 4096, 0) == Some(Error::InvalidArgument));
    ensure!(map(B + 4096, 0, B, 0) == Some(Error::InvalidArgument));
    ensure!(map(B, B, B, WRITE).is_none());
    ensure!(call(VmUnmap, [a, B, 4096, 0, 0, 0]) == Err(Error::InvalidArgument));
    // A região guarda o objeto depois que a capability some.
    ensure!(call(CapDelete, [m, 0, 0, 0, 0, 0]).is_ok());
    ensure!(q.used() == 2 * B);
    ensure!(call(VmUnmap, [a, B, B, 0, 0, 0]).is_ok());
    ensure!(q.used() == 0 && stats().0 == stats().1);
    // Fatias medidas à parte, sem as trocas de thread no meio.
    let platform = platform::get().ok_or("plataforma")?;
    let mut draft = MemoryObject::new_large(&q, 2 * B, platform).map_err(|_| "rascunho")?;
    let mut slices = Vec::with_capacity(64);
    loop {
        let t0 = now_ns();
        let done = draft.step(MEM_OP_SLICE).map_err(|_| "fatia")?;
        slices.push(now_ns() - t0);
        if done {
            break;
        }
    }
    slices.sort_unstable();
    ensure!(slices.len() as u64 == 2 * BLOCK_PAGES / MEM_OP_SLICE);
    info!(
        "ktest: · {} fatias de {MEM_OP_SLICE} páginas: mediana {} ns, maior {} ns",
        slices.len(),
        slices[slices.len() / 2],
        slices[slices.len() - 1]
    );
    drop(draft);
    ensure!(stats().0 == stats().1);
    Ok(())
}
