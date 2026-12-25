//! Tabelas de capabilities em cadeia (T-858): soltar a ponta de uma cadeia
//! de `CapSpace`s, cada um com a única capability do anterior, não gasta a
//! pilha de kernel da thread (16 KiB) por elo.

use ostd::cap::{create, delete, mint};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::thread;

use crate::{Ctx, Outcome, child_quota, quota_pages};

/// Elos de cada cadeia: a destruição recursiva gastava mais de 400 bytes de
/// pilha por elo.
const CHAIN: usize = 40;
/// Cota da cadeia: cada tabela com uma folha custa cerca de 230 KiB.
const QUOTA: u64 = 16 << 20;

/// Guarda a única capability de `h` num `CapSpace` novo e devolve este.
fn wrap(q: Handle, h: Handle) -> Result<Handle, &'static str> {
    let space = create(q, ObjectType::CapSpace, 0).map_err(|_| "create(CapSpace)")?;
    mint(h, Rights::ALL, 0, Some(space)).map_err(|_| "mint")?;
    delete(h).map_err(|_| "delete")?;
    Ok(space)
}

/// Monta uma cadeia de [`CHAIN`] elos com `link`, solta a ponta e confere
/// que a cota volta inteira.
fn soltar(ctx: &Ctx, link: impl Fn(Handle, Handle) -> Result<Handle, &'static str>) -> Outcome {
    let q = child_quota(ctx, QUOTA)?;
    let before = quota_pages(q)?;
    let mut last = create(q, ObjectType::CapSpace, 0).map_err(|_| "create(CapSpace)")?;
    for _ in 0..CHAIN {
        last = link(q, last)?;
    }
    if quota_pages(q)? >= before {
        return Err("a cadeia não custou cota");
    }
    delete(last).map_err(|_| "delete da ponta")?;
    let after = quota_pages(q)?;
    let _ = delete(q);
    if after == before {
        Ok(())
    } else {
        Err("a cota não voltou inteira")
    }
}

/// Cada tabela guarda a capability da anterior.
pub fn tabelas(ctx: &Ctx) -> Outcome {
    soltar(ctx, wrap)
}

/// Cada tabela guarda a capability de uma thread, nunca iniciada, ligada à
/// tabela anterior.
pub fn threads(ctx: &Ctx) -> Outcome {
    soltar(ctx, |q, space| {
        let thread = create(q, ObjectType::Thread, 0).map_err(|_| "create(Thread)")?;
        let aspace = create(q, ObjectType::AddressSpace, 0).map_err(|_| "create(AddressSpace)")?;
        thread::bind(thread, space, aspace).map_err(|_| "bind")?;
        delete(aspace).map_err(|_| "delete(aspace)")?;
        delete(space).map_err(|_| "delete(space)")?;
        wrap(q, thread)
    })
}
