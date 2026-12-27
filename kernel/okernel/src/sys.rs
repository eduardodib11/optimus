//! Despacho portável das syscalls (T-206, T-209; SDD v1.0, seções 14.1 e
//! 14.2): as que dependem do `CapSpace` do chamador e, por [`Env`], as que
//! bloqueiam ou acordam threads (notificações e futex).
//!
//! Argumentos chegam crus, na ordem de registradores da seção 14.1 (`rdi`,
//! `rsi`, `rdx`, `r10`, `r8`, `r9`), e todo valor é validado por
//! `TryFrom<u64>` da `kabi`. Os valores de retorno vão na mesma ordem a
//! partir do segundo registrador de retorno: `rdx`, `r10`, `r8` (definido
//! aqui; a seção 14.1 só diz "rdx e seguintes"). Syscalls que o kernel trata
//! fora daqui (yield, saída e partida de threads, tempo) e as ainda não implementadas
//! devolvem [`Error::NotSupported`].
//!
//! Ordem de travas (seção 6.9, com a `CDT` da ADR 0028 à frente): o
//! `CapSpace` é solto antes de tocar no objeto; capabilities apagadas
//! morrem já sem a trava. `cap_mint`, `cap_delete` e `cap_revoke` passam
//! pela árvore entre tabelas ([`xcdt`]).

#![forbid(unsafe_code)]

use alloc::sync::Arc;

use kabi::sched::{CPU_MASK_BYTES, CpuMask};
use kabi::vm::{USER_END, USER_START};
use kabi::{Error, Handle, ObjectType, Rights, Syscall};

use crate::cap::space::Revoke;
use crate::cap::{Cap, MemoryQuota, Object, SharedCapSpace, default_rights, xcdt};
use crate::futex::FUTEXES;
use crate::notify::Wait;
use crate::platform;
use crate::process::{self, Record};
use crate::sched::Params;
use crate::thread::Thread;
use crate::timer;
use crate::vm::{MemoryObject, vm_map, vm_protect, vm_unmap};

/// Valores devolvidos em `rdx`, `r10` e `r8`.
pub type Values = [u64; 3];

/// O que o despacho pede ao kernel além do `CapSpace`.
pub trait Env {
    /// Ponto de preempção (ADR 0009): entre fatias de `cap_revoke` e depois
    /// de acordar alguém, que pode ter prioridade maior.
    fn preempt(&mut self);
    /// Põe `thread` (bloqueada) de volta na fila, recebendo `value`.
    fn wake(&mut self, thread: Arc<Thread>, value: u64);
    /// A thread que fez a syscall.
    fn current(&self) -> Option<Arc<Thread>>;
    /// Tira da CPU a thread atual, já marcada como bloqueada, até que
    /// alguém a acorde.
    fn block(&mut self);
    /// Lê a palavra de 32 bits do usuário em `addr` (no espaço ativo).
    fn read_u32(&mut self, addr: u64) -> Option<u32>;
    /// Relógio monotônico, em ns.
    fn now(&self) -> u64;
    /// Como [`block`](Self::block), mas acorda com `TimedOut` em
    /// `deadline` (0 = sem prazo) se ninguém a acordar antes (IPC).
    fn block_until(&mut self, deadline: u64);
    /// Caminho rápido de IPC: a atual (já bloqueada) cede a CPU direto a
    /// `to` (bloqueada, já atendida), sem passar pela fila; se `to` não
    /// puder rodar agora, vale como acordá-la e [`block_until`](Self::block_until).
    fn handoff(&mut self, to: Arc<Thread>, deadline: u64);
    /// Como [`handoff`](Self::handoff), para o receptor `to` de uma
    /// chamada: ele segue quem chama e passa a rodar na CPU da atual, mesmo
    /// que esperasse noutra (ADR 0032, item 6). Sem várias CPUs, é o
    /// próprio `handoff`.
    fn follow(&mut self, to: Arc<Thread>, deadline: u64) {
        self.handoff(to, deadline);
    }
    /// Lê palavras do buffer de IPC de `thread`, a partir da palavra `at`;
    /// falso se não houver buffer ou a página não estiver mapeada.
    fn read_buffer(&mut self, thread: &Thread, at: usize, out: &mut [u64]) -> bool;
    /// Grava palavras no buffer de IPC de `thread`, a partir da palavra
    /// `at`; falso se não houver buffer ou ele não for gravável.
    fn write_buffer(&mut self, thread: &Thread, at: usize, data: &[u64]) -> bool;
    /// Lê `out.len()` bytes do usuário em `addr` (no espaço ativo); falso
    /// se alguma página não puder ser lida.
    fn read_bytes(&mut self, _addr: u64, _out: &mut [u8]) -> bool {
        false
    }
    /// CPUs ligadas (uma só, sem SMP).
    fn online_cpus(&self) -> CpuMask {
        CpuMask::only(0)
    }
    /// Um `SchedContext` passou a permitir só `mask` (ADR 0032, item 4):
    /// as CPUs fora dela que rodam ou têm na fila uma thread sobre ele
    /// reavaliam quem roda. Volta sem esperar.
    fn affinity_changed(&mut self, _mask: CpuMask) {}
    /// Põe `va` no `FS_BASE` desta CPU: `thread_configure` mudou o TLS da
    /// própria thread, que o vê ao voltar da syscall (ADR 0039, item 3).
    fn load_tls(&mut self, _va: u64) {}
    /// Põe na CPU as faixas de portas da thread atual (ADR 0049, item 3),
    /// como [`Thread::io_ranges`] as dá.
    fn load_io(&mut self, _ranges: [u32; kabi::io::MAX_RANGES]) {}
    /// `t` teve o encerramento pedido (ADR 0035, item 4): se ela roda
    /// noutra CPU, essa CPU recebe a IPI de reescalonar e a traz ao kernel,
    /// onde ela morre. Volta sem esperar.
    fn kick(&mut self, _t: &Thread) {}
    /// Id lógico da CPU que faz a syscall (a dona dos `Timer`s que ela
    /// arma, ADR 0035, item 6).
    fn cpu(&self) -> u32 {
        0
    }
    /// A fila de timers desta CPU ganhou um primeiro prazo mais cedo: o
    /// timer de hardware tem de disparar até `deadline` (modo deadline, sem
    /// tick). Volta sem esperar.
    fn timer_armed(&mut self, _deadline: u64) {}
}

/// Confere a capability de `debug_write` (ADR 0036, item 5): o handle `raw`
/// tem de ser do tipo `DebugLog` e ter `WRITE`. Devolve o badge, que
/// identifica quem escreveu.
///
/// # Errors
///
/// `InvalidHandle` se o handle não existe; `AccessDenied` se não for um
/// `DebugLog` com `WRITE`.
pub fn debug_cap(space: &SharedCapSpace, raw: u64) -> Result<u64, Error> {
    let cap = space.lock().get(handle(raw)?)?.clone();
    if cap.rights.contains(Rights::WRITE) && matches!(cap.object, Object::DebugLog(_)) {
        Ok(cap.badge)
    } else {
        Err(Error::AccessDenied)
    }
}

fn handle(raw: u64) -> Result<Handle, Error> {
    Handle::try_from(raw).map_err(|_| Error::InvalidHandle)
}

fn rights(raw: u64) -> Result<Rights, Error> {
    Rights::try_from(raw).map_err(|_| Error::InvalidArgument)
}

/// A capability de `raw`, conferindo os direitos `need`.
fn cap_with(space: &SharedCapSpace, raw: u64, need: Rights) -> Result<Cap, Error> {
    let cap = space.lock().get(handle(raw)?)?.clone();
    if cap.rights.contains(need) {
        Ok(cap)
    } else {
        Err(Error::AccessDenied)
    }
}

/// Chave de futex da palavra em `addr`: o endereço físico dela no espaço
/// da thread.
fn futex_key(thread: &Thread, addr: u64) -> Result<u64, Error> {
    if !addr.is_multiple_of(4) || !(USER_START..=USER_END - 4).contains(&addr) {
        return Err(Error::InvalidArgument);
    }
    let aspace = thread.aspace().ok_or(Error::InvalidArgument)?;
    let (page, _) = aspace.lock().query(addr).ok_or(Error::InvalidArgument)?;
    Ok((page.0 & !0xfff) | (addr & 0xfff))
}

/// Executa a syscall `call` com os argumentos `a` sobre `space`.
///
/// `cap_revoke` roda em fatias de `revoke_budget` passos e chama
/// [`Env::preempt`] entre elas, sem a trava do `CapSpace`.
///
/// # Errors
///
/// Os da syscall; [`Error::NotSupported`] para as tratadas fora daqui.
pub fn invoke(
    space: &Arc<SharedCapSpace>,
    call: Syscall,
    a: [u64; 6],
    revoke_budget: u32,
    env: &mut dyn Env,
) -> Result<Values, Error> {
    match call {
        Syscall::CapMint => mint(space, a),
        Syscall::CapDelete => cap_delete(space, a, env).map(|()| [0; 3]),
        Syscall::CapRevoke => {
            let h = handle(a[0])?;
            while xcdt::revoke(space, h, revoke_budget)? == Revoke::Continue {
                env.preempt();
                // Entre as fatias, uma revogação de fora pode ter apagado
                // o alvo (ADR 0028).
                if space.lock().get(h).is_err() {
                    return Err(Error::Revoked);
                }
            }
            Ok([0; 3])
        }
        Syscall::CapInfo => {
            let info = space.lock().info(handle(a[0])?)?;
            Ok([
                info.object_type.to_raw(),
                u64::from(info.rights.bits()),
                info.badge,
            ])
        }
        Syscall::ObjCreate => obj_create(space, a, env),
        Syscall::VmMap => {
            let object = space.lock().get(handle(a[1])?)?.clone();
            let aspace = aspace_of(space, a[0], env)?;
            vm_map(&aspace, &object, a[2], a[3], a[4], a[5]).map(|()| [0; 3])
        }
        Syscall::VmUnmap => {
            let aspace = aspace_of(space, a[0], env)?;
            vm_unmap(&aspace, a[1], a[2]).map(|()| [0; 3])
        }
        Syscall::VmProtect => {
            let aspace = space.lock().get(handle(a[0])?)?.clone();
            vm_protect(&aspace, a[1], a[2], a[3]).map(|()| [0; 3])
        }
        Syscall::SchedConfigure => {
            let cap = space.lock().get(handle(a[0])?)?.clone();
            let sc = cap.object.as_sched_context()?;
            if !cap.rights.contains(Rights::CONFIGURE) {
                return Err(Error::AccessDenied);
            }
            if a[5] != 0 {
                return Err(Error::InvalidArgument);
            }
            let params = Params::new(a[1], a[2], a[3])?;
            let mask = match a[4] {
                0 => None,
                addr => Some(cpu_mask(addr, env)?),
            };
            sc.configure(params);
            if let Some(mask) = mask {
                sc.set_mask(mask);
                env.affinity_changed(mask);
                // Esta CPU pode ter saído da máscara da própria thread.
                env.preempt();
            }
            Ok([0; 3])
        }
        Syscall::SchedBind => {
            let (sc, thread) = {
                let s = space.lock();
                (s.get(handle(a[0])?)?.clone(), s.get(handle(a[1])?)?.clone())
            };
            let (sc_obj, t) = (sc.object.as_sched_context()?, thread.object.as_thread()?);
            if !sc.rights.contains(Rights::BIND) || !thread.rights.contains(Rights::WRITE_STATE) {
                return Err(Error::AccessDenied);
            }
            t.bind_sched(Arc::clone(sc_obj))?;
            Ok([0; 3])
        }
        Syscall::ThreadConfigure => thread_configure(space, a, env).map(|()| [0; 3]),
        Syscall::MemOp => mem_op(space, a, env),
        Syscall::DmaMap => dma_map(space, a),
        _ => invoke_sync(space, call, a, env),
    }
}

/// `obj_create(quota, tipo, args)`, com as formas da cota de dispositivo:
/// `Interrupt` de MSI ou de IRQ ISA, `IoPortRange` e MMIO.
///
/// Um `MemoryObject` da cota de páginas grandes é zerado em fatias de
/// [`MEM_OP_SLICE`] páginas, sem a trava do `CapSpace`, com um ponto de
/// preempção entre elas (ADR 0082, item 5).
fn obj_create(space: &SharedCapSpace, a: [u64; 6], env: &mut dyn Env) -> Result<Values, Error> {
    let ty = ObjectType::try_from(a[1]).map_err(|_| Error::InvalidArgument)?;
    if ty == ObjectType::Interrupt && a[2..4] == [0, 0] {
        let source = match a[4] {
            0 => None,
            s if s & !0xF == kabi::irq::ISA => {
                let h = space
                    .lock()
                    .obj_create_isa(handle(a[0])?, (s & 0xF) as u8)?;
                return Ok([u64::from(h.raw()), 0, 0]);
            }
            s if s & !0xFFFF == kabi::irq::SOURCE => Some((s & 0xFFFF) as u16),
            _ => return Err(Error::InvalidArgument),
        };
        let (h, address, data) = space.lock().obj_create_msi(handle(a[0])?, source)?;
        return Ok([u64::from(h.raw()), address, data]);
    }
    if ty == ObjectType::MemoryObject && a[3] == 0 {
        let pages = space.lock().pages_quota(handle(a[0])?)?;
        if let Some(quota) = pages {
            return obj_create_large(space, &quota, a[2], env);
        }
    }
    let h = if ty == ObjectType::IoPortRange {
        if a[4..] != [0, 0] {
            return Err(Error::InvalidArgument);
        }
        space.lock().obj_create_io(handle(a[0])?, a[2], a[3])?
    } else if ty == ObjectType::MemoryObject && a[3] == kabi::mem::DEVICE {
        space.lock().obj_create_device(handle(a[0])?, a[4], a[2])?
    } else {
        space
            .lock()
            .obj_create_with(handle(a[0])?, ty, a[2], a[3])?
    };
    Ok([u64::from(h.raw()), 0, 0])
}

/// `MemoryObject` de `bytes` em blocos de 2 MiB da reserva: só entra em
/// `space` depois de todo zerado.
fn obj_create_large(
    space: &SharedCapSpace,
    quota: &Arc<MemoryQuota>,
    bytes: u64,
    env: &mut dyn Env,
) -> Result<Values, Error> {
    let platform = platform::get().ok_or(Error::NotSupported)?;
    let mut draft = MemoryObject::new_large(quota, bytes, platform)?;
    while !draft.step(MEM_OP_SLICE)? {
        env.preempt();
    }
    let memory = Arc::new(draft.finish()?);
    let h = space.lock().insert_large(memory)?;
    Ok([u64::from(h.raw()), 0, 0])
}

/// `dma_map` (ADR 0044; T-403): mapear, desmapear, ligar ou desligar,
/// conforme as flags de [`kabi::dma`].
fn dma_map(space: &SharedCapSpace, a: [u64; 6]) -> Result<Values, Error> {
    use kabi::dma::{ATTACH, DETACH, READ, UNMAP, WRITE};
    let [domain, object, iova, offset, len, flags] = a;
    let bind = |need| -> Result<_, Error> {
        let cap = cap_with(space, domain, need)?;
        Ok(Arc::clone(cap.object.as_dma_domain()?))
    };
    let bdf = || u16::try_from(iova).map_err(|_| Error::InvalidArgument);
    match flags {
        ATTACH if object == 0 && offset == 0 && len == 0 => {
            bind(Rights::BIND)?.attach(bdf()?).map(|()| [0; 3])
        }
        DETACH if object == 0 && offset == 0 && len == 0 => {
            bind(Rights::BIND)?.detach(bdf()?).map(|()| [0; 3])
        }
        UNMAP if object == 0 && offset == 0 => bind(Rights::MAP)?.unmap(iova, len).map(|()| [0; 3]),
        READ | 3 => {
            let write = flags & WRITE != 0;
            let d = bind(Rights::MAP)?;
            let mut need = Rights::MAP | Rights::READ;
            if write {
                need = need | Rights::WRITE;
            }
            let cap = cap_with(space, object, need)?;
            let memory = cap.object.as_memory_object()?;
            Ok([d.map(memory, iova, offset, len, write)?, 0, 0])
        }
        _ => Err(Error::InvalidArgument),
    }
}

/// Páginas por fatia de `mem_op`: entre fatias, sem a trava do objeto, há
/// um ponto de preempção (ADR 0009); `COMMIT` é idempotente por página,
/// e o progresso fica no objeto.
pub const MEM_OP_SLICE: u64 = 64;

/// `mem_op(obj, op, offset, len, flags)` (ADR 0038, item 2): `COMMIT` e
/// `ZERO` exigem `WRITE`; `PUBLISH`, `HIDE`, `DECOMMIT` e `AGE`, `EVICT`.
/// `CACHE` devolve `NotSupported` no M3; `HIDE`, `DECOMMIT` e `AGE` num
/// objeto sem `LAZY`, também.
fn mem_op(space: &SharedCapSpace, a: [u64; 6], env: &mut dyn Env) -> Result<Values, Error> {
    use kabi::mem::{AGE, CACHE, COMMIT, DECOMMIT, HIDE, PUBLISH, PUBLISH_FLAG, ZERO};
    let cap = cap_with(space, a[0], Rights::NONE)?;
    let memory = cap.object.as_memory_object()?;
    if memory.is_device() || memory.is_boot_image() {
        return Err(Error::NotSupported);
    }
    let [_, op, offset, len, flags, _] = a;
    let need = match op {
        COMMIT | ZERO | CACHE => Rights::WRITE,
        PUBLISH | HIDE | DECOMMIT | AGE => Rights::EVICT,
        _ => return Err(Error::InvalidArgument),
    };
    let allowed = match op {
        COMMIT => PUBLISH_FLAG,
        CACHE => u64::MAX,
        _ => 0,
    };
    if flags & !allowed != 0 {
        return Err(Error::InvalidArgument);
    }
    if !cap.rights.contains(need) {
        return Err(Error::AccessDenied);
    }
    let end = offset.checked_add(len).ok_or(Error::InvalidArgument)?;
    let page = kabi::vm::PAGE_SIZE;
    if !offset.is_multiple_of(page) || !len.is_multiple_of(page) || end / page > memory.pages() {
        return Err(Error::InvalidArgument);
    }
    let (mut first, last) = (offset / page, end / page);
    match op {
        CACHE => return Err(Error::NotSupported),
        AGE if last - first > kabi::mem::AGE_MAX_PAGES => return Err(Error::InvalidArgument),
        AGE => return Ok([memory.age(first, last - first)?, 0, 0]),
        _ => {}
    }
    while first < last {
        let count = (last - first).min(MEM_OP_SLICE);
        match op {
            COMMIT => memory.commit(first, count, flags & PUBLISH_FLAG != 0)?,
            PUBLISH => memory.publish(first, count)?,
            HIDE => memory.hide(first, count)?,
            DECOMMIT => memory.decommit(first, count)?,
            _ => memory.zero(first, count),
        }
        first += count;
        if first < last {
            env.preempt();
        }
    }
    Ok([0; 3])
}

/// `cap_delete(handle, flags)` (ADR 0035, item 4): sem flags, apaga a
/// capability; com `DESTROY` (e o direito `DESTROY` nela), apaga e destrói
/// o objeto: encerra o processo de um `CapSpace` ou uma `Thread`, fecha um
/// `Endpoint`. Os outros tipos recusam sem apagar nada.
fn cap_delete(space: &Arc<SharedCapSpace>, a: [u64; 6], env: &mut dyn Env) -> Result<(), Error> {
    use kabi::cap_delete::{ALL_FLAGS, DESTROY};
    let h = handle(a[0])?;
    if a[1] & !ALL_FLAGS != 0 {
        return Err(Error::InvalidArgument);
    }
    if a[1] & DESTROY == 0 {
        return xcdt::delete(space, h);
    }
    let cap = cap_with(space, a[0], Rights::NONE)?;
    if !matches!(
        cap.object,
        Object::CapSpace(_) | Object::Thread(_) | Object::Endpoint(_)
    ) {
        return Err(Error::NotSupported);
    }
    if !cap.rights.contains(Rights::DESTROY) {
        return Err(Error::AccessDenied);
    }
    xcdt::delete(space, h)?;
    match &cap.object {
        Object::CapSpace(target) => process::destroy(target, Record::killed(), None, env),
        Object::Thread(t) => process::kill(t, env),
        Object::Endpoint(ep) => ep.close(),
        _ => {}
    }
    // A preempção: quem acordou pode ter prioridade maior.
    env.preempt();
    Ok(())
}

/// `sys_info(SYS_INFO_EXIT, handle)` (ADR 0035, item 2): `[causa, código,
/// auxiliar]` da `Thread` (com `READ_STATE`) ou do processo do `CapSpace`
/// (com `MANAGE`) de `raw`; zeros enquanto vive.
///
/// # Errors
///
/// [`Error::InvalidHandle`], [`Error::AccessDenied`] sem o direito e
/// [`Error::WrongType`] para outro tipo de objeto.
pub fn exit_info(space: &SharedCapSpace, raw: u64) -> Result<Values, Error> {
    let cap = cap_with(space, raw, Rights::NONE)?;
    let (need, record) = match &cap.object {
        Object::Thread(t) => (
            Rights::READ_STATE,
            t.death()
                .map_or(Record::default(), |(cause, code, aux)| Record {
                    cause,
                    code,
                    aux,
                }),
        ),
        Object::CapSpace(c) => (Rights::MANAGE, process::record(c)),
        _ => return Err(Error::WrongType),
    };
    if !cap.rights.contains(need) {
        return Err(Error::AccessDenied);
    }
    Ok(record.values())
}

/// `obj_bind_notify(obj, ntfy, bits, a3, a4, a5)` (ADR 0035, item 3): exige
/// `BIND` em `obj` e `SIGNAL` em `ntfy`; `a3` a `a5` têm de ser zero, fora
/// do `Timer`.
/// `Interrupt`: `bits` é o número do bit; ligar de novo troca a ligação (ADR
/// 0072). `Thread` e `CapSpace`: `bits` é a máscara sinalizada quando a
/// thread ou o processo morre; ligar de novo troca a ligação, `bits = 0`
/// desliga, e ligar depois da morte sinaliza já (o evento é nível).
/// `Timer` (item 6): `a3` prazo, `a4` período e `a5` flags ([`timer::parse`]).
fn bind_notify(space: &SharedCapSpace, a: [u64; 6], env: &mut dyn Env) -> Result<Values, Error> {
    let obj = cap_with(space, a[0], Rights::BIND)?;
    let ntfy = cap_with(space, a[1], Rights::SIGNAL)?;
    let ntfy = Arc::clone(ntfy.object.as_notification()?);
    if let Object::Timer(t) = &obj.object {
        arm_timer(t.as_ref(), ntfy, a, env)?;
        return Ok([0; 3]);
    }
    if a[3..].iter().any(|&w| w != 0) {
        return Err(Error::InvalidArgument);
    }
    let bits = a[2];
    if let Object::Interrupt(irq) = &obj.object {
        irq.bind(ntfy, bits)?;
        return Ok([0; 3]);
    }
    let event = (bits != 0).then_some((ntfy, bits));
    match &obj.object {
        Object::Thread(t) => {
            let (now, old) = t.bind_death(event);
            drop(old);
            if let Some((ntfy, bits)) = now
                && let Some((thread, word)) = ntfy.signal(bits)
            {
                env.wake(thread, word);
            }
        }
        Object::CapSpace(c) => process::bind(c, event, env),
        // Falta de DMA do domínio (ADR 0051, item 1): a ligação anterior
        // é solta aqui, sem trava na mão.
        Object::DmaDomain(d) => drop(d.bind_fault(event)),
        _ => return Err(Error::WrongType),
    }
    env.preempt();
    Ok([0; 3])
}

/// `obj_bind_notify` sobre um `Timer` (ADR 0035, item 6): arma na CPU de
/// quem chama, rearma (trocando ligação, prazo e período) ou desarma. Prazo
/// vencido sinaliza antes de voltar. As ligações trocadas são soltas aqui,
/// sem trava nenhuma na mão.
fn arm_timer(
    t: core::pin::Pin<&timer::Timer>,
    ntfy: Arc<crate::notify::Notification>,
    a: [u64; 6],
    env: &mut dyn Env,
) -> Result<(), Error> {
    let now = env.now();
    let Some((deadline, period)) = timer::parse(now, a[2], a[3], a[4], a[5])? else {
        drop(t.get_ref().disarm());
        return Ok(());
    };
    let armed = t.arm(timer::Arm {
        cpu: env.cpu(),
        now,
        deadline,
        period,
        binding: (ntfy, a[2]),
    });
    if let Some(at) = armed.earlier {
        env.timer_armed(at);
    }
    drop(armed.old);
    if let Some((ntfy, bits)) = armed.fire {
        if let Some((thread, word)) = ntfy.signal(bits) {
            env.wake(thread, word);
        }
        drop(ntfy);
        env.preempt();
    }
    Ok(())
}

/// O espaço de `vm_map`/`vm_unmap`: a capability de `raw` ou, com
/// [`kabi::vm::SELF`], o espaço da thread que chama, com os direitos que um
/// `AddressSpace` recém-criado dá (`MAP` e `UNMAP`; ADR 0039, item 2).
fn aspace_of(space: &SharedCapSpace, raw: u64, env: &dyn Env) -> Result<Cap, Error> {
    if raw != kabi::vm::SELF {
        return Ok(space.lock().get(handle(raw)?)?.clone());
    }
    let own = env
        .current()
        .and_then(|t| t.aspace())
        .ok_or(Error::InvalidHandle)?;
    Ok(Cap {
        object: Object::AddressSpace(own),
        rights: default_rights(ObjectType::AddressSpace),
        badge: 0,
    })
}

/// Máscara de afinidade de `sched_configure` (`r8`, ADR 0032, item 4): uma
/// [`CpuMask`] alinhada a 8 na memória do usuário, com alguma CPU ligada.
fn cpu_mask(addr: u64, env: &mut dyn Env) -> Result<CpuMask, Error> {
    let end = USER_END - CPU_MASK_BYTES as u64;
    if !addr.is_multiple_of(8) || !(USER_START..=end).contains(&addr) {
        return Err(Error::InvalidArgument);
    }
    let mut bytes = [0u8; CPU_MASK_BYTES];
    if !env.read_bytes(addr, &mut bytes) {
        return Err(Error::InvalidArgument);
    }
    let mask = CpuMask::from_bytes(&bytes);
    if mask.and(&env.online_cpus()).is_empty() {
        return Err(Error::InvalidArgument);
    }
    Ok(mask)
}

/// `cap_mint(origem, máscara, badge, destino)`: com `destino` (um
/// `CapSpace` com `MANAGE`) diferente da própria tabela, a cópia, com as
/// regras de `mint`, nasce lá como filha remota da origem (ADR 0029 sobre
/// a árvore da ADR 0028): revogar a origem apaga a cópia.
fn mint(space: &Arc<SharedCapSpace>, a: [u64; 6]) -> Result<Values, Error> {
    let badge = (a[2] != 0).then_some(a[2]);
    let (src, mask) = (handle(a[0])?, rights(a[1])?);
    let h = match a[3] {
        0 => xcdt::mint(space, src, mask, badge)?,
        raw => {
            let cap = cap_with(space, raw, Rights::MANAGE)?;
            let dest = Arc::clone(cap.object.as_cap_space()?);
            drop(cap);
            xcdt::mint_into(space, src, mask, badge, &dest)?
        }
    };
    Ok([u64::from(h.raw()), 0, 0])
}

/// `thread_configure(thread, cspace, aspace, buffer ou TLS, exceção,
/// flags)` (ADR 0029 e ADR 0039, item 3): confere tudo antes de mudar
/// qualquer campo. `thread = SELF` é a própria, sem capability, e não liga
/// `CapSpace` nem `AddressSpace`.
fn thread_configure(space: &SharedCapSpace, a: [u64; 6], env: &mut dyn Env) -> Result<(), Error> {
    use kabi::thread::{
        CONFIGURE_ALL, CONFIGURE_BIND_SELF, CONFIGURE_EXCEPTION, CONFIGURE_IO_PORTS,
        CONFIGURE_IPC_BUFFER, CONFIGURE_TLS,
    };
    let flags = a[5];
    let buffer = flags & CONFIGURE_IPC_BUFFER != 0;
    let tls = flags & CONFIGURE_TLS != 0;
    let io = flags & CONFIGURE_IO_PORTS != 0;
    // As duas primeiras usam `r10`; as duas últimas, `r8`.
    if flags & !CONFIGURE_ALL != 0 || (buffer && tls) || (io && flags & CONFIGURE_EXCEPTION != 0) {
        return Err(Error::InvalidArgument);
    }
    let me = env.current();
    let t = if a[0] == kabi::thread::SELF {
        if a[1] != 0 || a[2] != 0 {
            return Err(Error::InvalidArgument);
        }
        me.clone().ok_or(Error::InvalidHandle)?
    } else {
        let thread = cap_with(space, a[0], Rights::WRITE_STATE)?;
        Arc::clone(thread.object.as_thread()?)
    };
    let bind = match (a[1], a[2]) {
        (0, 0) if flags & CONFIGURE_BIND_SELF != 0 => {
            // O espaço e a tabela de quem chama; a própria thread como alvo
            // não faz sentido (já está ligada).
            if a[0] == kabi::thread::SELF {
                return Err(Error::InvalidArgument);
            }
            let cspace = me.as_ref().and_then(|m| m.cspace());
            let aspace = me.as_ref().and_then(|m| m.aspace());
            Some((
                cspace.ok_or(Error::InvalidHandle)?,
                aspace.ok_or(Error::InvalidHandle)?,
            ))
        }
        _ if flags & CONFIGURE_BIND_SELF != 0 => return Err(Error::InvalidArgument),
        (0, 0) => None,
        (0, _) | (_, 0) => return Err(Error::InvalidArgument),
        (c, s) => {
            let cspace = cap_with(space, c, Rights::MANAGE)?;
            let aspace = cap_with(space, s, Rights::MAP)?;
            Some((
                Arc::clone(cspace.object.as_cap_space()?),
                Arc::clone(aspace.object.as_address_space()?),
            ))
        }
    };
    if (buffer && !Thread::valid_ipc_buffer(a[3])) || (tls && !Thread::valid_tls(a[3])) {
        return Err(Error::InvalidArgument);
    }
    let exception = if flags & CONFIGURE_EXCEPTION != 0 {
        Some(handle(a[4])?)
    } else {
        None
    };
    // A faixa vem da tabela de quem chama e exige os dois direitos: o mapa
    // de E/S não separa leitura de escrita (ADR 0049, item 2).
    let range = if io && a[4] != 0 {
        let cap = cap_with(space, a[4], Rights::READ | Rights::WRITE)?;
        Some(Arc::clone(cap.object.as_io_port_range()?))
    } else {
        None
    };
    if let Some((cspace, aspace)) = bind {
        t.configure(cspace, aspace)?;
    }
    if buffer {
        t.set_ipc_buffer(a[3])?;
    }
    if let Some(h) = exception {
        t.set_exception_handler(h);
    }
    let is_me = me.is_some_and(|m| Arc::ptr_eq(&m, &t));
    if tls {
        t.set_tls(a[3])?;
        if is_me {
            env.load_tls(a[3]);
        }
    }
    if io {
        match range {
            Some(r) => t.add_io(r)?,
            None => t.clear_io(),
        }
        if is_me {
            env.load_io(t.io_ranges());
        }
    }
    Ok(())
}

/// Notificações, interrupções e futex (T-209).
fn invoke_sync(
    space: &SharedCapSpace,
    call: Syscall,
    a: [u64; 6],
    env: &mut dyn Env,
) -> Result<Values, Error> {
    match call {
        Syscall::NtfySignal => {
            let cap = cap_with(space, a[0], Rights::SIGNAL)?;
            let bits = a[1] | cap.badge;
            if bits == 0 {
                return Err(Error::InvalidArgument);
            }
            if let Some((thread, word)) = cap.object.as_notification()?.signal(bits) {
                env.wake(thread, word);
                env.preempt();
            }
            Ok([0; 3])
        }
        Syscall::NtfyPoll => {
            let cap = cap_with(space, a[0], Rights::WAIT)?;
            Ok([cap.object.as_notification()?.poll(), 0, 0])
        }
        Syscall::NtfyWait => {
            let cap = cap_with(space, a[0], Rights::WAIT)?;
            let ntfy = cap.object.as_notification()?;
            let me = env.current().ok_or(Error::NotSupported)?;
            match ntfy.wait(&me)? {
                Wait::Ready(bits) => Ok([bits, 0, 0]),
                Wait::Blocked => {
                    drop(cap);
                    env.block();
                    if let Some(e) = me.take_wake_error() {
                        return Err(e);
                    }
                    Ok([me.wake_value(), 0, 0])
                }
            }
        }
        Syscall::ObjBindNotify => bind_notify(space, a, env),
        Syscall::IrqAck => {
            let cap = cap_with(space, a[0], Rights::ACK)?;
            if let Some((ntfy, bits)) = cap.object.as_interrupt()?.ack()
                && let Some((thread, word)) = ntfy.signal(bits)
            {
                env.wake(thread, word);
                env.preempt();
            }
            Ok([0; 3])
        }
        Syscall::FutexWait => {
            // `a[2]`: prazo absoluto em ns do `clock_get`, 0 = sem prazo;
            // `a[3]`: flags, reservadas (ADR 0048).
            if a[3] != 0 {
                return Err(Error::InvalidArgument);
            }
            let me = env.current().ok_or(Error::NotSupported)?;
            let key = futex_key(&me, a[0])?;
            let expected = u32::try_from(a[1]).map_err(|_| Error::InvalidArgument)?;
            FUTEXES.wait(key, &me, expected, || env.read_u32(a[0]))?;
            env.block_until(a[2]);
            // `TimedOut` do prazo (ou `Cancelled`): escrito no slot por quem a tirou da fila.
            crate::ipc::ops::finish(&me).map(|_| [0; 3])
        }
        Syscall::FutexWake => {
            let me = env.current().ok_or(Error::NotSupported)?;
            let key = futex_key(&me, a[0])?;
            let woken = FUTEXES.wake(key, a[1], &mut |t| env.wake(t, 0));
            if woken > 0 {
                env.preempt();
            }
            Ok([woken, 0, 0])
        }
        _ => Err(Error::NotSupported),
    }
}

#[cfg(test)]
mod tests;
