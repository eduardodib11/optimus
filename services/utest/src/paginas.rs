//! Testes das páginas de 2 MiB (T-812; ADR 0082): um objeto mapeado em mais
//! de um processo, um deles só para leitura, e o `vm_unmap` visto por toda
//! CPU.

use alloc::vec::Vec;

use ostd::cap::{create, delete, mint};
use ostd::kabi::exit::{CAUSE_EXITED, CAUSE_FAULTED};
use ostd::kabi::fault::{PAGE_FAULT, WORD_ADDR};
use ostd::kabi::vm::WRITE;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::vm::{self, Mapping, SELF};
use ostd::{ipc, thread};

use crate::vida::{Code, Kid, Stub, death, settle};
use crate::{Ctx, Outcome, child_quota};

/// Uma página grande.
const B: u64 = 2 << 20;
/// Onde o objeto fica, no `utest` e nos filhos.
const VA: u64 = 0x6_0000_0000;
/// O que o `utest` escreve no segundo bloco.
const MARK: u64 = 0x812;
/// Prazo de cada espera, folgado para o TCG.
const WAIT_NS: u64 = 10_000_000_000;

/// Roda `f` com uma cota comum e uma de `blocks` páginas grandes, e confere
/// que os blocos voltaram todos.
fn com_cotas(ctx: &Ctx, blocks: u64, f: impl FnOnce(Handle, Handle) -> Outcome) -> Outcome {
    let reserve = ctx.pages.ok_or("sem a cota de páginas grandes")?;
    let q = child_quota(ctx, 1 << 20)?;
    let pages =
        create(reserve, ObjectType::MemoryQuota, blocks * B).map_err(|_| "SPLIT da reserva")?;
    let result = f(q, pages).and_then(|()| {
        // As últimas referências somem logo depois da morte dos filhos.
        for _ in 0..10_000 {
            if let Ok(all) = create(pages, ObjectType::MemoryObject, blocks * B) {
                return delete(all).map_err(|_| "delete");
            }
            thread::yield_now();
        }
        Err("os blocos não voltaram à cota")
    });
    let _ = (delete(pages), delete(q));
    result
}

/// Um filho com `object` inteiro mapeado em [`VA`].
fn filho(q: Handle, code: &Code, object: Handle, flags: u64) -> Result<Kid, &'static str> {
    let kid = Kid::new(q, code, 0)?;
    vm::map(kid.aspace, object, VA, 0, 2 * B, flags).map_err(|_| "vm_map no filho")?;
    Ok(kid)
}

/// Roda `stub` em `kid` com `arg` e espera o processo morrer: causa e código.
fn roda(kid: &mut Kid, q: Handle, stub: Stub, arg: u64) -> Result<(u8, u64), &'static str> {
    kid.run(q, stub, arg, None)?;
    let until = ostd::time::now_ns() + WAIT_NS;
    loop {
        let d = death(kid.watch)?;
        if d.0 != 0 {
            return Ok(d);
        }
        if ostd::time::now_ns() > until {
            return Err("o filho não terminou");
        }
        thread::yield_now();
    }
}

/// Aceite da T-812: um objeto de duas páginas grandes no `utest` e em três
/// filhos ao mesmo tempo. O que um escreve os outros leem; quem só tem `READ`
/// não o mapeia com escrita, e a escrita dele morre de falta de página.
pub fn dois_processos(ctx: &Ctx) -> Outcome {
    com_cotas(ctx, 2, |q, pages| {
        let code = Code::new(ctx)?;
        let obj = create(pages, ObjectType::MemoryObject, 2 * B).map_err(|_| "obj_create")?;
        let ro = mint(obj, Rights::READ | Rights::MAP, 0, None).map_err(|_| "mint")?;
        let result = compartilha(q, &code, obj, ro);
        let _ = (delete(ro), delete(obj));
        result
    })
}

fn compartilha(q: Handle, code: &Code, obj: Handle, ro: Handle) -> Outcome {
    let mut map = Mapping::new(SELF, obj, VA, 2 * B, WRITE).map_err(|_| "vm_map")?;
    let second = usize::try_from(B).map_err(|_| "usize")?;
    let bytes = map.bytes_mut().ok_or("não gravável")?;
    if bytes.iter().step_by(4096).any(|&b| b != 0) {
        return Err("o objeto devia nascer zerado");
    }
    bytes[second..second + 8].copy_from_slice(&MARK.to_le_bytes());

    let mut writer = filho(q, code, obj, WRITE)?;
    let mut reader = filho(q, code, ro, 0)?;
    let mut intruder = filho(q, code, ro, 0)?;
    if vm::map(intruder.aspace, ro, VA + 2 * B, 0, B, WRITE) != Err(Error::AccessDenied) {
        return Err("mapear com escrita sem WRITE devia dar AccessDenied");
    }
    if roda(&mut writer, q, Stub::Store, VA + 8)? != (CAUSE_EXITED, VA + 8) {
        return Err("quem tem WRITE devia escrever");
    }
    if roda(&mut reader, q, Stub::Load, VA + B)? != (CAUSE_EXITED, MARK) {
        return Err("o filho só de leitura devia ler o segundo bloco");
    }
    if roda(&mut intruder, q, Stub::Store, VA + B)? != (CAUSE_FAULTED, PAGE_FAULT) {
        return Err("a escrita sem WRITE devia morrer de falta de página");
    }
    let word = |at: usize| {
        let b = map.bytes().get(at..at + 8)?;
        Some(u64::from_le_bytes(b.try_into().ok()?))
    };
    if word(8) != Some(VA + 8) || word(second) != Some(MARK) {
        return Err("a memória compartilhada não bate");
    }
    Ok(())
}

/// Aceite da T-812: com uma thread do filho lendo sem parar em cada outra CPU
/// (ou nesta, se for a única), o `vm_unmap` faz todas faltarem no endereço.
pub fn unmap_em_toda_cpu(ctx: &Ctx) -> Outcome {
    com_cotas(ctx, 2, |q, pages| {
        let code = Code::new(ctx)?;
        let obj = create(pages, ObjectType::MemoryObject, 2 * B).map_err(|_| "obj_create")?;
        let ep = create(ctx.quota, ObjectType::Endpoint, 0).map_err(|_| "endpoint")?;
        let result = derruba(q, &code, obj, ep);
        let _ = (delete(ep), delete(obj));
        result
    })
}

fn derruba(q: Handle, code: &Code, obj: Handle, ep: Handle) -> Outcome {
    let mut kid = filho(q, code, obj, 0)?;
    let their_ep = kid.give(ep, Rights::SEND)?;
    let (online, _) = thread::cpus().map_err(|_| "cpus")?;
    let online = usize::try_from(online).map_err(|_| "cpus")?;
    let first = usize::from(online > 1);
    for cpu in first..online {
        let t = kid.thread(q, Some(cpu))?;
        thread::set_exception_handler(t, Some(their_ep)).map_err(|_| "endpoint de exceções")?;
        crate::vida::start(t, Stub::LoadLoop, VA + B).map_err(|_| "thread_start")?;
    }
    settle(5);
    vm::unmap(kid.aspace, VA + B, B).map_err(|_| "vm_unmap")?;
    let mut replies = Vec::new();
    let mut verdict = Ok(());
    for _ in first..online {
        // Um `Reply` por falta: largá-lo encerraria quem espera nele.
        let reply = create(q, ObjectType::Reply, 0).map_err(|_| "reply")?;
        replies.push(reply);
        match ipc::recv(ep, reply, ostd::time::now_ns() + WAIT_NS) {
            Ok(r) if r.msg.label == PAGE_FAULT && r.msg.words[WORD_ADDR] == VA + B => {}
            Ok(_) => verdict = Err("falta diferente da esperada"),
            Err(_) => verdict = Err("uma CPU seguiu lendo a página desmapeada"),
        }
    }
    kid.destroy()?;
    for r in replies {
        let _ = delete(r);
    }
    verdict
}
