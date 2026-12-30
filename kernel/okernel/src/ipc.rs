//! `Endpoint` e `Reply` (T-208; SDD v1.0, seções 6.1, 6.2 e 6.7; spec
//! `docs/spec/tla/Ipc.tla`).
//!
//! Um [`Endpoint`] é um ponto de encontro síncrono: duas filas FIFO, de
//! remetentes e de receptores bloqueados, das quais no máximo uma tem
//! alguém (`NoMissedRendezvous`). Um [`Reply`] guarda quem fez `ipc_call`
//! até a resposta; é de uso único: responder o esvazia.
//!
//! O que a thread leva ou recebe fica no [`IpcSlot`] dela: a mensagem de
//! saída enquanto espera na fila de envio, a de entrada entregue por quem a
//! acordou, onde está bloqueada e o resultado da espera. As syscalls ficam
//! em [`ops`].
//!
//! Quando a última capability de um `Endpoint` ou `Reply` some, o objeto
//! morre e quem esperava nele acorda com `PeerClosed` (pela
//! [`Platform`](crate::platform::Platform) da thread), em vez de esperar
//! para sempre.
//!
//! Travas (seção 6.9): a fila do objeto (`Endpoint` ou `Reply`) antes do
//! `IpcSlot` de uma thread; nada aqui segura duas delas ao mesmo tempo.
//! As filas crescem no heap por conta de quem espera, não de quem criou o
//! objeto ([`WaitQueue`], T-881).

#![forbid(unsafe_code)]

use alloc::sync::{Arc, Weak};
use core::fmt;

use core::sync::atomic::{AtomicBool, Ordering};

use kabi::ipc::MsgInfo;
use kabi::{Badge, Error, Handle, MSG_MAX_CAPS, MSG_REG_WORDS};

use crate::cap::object::object_bytes;
use crate::cap::{Charge, MemoryQuota, SharedCapSpace};
use crate::futex::FUTEXES;
use crate::notify::Notification;
use crate::sync::{LockClass, SpinLock};
use crate::thread::Thread;
use crate::waitq::WaitQueue;

pub mod fast;
pub mod ops;

/// Rótulo, `info` e palavras em registradores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    /// Rótulo de 64 bits.
    pub label: u64,
    /// Contagens e flags.
    pub info: MsgInfo,
    /// Palavras 0 a 5.
    pub words: [u64; MSG_REG_WORDS],
}

/// O que um remetente leva: a mensagem, os handles das capabilities a
/// transferir (conferidos no envio e copiados na entrega, como filhas das
/// originais) e o badge da capability do endpoint.
#[derive(Debug, Default)]
pub struct Outgoing {
    /// Registradores da mensagem.
    pub msg: Message,
    /// `CapSpace` do remetente, se a mensagem leva capabilities.
    pub from: Option<Weak<SharedCapSpace>>,
    /// Handles, em `from`, das capabilities a transferir.
    pub caps: [Option<Handle>; MSG_MAX_CAPS],
    /// Badge entregue ao receptor.
    pub badge: Badge,
    /// `ipc_call`: espera a resposta.
    pub call: bool,
}

/// Onde a thread está bloqueada por IPC.
#[derive(Debug, Default)]
pub enum Blocked {
    /// Em lugar nenhum.
    #[default]
    None,
    /// Na fila de envio do endpoint (`SendBlk`/`CallBlk` da spec).
    Send(Weak<Endpoint>),
    /// Na fila de receptores, com o `Reply` onde guardar quem chamar e se a
    /// capability do endpoint tem `GRANT` (que vale para a resposta).
    Recv(Weak<Endpoint>, Arc<Reply>, bool),
    /// Esperando a resposta guardada no `Reply` (`WaitReply`).
    Reply(Weak<Reply>),
    /// Esperando numa `Notification` (`ntfy_wait`; T-348): fora do IPC, mas
    /// publicado aqui para o encerramento achar a fila.
    Notify(Weak<Notification>),
    /// Esperando num futex, com a chave (`futex_wait`; T-348).
    Futex(u64),
    /// Já fora da fila ou do `Reply`: quem a tirou, noutra CPU, a atende e a
    /// acorda. Guarda o erro do prazo (ou do encerramento) que vencer nesse
    /// meio, que [`cancel`] não pode mais aplicar (T-888).
    Taken(Option<Error>),
}

/// Estado de IPC de uma thread.
#[derive(Debug)]
pub struct IpcSlot {
    /// Mensagem de saída enquanto espera na fila de envio.
    pub out: Option<Outgoing>,
    /// Última mensagem entregue.
    pub inbox: Message,
    /// Badge da última mensagem entregue.
    pub badge: Badge,
    /// Onde está bloqueada.
    pub blocked: Blocked,
    /// Resultado da espera, gravado por quem acorda a thread.
    pub result: Result<(), Error>,
    /// O `Endpoint` e o `Reply` da última espera atendida (T-904): quem volta
    /// a esperar no mesmo, o caso de todo servidor e de todo cliente de um
    /// só, reaproveita a referência fraca em vez de contar outra. Seguram a
    /// memória do objeto (que a thread paga, [`KEPT_BYTES`]), nunca o objeto.
    last_ep: Weak<Endpoint>,
    last_reply: Weak<Reply>,
}

/// Bytes que as referências fracas guardadas num [`IpcSlot`] podem segurar
/// depois de o `Endpoint` e o `Reply` morrerem, cobrados com a thread.
pub(crate) const KEPT_BYTES: u64 = object_bytes::<Endpoint>() + object_bytes::<Reply>();

/// Referência fraca a `to`: a de `kept`, se for a ele, ou uma nova.
fn weak_to<T>(kept: &mut Weak<T>, to: &Arc<T>) -> Weak<T> {
    // Enquanto o `Weak` existe a memória não é reaproveitada, então o mesmo
    // endereço é o mesmo objeto.
    let kept = core::mem::take(kept);
    if core::ptr::eq(kept.as_ptr(), Arc::as_ptr(to)) {
        kept
    } else {
        Arc::downgrade(to)
    }
}

impl Default for IpcSlot {
    fn default() -> Self {
        Self {
            out: None,
            inbox: Message::default(),
            badge: 0,
            blocked: Blocked::None,
            result: Ok(()),
            last_ep: Weak::new(),
            last_reply: Weak::new(),
        }
    }
}

/// O que um receptor traz da fila: o `Reply` onde guardar quem chama e se a
/// resposta pode levar capabilities.
type Receiving = (Arc<Reply>, bool);

impl IpcSlot {
    /// A thread está numa fila de envio.
    #[must_use]
    pub const fn sending(&self) -> bool {
        matches!(self.blocked, Blocked::Send(_))
    }

    /// A thread está numa fila de receptores.
    #[must_use]
    pub const fn receiving(&self) -> bool {
        matches!(self.blocked, Blocked::Recv(..))
    }

    /// Tira de `Recv` a thread que saiu da fila de receptores, para atendê-la:
    /// o `Reply` dela e se a resposta pode levar capabilities. `None` se o
    /// prazo dela venceu antes.
    fn claim_receiver(&mut self) -> Option<Receiving> {
        match core::mem::replace(&mut self.blocked, Blocked::Taken(None)) {
            Blocked::Recv(ep, reply, grant) => {
                self.last_ep = ep;
                Some((reply, grant))
            }
            other => {
                self.blocked = other;
                None
            }
        }
    }

    /// Como [`claim_receiver`](Self::claim_receiver), de quem saiu da fila
    /// de envio: a mensagem dela.
    fn claim_sender(&mut self) -> Option<Outgoing> {
        if !self.sending() {
            return None;
        }
        self.blocked = Blocked::Taken(None);
        Some(self.out.take().unwrap_or_default())
    }

    /// A thread passa a esperar em `blocked`, sem nada recebido ainda.
    fn wait(&mut self, blocked: Blocked, out: Option<Outgoing>) {
        self.blocked = blocked;
        self.out = out;
        self.result = Err(Error::Cancelled);
    }

    /// Passa a esperar um remetente em `ep`, com `reply` para quem chamar e
    /// `grant` como em [`Blocked::Recv`].
    fn wait_sender(&mut self, ep: &Arc<Endpoint>, reply: &Arc<Reply>, grant: bool) {
        let ep = weak_to(&mut self.last_ep, ep);
        self.wait(Blocked::Recv(ep, Arc::clone(reply), grant), None);
    }

    /// Passa a esperar a resposta de `reply`.
    fn wait_reply(&mut self, reply: &Arc<Reply>) {
        let reply = weak_to(&mut self.last_reply, reply);
        self.wait(Blocked::Reply(reply), None);
    }

    /// A espera acabou: `msg` chegou, com `badge`.
    fn answered(&mut self, msg: Message, badge: Badge) {
        self.inbox = msg;
        self.badge = badge;
        self.result = Ok(());
        if let Blocked::Reply(reply) = core::mem::take(&mut self.blocked) {
            self.last_reply = reply;
        }
    }

    /// A thread espera uma resposta.
    #[must_use]
    pub const fn awaiting_reply(&self) -> bool {
        matches!(self.blocked, Blocked::Reply(_))
    }
}

#[derive(Default)]
struct Queues {
    senders: WaitQueue<Arc<Thread>>,
    receivers: WaitQueue<Arc<Thread>>,
    /// Fechado por `cap_delete(DESTROY)` (ADR 0035, item 4): ninguém mais
    /// entra nas filas.
    closed: bool,
}

/// Ponto de IPC síncrono.
pub struct Endpoint {
    _charge: Charge,
    queues: SpinLock<Queues>,
    /// Havia remetente na fila na última mudança dela: gravado com a trava
    /// das filas e lido sem ela por [`Endpoint::has_senders`].
    sending: AtomicBool,
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (s, r) = self.queued();
        write!(f, "Endpoint({s} remetentes, {r} receptores)")
    }
}

/// Põe `t` no fim da fila, com `mark` logo antes de entrar (e só se couber).
fn push_marked(
    queue: &mut WaitQueue<Arc<Thread>>,
    t: &Arc<Thread>,
    mark: impl FnOnce(),
) -> Result<(), Error> {
    queue.push_with(|| {
        mark();
        Arc::clone(t)
    })
}

fn remove(queue: &mut WaitQueue<Arc<Thread>>, t: &Thread) -> bool {
    let at = queue.iter().position(|q| core::ptr::eq(Arc::as_ptr(q), t));
    at.and_then(|i| queue.remove(i)).is_some()
}

impl Endpoint {
    /// Endpoint sem ninguém, cobrado de `quota` com os lugares que as filas
    /// guardam vazias.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota.
    pub fn new(quota: &Arc<MemoryQuota>) -> Result<Self, Error> {
        let kept = 2 * WaitQueue::<Arc<Thread>>::KEPT_BYTES;
        Ok(Self {
            _charge: quota.charge(object_bytes::<Self>() + kept)?,
            queues: SpinLock::with_class(LockClass::Object, Queues::default()),
            sending: AtomicBool::new(false),
        })
    }

    /// Atualiza [`Endpoint::sending`] depois de mexer na fila de envio.
    fn note_senders(&self, q: &Queues) {
        self.sending.store(!q.senders.is_empty(), Ordering::Relaxed);
    }

    /// Remetentes e receptores na fila.
    #[must_use]
    pub fn queued(&self) -> (usize, usize) {
        let q = self.queues.lock();
        (q.senders.len(), q.receivers.len())
    }

    /// As duas filas, na ordem (para testes e invariantes).
    #[must_use]
    pub fn snapshot(&self) -> (alloc::vec::Vec<Arc<Thread>>, alloc::vec::Vec<Arc<Thread>>) {
        let q = self.queues.lock();
        (
            q.senders.iter().cloned().collect(),
            q.receivers.iter().cloned().collect(),
        )
    }

    /// Primeiro receptor da fila.
    pub fn pop_receiver(&self) -> Option<Arc<Thread>> {
        self.queues.lock().receivers.pop_front()
    }

    /// Primeiro remetente da fila.
    pub fn pop_sender(&self) -> Option<Arc<Thread>> {
        let mut q = self.queues.lock();
        let s = q.senders.pop_front();
        self.note_senders(&q);
        s
    }

    /// Põe `t` no fim da fila de envio.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem memória para a fila;
    /// [`Error::PeerClosed`] se o endpoint foi fechado.
    pub fn push_sender(&self, t: &Arc<Thread>) -> Result<(), Error> {
        let mut q = self.queues.lock();
        if q.closed {
            return Err(Error::PeerClosed);
        }
        let pushed = q.senders.push(Arc::clone(t));
        self.note_senders(&q);
        pushed
    }

    /// Põe `t` no fim da fila de receptores.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem memória para a fila;
    /// [`Error::PeerClosed`] se o endpoint foi fechado.
    pub fn push_receiver(&self, t: &Arc<Thread>) -> Result<(), Error> {
        let mut q = self.queues.lock();
        if q.closed {
            return Err(Error::PeerClosed);
        }
        q.receivers.push(Arc::clone(t))
    }

    /// `cap_delete(DESTROY)` (ADR 0035, item 4): fecha o endpoint. Quem
    /// espera nas filas acorda com `PeerClosed`, como na destruição, e quem
    /// chegar depois recebe `PeerClosed` sem entrar.
    pub fn close(&self) {
        let (senders, receivers) = {
            let mut q = self.queues.lock();
            q.closed = true;
            let all = (
                core::mem::take(&mut q.senders),
                core::mem::take(&mut q.receivers),
            );
            self.note_senders(&q);
            all
        };
        let me = core::ptr::from_ref(self).cast();
        for t in senders.into_iter().chain(receivers) {
            close(t, me);
        }
    }

    /// O endpoint foi fechado por [`close`](Self::close).
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.queues.lock().closed
    }

    /// `Deliver` da spec `Ipc.tla`, num passo só sob a trava das filas:
    /// tira o primeiro receptor ou, se não houver (e `queue`), põe `t` no
    /// fim da fila de envio. Dois passos separados deixariam, com duas
    /// CPUs, um remetente e um receptor ambos na fila, esperando um pelo
    /// outro (`NoMissedRendezvous`).
    ///
    /// `mark` roda, com a trava das filas na mão, logo antes de `t` entrar
    /// na fila: marca `t` como bloqueada (a trava do slot de IPC vem depois
    /// da do objeto), já que outra CPU pode tirá-la de lá assim que a trava
    /// for solta. Quem acha par não é marcado (T-331).
    ///
    /// O receptor sai da fila já como [`Blocked::Taken`], com o `Reply` dele:
    /// o prazo que vencer depois não o tira de quem o atende. Um cujo prazo
    /// venceu antes, e que ainda não saiu da fila, é pulado (T-888).
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem memória para a fila;
    /// [`Error::PeerClosed`] se o endpoint foi fechado. Nos dois, `mark`
    /// não roda.
    pub fn pop_receiver_or_push_sender(
        &self,
        t: &Arc<Thread>,
        queue: bool,
        mark: impl FnOnce(),
    ) -> Result<Option<(Arc<Thread>, Receiving)>, Error> {
        let mut q = self.queues.lock();
        if q.closed {
            return Err(Error::PeerClosed);
        }
        while let Some(r) = q.receivers.pop_front() {
            let claimed = r.ipc().lock().claim_receiver();
            if let Some(recv) = claimed {
                return Ok(Some((r, recv)));
            }
        }
        if queue {
            push_marked(&mut q.senders, t, mark)?;
            self.note_senders(&q);
        }
        Ok(None)
    }

    /// `RecvPart` da spec `Ipc.tla`, num passo só: tira o primeiro
    /// remetente ou, se não houver (e `queue`), põe `t` no fim da fila de
    /// receptores, marcada por `mark`. Ver
    /// [`Endpoint::pop_receiver_or_push_sender`]; o remetente também sai como
    /// [`Blocked::Taken`], com a mensagem dele.
    ///
    /// # Errors
    ///
    /// Os de [`Endpoint::pop_receiver_or_push_sender`]; `mark` não roda.
    pub fn pop_sender_or_push_receiver(
        &self,
        t: &Arc<Thread>,
        queue: bool,
        mark: impl FnOnce(),
    ) -> Result<Option<(Arc<Thread>, Outgoing)>, Error> {
        let mut q = self.queues.lock();
        if q.closed {
            return Err(Error::PeerClosed);
        }
        while let Some(s) = q.senders.pop_front() {
            self.note_senders(&q);
            let claimed = s.ipc().lock().claim_sender();
            if let Some(out) = claimed {
                return Ok(Some((s, out)));
            }
        }
        if queue {
            push_marked(&mut q.receivers, t, mark)?;
        }
        Ok(None)
    }

    /// Há remetente na fila (o caminho rápido de `ipc_reply_recv` só vale
    /// sem ninguém para receber). Lido sem a trava (T-904): só escolhe o
    /// caminho, e um remetente que chegue de outra CPU no meio é achado por
    /// [`Endpoint::pop_sender_or_push_receiver`].
    #[must_use]
    #[inline]
    pub fn has_senders(&self) -> bool {
        self.sending.load(Ordering::Relaxed)
    }

    /// Caminho rápido de `ipc_call` (`Deliver` da spec): com a trava das
    /// filas na mão, passa o primeiro receptor a `take`, que confere se ele
    /// serve e o atende (com a trava do slot dele, que vem depois); só então
    /// ele sai da fila. Nada muda se a fila está vazia ou `take` recusa.
    pub fn take_receiver<T>(
        &self,
        take: impl FnOnce(&Arc<Thread>) -> Option<T>,
    ) -> Option<(Arc<Thread>, T)> {
        let mut q = self.queues.lock();
        if q.closed {
            return None;
        }
        let got = take(q.receivers.front()?)?;
        let r = q.receivers.pop_front()?;
        Some((r, got))
    }

    /// Tira `t` de qualquer das filas; falso se não estava em nenhuma.
    pub fn remove(&self, t: &Thread) -> bool {
        let mut q = self.queues.lock();
        let was_sending = remove(&mut q.senders, t);
        self.note_senders(&q);
        was_sending || remove(&mut q.receivers, t)
    }
}

/// Quem espera a resposta e se ela pode levar capabilities.
type Caller = (Arc<Thread>, bool);

/// Capability de resposta de uso único.
pub struct Reply {
    _charge: Charge,
    pending: SpinLock<Pending>,
}

/// A chamada pendente de um [`Reply`], numa trava só (T-904).
#[derive(Default)]
struct Pending {
    caller: Option<Caller>,
    donation: Option<Donation>,
}

/// Quem atende a chamada, com o `SchedContext` que recebeu de quem chamou
/// (seção 6.6), e a senha da doação ([`Thread::donate`]), devolvida quando a
/// espera acaba.
type Donation = (Weak<Thread>, u64);

/// Devolve `donation`, se houver. Se quem a recebeu é `me`, que está vivo (é
/// quem chama), devolve direto, sem promover o `Weak`. Sem a trava do `Reply`
/// na mão: a última referência ao `SchedContext` ou à thread pode ir aqui.
fn end_donation(donation: Option<Donation>, me: Option<&Thread>) {
    let Some((server, ticket)) = donation else {
        return;
    };
    match me {
        Some(me) if core::ptr::eq(server.as_ptr(), me) => me.undonate(ticket),
        _ => {
            if let Some(server) = server.upgrade() {
                server.undonate(ticket);
            }
        }
    }
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Reply(pendente: {})", self.pending())
    }
}

impl Reply {
    /// `Reply` vazio, cobrado de `quota`.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota.
    pub fn new(quota: &Arc<MemoryQuota>) -> Result<Self, Error> {
        Ok(Self {
            _charge: quota.charge(object_bytes::<Self>())?,
            pending: SpinLock::with_class(LockClass::Object, Pending::default()),
        })
    }

    /// Há alguém esperando a resposta.
    #[must_use]
    pub fn pending(&self) -> bool {
        self.pending.lock().caller.is_some()
    }

    /// Se a resposta pendente pode transferir capabilities.
    #[must_use]
    pub fn grant(&self) -> Option<bool> {
        self.pending.lock().caller.as_ref().map(|c| c.1)
    }

    /// Verdadeiro se `t` é quem espera.
    #[must_use]
    pub fn holds(&self, t: &Thread) -> bool {
        self.pending
            .lock()
            .caller
            .as_ref()
            .is_some_and(|c| core::ptr::eq(Arc::as_ptr(&c.0), t))
    }

    /// Guarda `caller`; `grant` diz se a resposta pode levar capabilities.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] se já há alguém esperando.
    pub fn bind(&self, caller: Arc<Thread>, grant: bool) -> Result<(), Error> {
        let mut p = self.pending.lock();
        if p.caller.is_some() {
            return Err(Error::Busy);
        }
        p.caller = Some((caller, grant));
        Ok(())
    }

    /// Como [`bind`](Self::bind), e `server` passa a atender a chamada com o
    /// `SchedContext` de quem chamou (seção 6.6), até a resposta (ou até a
    /// espera acabar de outro jeito).
    ///
    /// # Errors
    ///
    /// Os de [`bind`](Self::bind); nada é doado.
    pub fn bind_donating(
        &self,
        caller: &Arc<Thread>,
        grant: bool,
        server: &Arc<Thread>,
    ) -> Result<(), Error> {
        // A troca de `SchedContext` fica na trava do `Reply` (a da folha do
        // escalonador vem depois da do objeto). O que `server` tinha sai
        // depois dela: a última referência pode ir ali.
        let mut p = self.pending.lock();
        if p.caller.is_some() {
            return Err(Error::Busy);
        }
        p.caller = Some((Arc::clone(caller), grant));
        let old = caller.sched_context().and_then(|sc| {
            let (ticket, old) = server.donate(sc);
            p.donation = Some((Arc::downgrade(server), ticket));
            old
        });
        drop(p);
        drop(old);
        Ok(())
    }

    /// Consome a resposta: devolve quem espera (uma vez só), já como
    /// [`Blocked::Taken`]. `None` também se o prazo dela venceu antes, e a
    /// thread que a cancela ainda não a tirou daqui (T-888).
    pub fn take(&self) -> Option<Caller> {
        let (caller, waits, donation) = {
            let mut p = self.pending.lock();
            let caller = p.caller.take();
            let waits = caller.as_ref().is_some_and(|(t, _)| {
                let mut slot = t.ipc().lock();
                let waits = self.awaited_by(&slot);
                if waits {
                    slot.blocked = Blocked::Taken(None);
                }
                waits
            });
            (caller, waits, p.donation.take())
        };
        end_donation(donation, None);
        caller.filter(|_| waits)
    }

    /// Se a thread de `slot` espera a resposta deste `Reply`.
    fn awaited_by(&self, slot: &IpcSlot) -> bool {
        matches!(&slot.blocked, Blocked::Reply(r) if core::ptr::eq(r.as_ptr(), self))
    }

    /// Caminho rápido de `ipc_reply_recv` (ADR 0058, item 2): consome a
    /// resposta numa trava só, se quem espera está na CPU `cpu`, fora dela
    /// (a pilha livre), para a troca direta; senão nada muda. `answer` a
    /// atende ali mesmo, com a trava do slot dela na mão, para o prazo não
    /// vencer no meio (T-888). `me` é quem responde, que costuma ser quem
    /// recebeu a doação.
    pub fn take_on(
        &self,
        cpu: u32,
        me: &Thread,
        answer: impl FnOnce(&mut IpcSlot),
    ) -> Option<Caller> {
        let mut p = self.pending.lock();
        let (t, _) = p.caller.as_ref()?;
        if t.cpu() != cpu || t.on_cpu() {
            return None;
        }
        {
            let mut slot = t.ipc().lock();
            if !self.awaited_by(&slot) {
                return None;
            }
            answer(&mut slot);
        }
        let (caller, donation) = (p.caller.take(), p.donation.take());
        drop(p);
        end_donation(donation, Some(me));
        caller
    }

    /// Esquece `t`, se for quem espera (prazo vencido).
    pub fn remove(&self, t: &Thread) -> bool {
        let mut p = self.pending.lock();
        let ours = p
            .caller
            .as_ref()
            .is_some_and(|c| core::ptr::eq(Arc::as_ptr(&c.0), t));
        if !ours {
            return false;
        }
        let (caller, donation) = (p.caller.take(), p.donation.take());
        drop(p);
        drop(caller);
        end_donation(donation, None);
        true
    }
}

/// Acorda com `PeerClosed` a thread `t`, que esperava em `object` (um
/// `Endpoint` ou `Reply` sendo destruído); nada se ela já não esperava
/// ali.
fn close(t: Arc<Thread>, object: *const ()) {
    let (blocked, out) = {
        let mut slot = t.ipc().lock();
        let here = match &slot.blocked {
            Blocked::Send(ep) | Blocked::Recv(ep, ..) => ep.as_ptr().cast::<()>() == object,
            Blocked::Reply(reply) => reply.as_ptr().cast::<()>() == object,
            Blocked::Notify(_) | Blocked::Futex(_) | Blocked::Taken(_) | Blocked::None => false,
        };
        if !here {
            return;
        }
        slot.result = Err(Error::PeerClosed);
        (core::mem::take(&mut slot.blocked), slot.out.take())
    };
    // O `Reply` de quem esperava receber morre fora da trava.
    drop((blocked, out));
    t.platform().wake(t);
}

impl Drop for Endpoint {
    /// Ninguém mais pode enviar nem receber: quem espera nas filas acorda
    /// com `PeerClosed`.
    fn drop(&mut self) {
        let Queues {
            senders, receivers, ..
        } = core::mem::take(&mut *self.queues.lock());
        let me = core::ptr::from_ref(self).cast();
        for t in senders.into_iter().chain(receivers) {
            close(t, me);
        }
    }
}

impl Drop for Reply {
    /// A resposta nunca virá: quem espera acorda com `PeerClosed`.
    fn drop(&mut self) {
        let Pending { caller, donation } = core::mem::take(self.pending.get_mut());
        end_donation(donation, None);
        if let Some((t, _)) = caller {
            close(t, core::ptr::from_ref(self).cast());
        }
    }
}

/// Interrompe a espera de IPC de `t` com `why` (prazo vencido): tira-a da
/// fila ou do `Reply` e solta a mensagem de saída. Falso se `t` não estava
/// bloqueada por IPC ou futex (já foi atendida, ou espera numa notificação); quem chama a acorda se verdadeiro.
///
/// Se outra CPU a atende agora ([`Blocked::Taken`]), também é falso: o erro
/// fica anotado, e quem a atende o aplica se ela ainda fosse esperar.
pub fn cancel(t: &Arc<Thread>, why: Error) -> bool {
    let (blocked, out) = {
        let mut slot = t.ipc().lock();
        match &mut slot.blocked {
            Blocked::None | Blocked::Notify(_) => return false,
            Blocked::Taken(late) => {
                *late = Some(why);
                return false;
            }
            _ => {}
        }
        slot.result = Err(why);
        (core::mem::take(&mut slot.blocked), slot.out.take())
    };
    unblock(t, blocked, out)
}

/// Interrompe qualquer espera de `t` publicada no slot (IPC, notificação
/// ou futex) para o encerramento (ADR 0035, item 4): como [`cancel`] com
/// `Cancelled`. Verdadeiro só se tirou `t` da fila em que estava; então
/// ninguém mais a acorda, e quem chama a acorda. Falso: `t` não esperava,
/// ou quem a tirou da fila (um sinal, um `futex_wake`) já a acorda.
pub fn cancel_any(t: &Arc<Thread>) -> bool {
    let (blocked, out) = {
        let mut slot = t.ipc().lock();
        if let Blocked::Taken(late) = &mut slot.blocked {
            *late = Some(Error::Cancelled);
            return false;
        }
        let blocked = core::mem::take(&mut slot.blocked);
        if matches!(blocked, Blocked::None) {
            return false;
        }
        slot.result = Err(Error::Cancelled);
        (blocked, slot.out.take())
    };
    unblock(t, blocked, out)
}

/// Tira `t` do lugar em que esperava (`blocked`, já fora do slot).
fn unblock(t: &Arc<Thread>, blocked: Blocked, out: Option<Outgoing>) -> bool {
    let removed = match blocked {
        Blocked::Send(ep) | Blocked::Recv(ep, ..) => {
            // Fora da fila (outra CPU a tirou depois do cancelamento, e a
            // pulou), quem chama ainda a acorda.
            if let Some(ep) = ep.upgrade() {
                ep.remove(t);
            }
            true
        }
        Blocked::Reply(reply) => {
            if let Some(reply) = reply.upgrade() {
                reply.remove(t);
            }
            true
        }
        Blocked::Notify(n) => n.upgrade().is_some_and(|n| n.remove(t)),
        Blocked::Futex(key) => FUTEXES.remove(key, t),
        Blocked::Taken(_) | Blocked::None => false,
    };
    // O que a mensagem segura morre fora das travas.
    drop(out);
    removed
}

#[cfg(test)]
mod tests;
