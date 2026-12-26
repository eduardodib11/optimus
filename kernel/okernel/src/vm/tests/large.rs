//! Testes no host dos objetos de páginas de 2 MiB (T-811; ADR 0082).

use super::*;
use crate::mm::reserve::{BLOCK_BYTES, BLOCK_PAGES};

const B: u64 = BLOCK_BYTES;

#[test]
fn objeto_grande_cobra_so_os_blocos_e_devolve_tudo() {
    let (fake, p) = platform(0);
    let quota = MemoryQuota::pages(4 * B);
    let draft = MemoryObject::new_large(&quota, 3 * B, p).unwrap();
    let mo = draft.finish().unwrap();
    assert!(mo.is_large() && !mo.is_lazy() && !mo.is_device());
    assert_eq!(mo.pages(), 3 * BLOCK_PAGES);
    // Só os blocos: os metadados ficam na reserva do kernel (item 3).
    assert_eq!((mo.charged(), quota.used()), (3 * B, 3 * B));
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 3);
    assert_eq!(fake.zeroed.load(Ordering::Relaxed), 3 * BLOCK_PAGES);
    // Dentro de um bloco os frames são contíguos.
    let base = mo.frame(BLOCK_PAGES).unwrap();
    assert!(base.0.is_multiple_of(B));
    assert_eq!(mo.frame(BLOCK_PAGES + 7), Some(PhysAddr(base.0 + 7 * P)));
    assert_eq!(mo.frame(3 * BLOCK_PAGES), None);
    drop(mo);
    assert_eq!(quota.used(), 0);
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 0);
}

#[test]
fn tamanho_e_cota_errados_nao_cobram_nada() {
    let (fake, p) = platform(10);
    let quota = MemoryQuota::pages(2 * B);
    for bad in [0, P, B - P, B + P, u64::MAX] {
        let e = MemoryObject::new_large(&quota, bad, p).err();
        assert_eq!(e, Some(Error::InvalidArgument), "{bad:#x}");
    }
    let e = MemoryObject::new_large(&quota, 3 * B, p).err();
    assert_eq!(e, Some(Error::QuotaExceeded));
    // Cada classe só cria o objeto dela.
    let common = MemoryQuota::root(64 << 20);
    let e = MemoryObject::new_large(&common, B, p).err();
    assert_eq!(e, Some(Error::WrongType));
    let wrong = [
        MemoryObject::new(&quota, B, p).err(),
        MemoryObject::new_lazy(&quota, B, p).err(),
        MemoryObject::new_device(&quota, 0xC000_0000, B, p).err(),
    ];
    assert_eq!(wrong, [Some(Error::WrongType); 3]);
    assert_eq!((quota.used(), common.used()), (0, 0));
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 0);
}

#[test]
fn rascunho_zera_em_fatias_e_desistir_devolve_os_blocos() {
    let (fake, p) = platform(0);
    let quota = MemoryQuota::pages(2 * B);
    let mut draft = MemoryObject::new_large(&quota, 2 * B, p).unwrap();
    assert_eq!(draft.step(64), Ok(false));
    assert_eq!(fake.zeroed.load(Ordering::Relaxed), 64);
    // O bloco só sai da reserva quando chega a vez dele.
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 1);
    for _ in 0..8 {
        assert_eq!(draft.step(64), Ok(false));
    }
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 2);
    drop(draft);
    assert_eq!(quota.used(), 0);
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 0);
}

#[test]
fn reserva_vazia_da_erro_e_nao_vaza() {
    let (fake, p) = platform(0);
    let n = LARGE_BLOCKS.unsigned_abs() + 1;
    // Cota maior que a reserva não existe no kernel; aqui, só o erro.
    let quota = MemoryQuota::pages(n * B);
    let draft = MemoryObject::new_large(&quota, n * B, p).unwrap();
    assert_eq!(draft.finish().err(), Some(Error::QuotaExceeded));
    assert_eq!(quota.used(), 0);
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 0);
}

/// Espaço vazio, a cota comum dele e um objeto de `blocks` blocos.
fn space_and(
    blocks: u64,
) -> (
    &'static Fake,
    Arc<MemoryQuota>,
    AddressSpace,
    Arc<MemoryObject>,
) {
    let (fake, p) = platform(100);
    let common = MemoryQuota::root(64 << 20);
    let quota = MemoryQuota::pages(blocks * B);
    let draft = MemoryObject::new_large(&quota, blocks * B, p).unwrap();
    let mo = Arc::new(draft.finish().unwrap());
    let space = AddressSpace::new(&common, p).unwrap();
    (fake, common, space, mo)
}

const U: u64 = 1 << 30;
const READ: Perms = Perms {
    write: false,
    exec: false,
    raw: false,
    uncached: false,
};
const RW: Perms = Perms {
    write: true,
    ..READ
};

#[test]
fn mapeia_em_folhas_de_2_mib_sem_tabela_de_4_kib() {
    let (fake, common, mut space, mo) = space_and(3);
    let empty = common.used();
    space.map(U, &mo, B, 2 * B, RW, RW).unwrap();
    // PML4, PDPT e PD: nenhuma tabela de folhas de 4 KiB.
    assert_eq!((space.live_tables(), space.regions()), (3, 1));
    let page = mo.frame(BLOCK_PAGES + 5).unwrap();
    assert_eq!(space.query(U + 5 * P), Some((page, RW)));
    let second = mo.frame(2 * BLOCK_PAGES).unwrap();
    assert_eq!(space.query(U + B), Some((second, RW)));
    assert_eq!(space.query(U + 2 * B), None);
    space.unmap(U, 2 * B).unwrap();
    assert_eq!((space.query(U), space.regions()), (None, 0));
    // Um só shootdown, e as tabelas de cima ficam para o próximo.
    let flushes = fake.flushes.lock().unwrap().clone();
    assert_eq!(flushes.len(), 1);
    assert_eq!((flushes[0].0, flushes[0].1), (U, 2 * BLOCK_PAGES));
    assert_eq!(common.used(), empty + 2 * P);
    drop(mo);
    assert_eq!(fake.large_live.load(Ordering::Relaxed), 0);
    drop(space);
    assert_eq!(common.used(), 0);
}

#[test]
fn recusa_desalinhado_exec_e_dma() {
    let (_, common, mut space, mo) = space_and(2);
    let used = common.used();
    let bad = [
        (U + P, 0, B),
        (U, P, B),
        (U, 0, P),
        (U, 0, B + P),
        (U, B, 2 * B),
        (U, 0, 0),
    ];
    for (start, offset, len) in bad {
        let e = space.map(start, &mo, offset, len, READ, RW);
        assert_eq!(e, Err(Error::InvalidArgument), "{start:#x} {offset:#x}");
    }
    let rx = Perms { exec: true, ..READ };
    assert_eq!(space.map(U, &mo, 0, B, rx, rx), Err(Error::AccessDenied));
    assert_eq!((space.regions(), common.used()), (0, used));
    // Nem depois, com um máximo que a capability não devia ter.
    space.map(U, &mo, 0, B, READ, rx).unwrap();
    assert_eq!(space.protect(U, B, rx), Err(Error::AccessDenied));
    assert_eq!(space.protect(U, B, RW), Err(Error::AccessDenied));
    let domain = crate::dma::DmaDomain::new(&common).unwrap();
    assert_eq!(domain.map(&mo, B, 0, B, false), Err(Error::NotSupported));
}

#[test]
fn cortar_so_em_2_mib() {
    let (_, _, mut space, mo) = space_and(3);
    space.map(U, &mo, 0, 3 * B, RW, RW).unwrap();
    for (start, len) in [(U, P), (U + P, B), (U + B, B + P), (U + B - P, P)] {
        assert_eq!(space.unmap(start, len).err(), Some(Error::InvalidArgument));
        let e = space.protect(start, len, READ);
        assert_eq!(e, Err(Error::InvalidArgument));
    }
    assert_eq!(space.regions(), 1);
    space.protect(U + B, B, READ).unwrap();
    assert_eq!(space.regions(), 3);
    let perms = |s: &mut AddressSpace, i| s.query(U + i * B).map(|(_, p)| p);
    assert_eq!(perms(&mut space, 0), Some(RW));
    assert_eq!(perms(&mut space, 1), Some(READ));
    // Uma faixa maior que a região pode começar e acabar fora dela.
    space.unmap(U + 2 * B, B + P).unwrap();
    space.unmap(U + B, B).unwrap();
    assert_eq!(perms(&mut space, 0), Some(RW));
    assert_eq!((perms(&mut space, 1), space.regions()), (None, 1));
    space.unmap(U - P, B + P).unwrap();
    assert_eq!((perms(&mut space, 0), space.regions()), (None, 0));
}

#[test]
fn folha_grande_toma_o_lugar_de_tabela_vazia() {
    let (fake, common, mut space, mo) = space_and(2);
    let small = Arc::new(MemoryObject::new(&common, 2 * P, mo.platform).unwrap());
    space.map(U + B - P, &small, 0, 2 * P, RW, RW).unwrap();
    assert_eq!(space.live_tables(), 5);
    // Com uma página de 4 KiB ainda ali, o lugar está tomado.
    space.unmap(U + B - P, P).unwrap();
    let e = space.map(U, &mo, 0, 2 * B, RW, RW);
    assert_eq!(e, Err(Error::InvalidArgument));
    space.unmap(U + B, P).unwrap();
    let (used, tables) = (common.used(), fake.tables_live.load(Ordering::Relaxed));
    fake.flushes.lock().unwrap().clear();
    space.map(U, &mo, 0, 2 * B, RW, RW).unwrap();
    // As duas tabelas vazias saem num shootdown só, ainda vivas nele, e a
    // cota as devolve.
    let flushes = fake.flushes.lock().unwrap().clone();
    let live = fake.frames_live.load(Ordering::Relaxed);
    assert_eq!(flushes, [(U, 2 * BLOCK_PAGES, live + 2)]);
    assert_eq!(fake.tables_live.load(Ordering::Relaxed), tables - 2);
    assert_eq!(space.live_tables(), 3);
    assert!(common.used() < used);
    // E de volta: páginas de 4 KiB onde havia uma grande.
    space.unmap(U, 2 * B).unwrap();
    space.map(U, &small, 0, 2 * P, RW, RW).unwrap();
    assert_eq!(space.query(U + P), Some((small.frame(1).unwrap(), RW)));
    drop((space, small));
    assert_eq!(common.used(), 0);
}

#[test]
fn sem_frame_para_tabela_nada_muda() {
    let (fake, p) = platform(3);
    let common = MemoryQuota::root(64 << 20);
    let quota = MemoryQuota::pages(2 * B);
    let draft = MemoryObject::new_large(&quota, 2 * B, p).unwrap();
    let mo = Arc::new(draft.finish().unwrap());
    let mut space = AddressSpace::new(&common, p).unwrap();
    let used = common.used();
    // O segundo bloco cai em outro PD, que já não tem frame.
    let e = space.map(2 * U - B, &mo, 0, 2 * B, RW, RW);
    assert_eq!(e, Err(Error::QuotaExceeded));
    assert_eq!((space.query(2 * U - B), space.regions()), (None, 0));
    assert_eq!(fake.flushes.lock().unwrap().len(), 1);
    // As tabelas que chegaram a nascer ficam, cobradas.
    assert_eq!(common.used(), used + 2 * P);
}
