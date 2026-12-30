//! Testes no host de `Endpoint`, `Reply` e do cancelamento por prazo.

use alloc::sync::Arc;
use alloc::vec::Vec;

use kabi::ObjectType;

use super::*;
use crate::cap::obj_create;
use crate::sched::SchedContext;
use crate::vm::tests::platform;

fn thread(quota: &Arc<MemoryQuota>) -> Arc<Thread> {
    Arc::new(Thread::new(quota, platform(100).1).unwrap())
}

#[test]
fn obj_create_cobra_e_devolve() {
    let quota = MemoryQuota::root(1 << 20);
    let ep = obj_create(&quota, ObjectType::Endpoint, 0).unwrap();
    let reply = obj_create(&quota, ObjectType::Reply, 0).unwrap();
    assert_eq!(ep.object_type(), ObjectType::Endpoint);
    assert_eq!(reply.object_type(), ObjectType::Reply);
    assert!(ep.as_endpoint().is_ok() && ep.as_reply().is_err());
    assert!(reply.as_reply().is_ok() && reply.as_endpoint().is_err());
    assert!(quota.used() > 0);
    drop((ep, reply));
    assert_eq!(quota.used(), 0);
    for ty in [ObjectType::Endpoint, ObjectType::Reply] {
        assert_eq!(
            obj_create(&quota, ty, 1).unwrap_err(),
            Error::InvalidArgument
        );
        assert_eq!(
            obj_create(&MemoryQuota::root(8), ty, 0).unwrap_err(),
            Error::QuotaExceeded
        );
    }
}

#[test]
fn filas_fifo_e_remocao() {
    let quota = MemoryQuota::root(1 << 22);
    let ep = Endpoint::new(&quota).unwrap();
    let (a, b, c) = (thread(&quota), thread(&quota), thread(&quota));
    ep.push_sender(&a).unwrap();
    ep.push_sender(&b).unwrap();
    ep.push_receiver(&c).unwrap();
    assert_eq!(ep.queued(), (2, 1));
    assert!(ep.remove(&a));
    assert!(!ep.remove(&a));
    assert!(Arc::ptr_eq(&ep.pop_sender().unwrap(), &b));
    assert!(ep.pop_sender().is_none());
    assert!(Arc::ptr_eq(&ep.pop_receiver().unwrap(), &c));
    assert_eq!(ep.queued(), (0, 0));
}

/// Tirar o par ou entrar na fila é um passo só: nunca sobram um remetente
/// e um receptor ambos esperando (`NoMissedRendezvous`).
#[test]
fn encontro_ou_fila_num_passo() {
    let quota = MemoryQuota::root(1 << 22);
    let ep = Endpoint::new(&quota).unwrap();
    let (a, b, c) = (thread(&quota), thread(&quota), thread(&quota));
    let reply = Arc::new(Reply::new(&quota).unwrap());
    let sends = |t: &Arc<Thread>| t.ipc().lock().blocked = Blocked::Send(Weak::new());
    let receives = |t: &Arc<Thread>| {
        t.ipc().lock().blocked = Blocked::Recv(Weak::new(), Arc::clone(&reply), true);
    };
    // Sem par: o remetente entra na fila (ou, sem `queue`, só volta).
    assert!(
        ep.pop_receiver_or_push_sender(&a, false, || {})
            .unwrap()
            .is_none()
    );
    assert_eq!(ep.queued(), (0, 0));
    assert!(
        ep.pop_receiver_or_push_sender(&a, true, || sends(&a))
            .unwrap()
            .is_none()
    );
    assert_eq!(ep.queued(), (1, 0));
    // O receptor que chega acha o remetente e não entra.
    let (found, _) = ep
        .pop_sender_or_push_receiver(&b, true, || receives(&b))
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&found, &a));
    assert!(matches!(a.ipc().lock().blocked, Blocked::Taken(None)));
    assert_eq!(ep.queued(), (0, 0));
    // Sem remetente, o receptor entra; o remetente seguinte o acha.
    assert!(
        ep.pop_sender_or_push_receiver(&b, true, || receives(&b))
            .unwrap()
            .is_none()
    );
    assert_eq!(ep.queued(), (0, 1));
    let (found, (_, grant)) = ep
        .pop_receiver_or_push_sender(&c, true, || sends(&c))
        .unwrap()
        .unwrap();
    assert!(Arc::ptr_eq(&found, &b) && grant);
    assert_eq!(ep.queued(), (0, 0));
}

#[test]
fn reply_de_uso_unico() {
    let quota = MemoryQuota::root(1 << 22);
    let reply = Arc::new(Reply::new(&quota).unwrap());
    let (a, b) = (thread(&quota), thread(&quota));
    assert!(!reply.pending() && reply.grant().is_none());
    reply.bind(Arc::clone(&a), true).unwrap();
    assert_eq!(reply.bind(Arc::clone(&b), false), Err(Error::Busy));
    assert!(reply.holds(&a) && !reply.holds(&b));
    assert_eq!(reply.grant(), Some(true));
    assert!(!reply.remove(&b));
    a.ipc().lock().blocked = Blocked::Reply(Arc::downgrade(&reply));
    let (who, grant) = reply.take().unwrap();
    assert!(Arc::ptr_eq(&who, &a) && grant);
    assert!(reply.take().is_none());
    // O prazo de quem espera já venceu: o `Reply` fica vazio, sem ninguém.
    reply.bind(Arc::clone(&a), true).unwrap();
    assert!(reply.take().is_none() && !reply.pending());
    reply.bind(Arc::clone(&b), false).unwrap();
    assert!(reply.remove(&b) && !reply.pending());
}

#[test]
fn cancelar_tira_da_fila_e_do_reply() {
    let quota = MemoryQuota::root(1 << 22);
    let ep = Arc::new(Endpoint::new(&quota).unwrap());
    let reply = Arc::new(Reply::new(&quota).unwrap());
    let (a, b, c) = (thread(&quota), thread(&quota), thread(&quota));
    a.ipc().lock().blocked = Blocked::Send(Arc::downgrade(&ep));
    a.ipc().lock().out = Some(Outgoing::default());
    ep.push_sender(&a).unwrap();
    b.ipc().lock().blocked = Blocked::Reply(Arc::downgrade(&reply));
    reply.bind(Arc::clone(&b), false).unwrap();
    assert!(cancel(&a, Error::TimedOut));
    assert!(cancel(&b, Error::TimedOut));
    assert!(!cancel(&c, Error::TimedOut));
    assert_eq!(ep.queued(), (0, 0));
    assert!(!reply.pending());
    for t in [&a, &b] {
        let slot = t.ipc().lock();
        assert_eq!(slot.result, Err(Error::TimedOut));
        assert!(matches!(slot.blocked, Blocked::None) && slot.out.is_none());
    }
    // Endpoint já destruído: o cancelamento só limpa a thread.
    let gone = Arc::new(Endpoint::new(&quota).unwrap());
    c.ipc().lock().blocked = Blocked::Recv(Arc::downgrade(&gone), Arc::clone(&reply), true);
    drop(gone);
    assert!(cancel(&c, Error::TimedOut));
}

#[test]
fn buffer_de_ipc_so_alinhado_e_de_usuario() {
    let quota = MemoryQuota::root(1 << 22);
    let t = thread(&quota);
    assert_eq!(t.ipc_buffer(), None);
    t.set_ipc_buffer(0x50_0000).unwrap();
    assert_eq!(t.ipc_buffer(), Some(0x50_0000));
    for bad in [0x50_0008, 0x1000, kabi::vm::USER_END, 0xffff_ffff_ffff_f000] {
        assert_eq!(t.set_ipc_buffer(bad), Err(Error::InvalidArgument));
    }
    t.set_ipc_buffer(0).unwrap();
    assert_eq!(t.ipc_buffer(), None);
}

/// Filas que encheram e esvaziaram não seguram no heap mais do que o
/// endpoint pagou, e quem sai do meio também devolve o lugar (T-881).
#[test]
fn filas_vazias_devolvem_a_memoria() {
    let quota = MemoryQuota::root(4 << 20);
    let ep = Endpoint::new(&quota).unwrap();
    let all: Vec<_> = (0..64).map(|_| thread(&quota)).collect();
    for t in &all {
        ep.push_sender(t).unwrap();
        ep.push_receiver(t).unwrap();
    }
    // Metade sai por prazo ou encerramento, a outra é atendida.
    for t in &all[..32] {
        assert!(ep.remove(t) && ep.remove(t));
    }
    while ep.pop_sender().is_some() && ep.pop_receiver().is_some() {}
    let q = ep.queues.lock();
    let kept = q.senders.capacity() + q.receivers.capacity();
    assert!((kept * size_of::<Arc<Thread>>()) as u64 <= 2 * WaitQueue::<Arc<Thread>>::KEPT_BYTES);
}

/// Uma thread com `SchedContext` próprio.
fn scheduled(quota: &Arc<MemoryQuota>) -> (Arc<Thread>, Arc<SchedContext>) {
    let t = thread(quota);
    let sc = Arc::new(SchedContext::new(quota.charge(64).unwrap()));
    t.bind_sched(Arc::clone(&sc)).unwrap();
    (t, sc)
}

fn runs_on(t: &Thread, sc: &Arc<SchedContext>) -> bool {
    t.sched_context().is_some_and(|now| Arc::ptr_eq(&now, sc))
}

#[test]
fn doacao_vai_e_volta_com_a_chamada() {
    let quota = MemoryQuota::root(1 << 22);
    let (server, own) = scheduled(&quota);
    let (a, sc_a) = scheduled(&quota);
    let (b, sc_b) = scheduled(&quota);
    let reply = Arc::new(Reply::new(&quota).unwrap());
    let wait = |t: &Thread, r| t.ipc().lock().blocked = Blocked::Reply(Arc::downgrade(r));

    // Resposta pelo caminho comum e, depois, pelo rápido.
    reply.bind_donating(&a, true, &server).unwrap();
    assert!(runs_on(&server, &sc_a) && reply.holds(&a));
    assert_eq!(reply.bind_donating(&b, true, &server), Err(Error::Busy));
    assert!(runs_on(&server, &sc_a), "a recusa não mexe na doação");
    wait(&a, &reply);
    assert!(reply.take().is_some() && runs_on(&server, &own));
    reply.bind_donating(&a, true, &server).unwrap();
    wait(&a, &reply);
    assert!(reply.take_on(a.cpu(), &server, |_| ()).is_some());
    assert!(runs_on(&server, &own));

    // Duas chamadas atendidas ao mesmo tempo: o fim da primeira não tira o
    // que a segunda doou, nem quando as duas doaram o mesmo `SchedContext`.
    let other = Arc::new(Reply::new(&quota).unwrap());
    reply.bind_donating(&a, true, &server).unwrap();
    other.bind_donating(&b, true, &server).unwrap();
    assert!(reply.remove(&a) && runs_on(&server, &sc_b));
    reply.bind_donating(&b, true, &server).unwrap();
    assert!(other.remove(&b) && runs_on(&server, &sc_b));

    // `Reply` destruído sem resposta, e servidor que morre antes dela.
    wait(&b, &reply);
    drop(reply);
    assert!(runs_on(&server, &own));
    assert_eq!(b.ipc().lock().result, Err(Error::PeerClosed));
    other.bind_donating(&a, true, &server).unwrap();
    drop(server);
    assert!(other.remove(&a));
    assert_eq!(Arc::strong_count(&sc_a), 2, "só o teste e `a` seguram");
}

#[test]
fn has_senders_acompanha_a_fila() {
    let quota = MemoryQuota::root(1 << 22);
    let ep = Endpoint::new(&quota).unwrap();
    let (a, b) = (thread(&quota), thread(&quota));
    assert!(!ep.has_senders());
    ep.push_sender(&a).unwrap();
    ep.push_sender(&b).unwrap();
    assert!(ep.remove(&a) && ep.has_senders());
    assert!(ep.remove(&b) && !ep.has_senders());
    ep.push_receiver(&a).unwrap();
    assert!(!ep.has_senders() && ep.remove(&a));
    ep.push_sender(&a).unwrap();
    assert!(ep.pop_sender().is_some() && !ep.has_senders());
    assert!(
        ep.pop_receiver_or_push_sender(&a, true, || ())
            .unwrap()
            .is_none()
    );
    assert!(ep.has_senders());
    // `a` não espera em `Send`: sai da fila sem ser atendida.
    let mut marked = false;
    let got = ep.pop_sender_or_push_receiver(&b, true, || marked = true);
    assert!(got.unwrap().is_none() && marked && !ep.has_senders());
    ep.push_sender(&a).unwrap();
    ep.close();
    assert!(!ep.has_senders());
}

#[test]
fn referencia_fraca_guardada_e_reaproveitada() {
    let quota = MemoryQuota::root(1 << 22);
    let ep = Arc::new(Endpoint::new(&quota).unwrap());
    let reply = Arc::new(Reply::new(&quota).unwrap());
    let t = thread(&quota);
    for _ in 0..3 {
        let mut slot = t.ipc().lock();
        slot.wait_sender(&ep, &reply, true);
        assert!(matches!(&slot.blocked, Blocked::Recv(e, ..) if e.as_ptr() == Arc::as_ptr(&ep)));
        assert!(slot.claim_receiver().is_some());
        slot.answered(Message::default(), 7);
        slot.wait_reply(&reply);
        assert!(slot.awaiting_reply());
        slot.answered(Message::default(), 0);
        assert!(matches!(slot.blocked, Blocked::None));
        // Uma só por objeto, por mais voltas que a thread dê.
        assert_eq!((Arc::weak_count(&ep), Arc::weak_count(&reply)), (1, 1));
    }
    // Outro objeto troca a guardada; a velha é solta.
    let new = Arc::new(Reply::new(&quota).unwrap());
    t.ipc().lock().wait_reply(&new);
    assert_eq!((Arc::weak_count(&reply), Arc::weak_count(&new)), (0, 1));
}
