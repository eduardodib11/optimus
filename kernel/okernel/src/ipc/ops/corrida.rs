//! O prazo de uma ponta vence numa CPU enquanto outra CPU a atende (T-888).
//!
//! Cada volta põe as duas operações para rodar ao mesmo tempo, em duas
//! threads do host. Nos dois resultados possíveis (o prazo antes ou depois do
//! encontro), ninguém perde mensagem, ninguém recebe mensagem vazia e cada
//! thread é acordada uma vez só.

use std::sync::Barrier;

use super::tests::{Fake, World, regs, world};
use super::*;
use crate::ipc::cancel;

const VOLTAS: usize = 20_000;

/// Roda `a` e `b` ao mesmo tempo sobre cada mundo que `antes` prepara, e
/// confere o que sobrou com `depois`.
fn correr<A: Send, B: Send>(
    antes: impl Fn(&World),
    a: impl Fn(&World) -> A + Sync,
    b: impl Fn(&World) -> B + Sync,
    depois: impl Fn(&World, A, B),
) {
    let mundos: std::vec::Vec<World> = (0..VOLTAS / 100).map(|_| world(Rights::SEND)).collect();
    let largada = Barrier::new(2);
    for _ in 0..100 {
        mundos.iter().for_each(&antes);
        let (ra, rb) = std::thread::scope(|s| {
            let lado = s.spawn(|| {
                let volta = |w| {
                    largada.wait();
                    b(w)
                };
                mundos.iter().map(volta).collect::<std::vec::Vec<_>>()
            });
            let volta = |w| {
                largada.wait();
                a(w)
            };
            let ra: std::vec::Vec<_> = mundos.iter().map(volta).collect();
            (ra, lado.join().unwrap())
        });
        for ((w, a), b) in mundos.iter().zip(ra).zip(rb) {
            depois(w, a, b);
            limpar(w);
        }
    }
}

/// Devolve o mundo ao começo: ninguém espera em lugar nenhum.
fn limpar(w: &World) {
    let ep = w.ep.as_endpoint().unwrap();
    for t in [&w.client.thread, &w.server.thread] {
        cancel(t, Error::TimedOut);
        ep.remove(t);
        *t.ipc().lock() = crate::ipc::IpcSlot::default();
    }
    assert!(!reply(w).pending());
}

/// O `Reply` do servidor.
fn reply(w: &World) -> Arc<Reply> {
    let (_, h) = split_recv_target(w.s_target);
    let object = cap(&w.server.space, h, Rights::SEND).unwrap().object;
    Arc::clone(object.as_reply().unwrap())
}

fn esperar(w: &World) {
    let r = regs(w.s_target, 0, &[]);
    let step = w.server.begin(&mut Fake::default(), Syscall::IpcRecv, &r);
    assert!(matches!(step, Ok(Step::Block { .. })));
}

fn pedir(w: &World, call: Syscall) -> (Result<Step, Error>, Fake) {
    let mut env = Fake::default();
    let step = w.client.begin(&mut env, call, &regs(w.c_ep, 0xAB, &[5]));
    (step, env)
}

fn vencer(t: &Arc<Thread>) -> bool {
    cancel(t, Error::TimedOut)
}

/// Quantas vezes `t` foi acordada por `env`.
fn acordadas(env: &Fake, t: &Arc<Thread>) -> usize {
    let todas = env.woken.iter().chain(&env.handoffs);
    todas.filter(|x| Arc::ptr_eq(x, t)).count()
}

#[test]
fn prazo_do_receptor_nao_derruba_quem_chama() {
    correr(
        esperar,
        |w| pedir(w, Syscall::IpcCall),
        |w| vencer(&w.server.thread),
        |w, (step, _), venceu| {
            let Ok(Step::Block { handoff, .. }) = step else {
                panic!("a chamada espera em vez de falhar: {step:?}");
            };
            let cliente = w.client.thread.ipc().lock();
            if venceu {
                assert!(handoff.is_none() && cliente.sending());
                assert_eq!(finish(&w.server.thread), Err(Error::TimedOut));
            } else {
                assert!(handoff.is_some() && cliente.awaiting_reply());
                assert_eq!(finish(&w.server.thread).unwrap().label, 0xAB);
                assert!(reply(w).holds(&w.client.thread));
            }
        },
    );
}

#[test]
fn prazo_de_quem_chama_nao_entrega_mensagem_vazia() {
    correr(
        |w| assert!(pedir(w, Syscall::IpcCall).0.is_ok()),
        |w| {
            let mut env = Fake::default();
            let r = regs(w.s_target, 0, &[]);
            (w.server.begin(&mut env, Syscall::IpcRecv, &r), env)
        },
        |w| vencer(&w.client.thread),
        |w, (step, env), venceu| {
            match step {
                Ok(Step::Done(out)) => assert_eq!((out.label, out.words[0]), (0xAB, 5)),
                Ok(Step::Block { .. }) => assert!(venceu),
                Err(e) => panic!("receber não falha: {e:?}"),
            }
            // O prazo venceu sempre: quem chama sai com ele, acordada por um
            // lado só, e o `Reply` do servidor fica livre.
            let slot = w.client.thread.ipc().lock();
            assert_eq!(slot.result, Err(Error::TimedOut));
            assert!(matches!(slot.blocked, Blocked::None));
            drop(slot);
            let acordada = acordadas(&env, &w.client.thread);
            assert_eq!(usize::from(venceu) + acordada, 1);
            assert!(!reply(w).pending());
        },
    );
}

#[test]
fn prazo_de_quem_envia_e_entrega_se_excluem() {
    correr(
        |w| assert!(pedir(w, Syscall::IpcSend).0.is_ok()),
        |w| {
            let mut env = Fake::default();
            let r = regs(w.s_target, 0, &[]);
            (w.server.begin(&mut env, Syscall::IpcRecv, &r), env)
        },
        |w| vencer(&w.client.thread),
        |w, (step, env), venceu| {
            let enviado = finish(&w.client.thread).map(drop);
            if let Ok(Step::Done(out)) = step {
                assert_eq!((venceu, out.label, enviado), (false, 0xAB, Ok(())));
                assert_eq!(acordadas(&env, &w.client.thread), 1);
            } else {
                assert_eq!((venceu, enviado), (true, Err(Error::TimedOut)));
                assert!(w.server.thread.ipc().lock().receiving());
            }
        },
    );
}

#[test]
fn prazo_de_quem_espera_a_resposta_e_a_resposta_se_excluem() {
    correr(
        |w| {
            esperar(w);
            assert!(pedir(w, Syscall::IpcCall).0.is_ok());
        },
        |w| {
            let mut env = Fake::default();
            let (_, h) = split_recv_target(w.s_target);
            let r = regs(u64::from(h.raw()), 0xCD, &[9]);
            (w.server.begin(&mut env, Syscall::IpcSend, &r), env)
        },
        |w| vencer(&w.client.thread),
        |w, (step, env), venceu| {
            let chegou = finish(&w.client.thread).map(|o| o.label);
            if venceu {
                assert_eq!(chegou, Err(Error::TimedOut));
                assert!(matches!(step, Err(Error::PeerClosed)), "{step:?}");
            } else {
                assert_eq!(chegou, Ok(0xCD));
                assert!(step.is_ok());
            }
            assert_eq!(acordadas(&env, &w.client.thread), usize::from(!venceu));
        },
    );
}
