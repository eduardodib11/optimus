//! Testes no host de `obj_create` com a cota de páginas grandes (T-811;
//! ADR 0082, itens 1 e 5).

use kabi::mem::{COMMIT, HIDE, LAZY, ZERO};

use super::*;
use crate::mm::reserve::{BLOCK_BYTES, BLOCK_PAGES};

const B: u64 = BLOCK_BYTES;

/// `CapSpace` com a cota comum e uma de páginas grandes com `rights`.
fn with_pages(rights: Rights) -> (Arc<MemoryQuota>, Arc<SharedCapSpace>, u64) {
    platform::install(fake_platform(1000).1);
    let (_, space, _) = setup();
    let pages = MemoryQuota::pages(4 * B);
    let cap = Cap {
        object: Object::MemoryQuota(Arc::clone(&pages)),
        rights,
        badge: 0,
    };
    let q = space.lock().insert(cap).unwrap();
    (pages, space, u64::from(q.raw()))
}

#[test]
fn obj_create_zera_em_fatias_preemptiveis() {
    let (pages, space, q) = with_pages(Rights::CREATE);
    let ty = ObjectType::MemoryObject.to_raw();
    let mut env = Fake::default();
    let a = [q, ty, 2 * B, 0, 0, 0];
    let [m, ..] = invoke(&space, Syscall::ObjCreate, a, 4, &mut env).unwrap();
    let slices = u32::try_from((2 * BLOCK_PAGES).div_ceil(MEM_OP_SLICE)).unwrap();
    assert_eq!(env.preempts, slices - 1, "uma preempção entre fatias");
    assert_eq!(pages.used(), 2 * B);
    // Nasce sem `EXEC`: pesos nunca viram código (item 4).
    let rights = get(&space, m).rights;
    assert_eq!(rights, Rights::READ | Rights::WRITE | Rights::MAP);
    let op = |op| call(&space, Syscall::MemOp, [m, op, 0, B, 0, 0]);
    assert_eq!((op(ZERO), op(COMMIT)), (Ok([0; 3]), Ok([0; 3])));
    assert_eq!(op(HIDE), Err(Error::AccessDenied));
    call(&space, Syscall::CapDelete, [m, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(pages.used(), 0);
}

#[test]
fn obj_create_confere_direitos_flags_e_tamanho() {
    let (pages, space, q) = with_pages(Rights::CREATE);
    let mem = ObjectType::MemoryObject.to_raw();
    let quota = ObjectType::MemoryQuota.to_raw();
    let new =
        |q, ty, args, flags| call(&space, Syscall::ObjCreate, [q, ty, args, flags, 0, 0]).map(drop);
    assert_eq!(new(q, mem, B, LAZY), Err(Error::WrongType));
    assert_eq!(new(q, mem, B, 4), Err(Error::InvalidArgument));
    assert_eq!(new(q, mem, B + PAGE_SIZE, 0), Err(Error::InvalidArgument));
    assert_eq!(new(q, mem, 5 * B, 0), Err(Error::QuotaExceeded));
    // `SPLIT` é direito à parte, como nas outras cotas.
    assert_eq!(new(q, quota, B, 0), Err(Error::AccessDenied));
    let split = u64::from(Rights::SPLIT.bits());
    let (_, space2, q2) = with_pages(Rights::CREATE | Rights::SPLIT);
    let [no_create, ..] = call(&space2, Syscall::CapMint, [q2, split, 0, 0, 0, 0]).unwrap();
    let a = [no_create, mem, B, 0, 0, 0];
    assert_eq!(
        call(&space2, Syscall::ObjCreate, a),
        Err(Error::AccessDenied)
    );
    assert_eq!(pages.used(), 0);
}
