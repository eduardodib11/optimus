//! Testes no host da classe de cota de páginas grandes (T-811; ADR 0082).

use super::*;
use crate::cap::quota::MAX_PAGES_SPLITS;
use crate::cap::{CapSpace, space::Cap};
use crate::mm::reserve::BLOCK_BYTES;

const B: u64 = BLOCK_BYTES;

fn split(q: &Arc<MemoryQuota>, bytes: u64) -> Result<Arc<MemoryQuota>, Error> {
    obj_create(q, ObjectType::MemoryQuota, bytes).map(|o| quota_of(&o))
}

#[test]
fn split_reparte_blocos_e_devolve() {
    let root = MemoryQuota::pages(8 * B);
    let a = split(&root, 5 * B).unwrap();
    assert!(a.is_pages() && !a.is_device());
    // A filha custa só o orçamento: a mãe conta blocos, não metadados.
    assert_eq!(
        (a.limit(), a.parent_charge(), root.used()),
        (5 * B, 5 * B, 5 * B)
    );
    assert_eq!(split(&root, 4 * B).unwrap_err(), Error::QuotaExceeded);
    let b = split(&a, 5 * B).unwrap();
    assert_eq!(a.available(), 0);
    // A neta mantém a cobrança mesmo sem capability para a filha.
    drop(a);
    assert_eq!(root.used(), 5 * B);
    drop(b);
    assert_eq!(root.used(), 0);
}

#[test]
fn split_so_em_blocos_inteiros() {
    let root = MemoryQuota::pages(8 * B);
    // Zero seria um objeto do kernel de graça, sem limite.
    for bad in [0, 1, 4096, B - 1, B + 4096, u64::MAX] {
        assert_eq!(split(&root, bad).unwrap_err(), Error::InvalidArgument);
    }
    assert_eq!(root.used(), 0);
}

#[test]
fn cadeia_de_split_tem_fim() {
    // Cada elo gasta o bloco da mãe, não um novo: sem o teto, um bloco só
    // pagaria cotas sem fim no heap do kernel.
    let mut q = MemoryQuota::pages(B);
    for _ in 0..MAX_PAGES_SPLITS {
        q = split(&q, B).unwrap();
    }
    assert_eq!(split(&q, B).unwrap_err(), Error::InvalidArgument);
    assert_eq!(q.used(), 0);
}

#[test]
fn outros_tipos_dao_wrong_type_sem_cobrar() {
    let root = MemoryQuota::pages(8 * B);
    let others = [
        ObjectType::CapSpace,
        ObjectType::AddressSpace,
        ObjectType::Thread,
        ObjectType::SchedContext,
        ObjectType::Notification,
        ObjectType::Endpoint,
        ObjectType::Reply,
        ObjectType::Timer,
        ObjectType::DmaDomain,
        ObjectType::Interrupt,
        ObjectType::IoPortRange,
    ];
    for ty in others {
        for args in [0, B] {
            assert_eq!(obj_create(&root, ty, args).unwrap_err(), Error::WrongType);
        }
    }
    // Quem cobra direto também não consegue.
    assert_eq!(root.charge(64).unwrap_err(), Error::WrongType);
    assert_eq!(root.charge_pages(64).unwrap_err(), Error::InvalidArgument);
    let common = MemoryQuota::root(1 << 30);
    assert_eq!(common.charge_pages(B).unwrap_err(), Error::WrongType);
    assert_eq!((root.used(), common.used()), (0, 0));
}

/// A de MMIO, que precisa da plataforma, está em `vm::tests::large`.
#[test]
fn formas_de_dispositivo_dao_wrong_type() {
    let common = MemoryQuota::root(1 << 20);
    let mut space: CapSpace = CapSpace::new(&common).unwrap();
    let q = space
        .insert(Cap {
            object: Object::MemoryQuota(MemoryQuota::pages(B)),
            rights: default_rights(ObjectType::MemoryQuota),
            badge: 0,
        })
        .unwrap();
    let got = [
        space.obj_create_msi(q, None).err(),
        space.obj_create_isa(q, 1).err(),
        space.obj_create_io(q, 0x60, 1).err(),
    ];
    assert_eq!(got, [Some(Error::WrongType); 3]);
}
