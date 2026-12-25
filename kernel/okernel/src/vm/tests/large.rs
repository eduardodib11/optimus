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

#[test]
fn objeto_grande_ainda_nao_se_mapeia() {
    let (_, p) = platform(100);
    let common = MemoryQuota::root(64 << 20);
    let quota = MemoryQuota::pages(B);
    let draft = MemoryObject::new_large(&quota, B, p).unwrap();
    let mo = Arc::new(draft.finish().unwrap());
    let mut space = AddressSpace::new(&common, p).unwrap();
    let r = Perms::default();
    // Folhas de 2 MiB chegam com a T-812; em 4 KiB ele nunca entra.
    assert_eq!(space.map(B, &mo, 0, B, r, r), Err(Error::NotSupported));
    assert_eq!(space.regions(), 0);
    let domain = crate::dma::DmaDomain::new(&common).unwrap();
    assert_eq!(domain.map(&mo, B, 0, B, false), Err(Error::NotSupported));
}
