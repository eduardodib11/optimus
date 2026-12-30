//! `memd` como serviço (T-361; ADR 0038): sobe pelo `svcmgr`, pega o
//! endpoint de `optimus.mem.Mem@1` no descritor, avisa `ready` e atende nele
//! as faltas ([`memd::Pager::handle`]) e os pedidos `manage`/`unmanage`
//! (T-749). Quando o `svcmgr` revoga o endpoint, o `memd` sai e relata o que
//! atendeu.
//!
//! Com `kernel:mem-pressure` (as linhas baixa e crítica, ADR 0038, item 5),
//! o `memd` olha a `Notification` a cada [`TICK_NS`] e solta páginas das
//! regiões `Cache` ([`memd::Pager::shed`]). A linha só é confirmada na volta
//! seguinte: com a falta de memória persistindo, há um despejo por volta, e
//! uma página quente tem uma volta para ser tocada de novo.
//!
//! A cada [`SWEEP_NS`] o `memd` pergunta ao `svcmgr` se os donos das regiões
//! ainda vivem e solta as dos mortos (T-855), como o `netd` faz com os
//! sockets (T-736).
//!
//! Ao negar uma falta, o `memd` avisa o `svcmgr`, que a registra no log dele
//! (T-921): um aviso por instância de serviço, para um processo que falta em
//! laço não ocupar o `memd`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod mem_servidor;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use mem_servidor::{Contexto, Entrada, ID_MEM, Mem, MemError, RegionKind, despacha_mem};
use memd::{Denial, Kind, LOW_BUDGET, MemError as Erro, Pager, Pressure, owner_of};
use ostd::ipc::{self, Buffer, Message};
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType};
use ostd::rt::Start;
use ostd::svc::{FaultReason, Session};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Intervalo entre duas olhadas na pressão de memória.
const TICK_NS: u64 = 100_000_000;
/// De quanto em quanto tempo perguntar ao `svcmgr` pelos donos das regiões, e
/// o prazo da pergunta (o `svcmgr` ocupado não segura as faltas; a volta
/// seguinte pergunta de novo).
const SWEEP_NS: u64 = 500_000_000;
const SWEEP_CALL_NS: u64 = 20_000_000;
/// Prazo do aviso de falta negada ao `svcmgr`.
const NOTICE_CALL_NS: u64 = 100_000_000;
/// Maior corpo de um pedido de `Mem`.
const MAX_BODY: usize = 64;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// As linhas de pressão do kernel (baixa e crítica) e o que já dispararam.
struct Lines {
    irqs: [Handle; 2],
    ntfy: Handle,
    /// Bits (0: baixa, 1: crítica) atendidos e ainda não confirmados.
    fired: u64,
    /// O despejo desta crise já foi anunciado.
    told: bool,
}

impl Lines {
    /// Liga as linhas a uma `Notification` nova. O `irq_ack` logo depois do
    /// `bind` faz a linha que já está afirmada disparar.
    fn new(quota: Handle, irqs: [Handle; 2]) -> Result<Self, Error> {
        let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0)?;
        for (bit, irq) in irqs.into_iter().enumerate() {
            ostd::cap::bind_notify(irq, ntfy, bit as u64)?;
            ostd::dev::irq_ack(irq)?;
        }
        Ok(Self {
            irqs,
            ntfy,
            fired: 0,
            told: false,
        })
    }

    /// Uma volta: confirma o que a anterior atendeu (a linha ainda afirmada
    /// dispara já) e despeja se houver pressão.
    fn tick(&mut self, pager: &mut Pager) {
        for (bit, irq) in self.irqs.into_iter().enumerate() {
            if self.fired & (1 << bit) != 0 {
                let _ = ostd::dev::irq_ack(irq);
            }
        }
        self.fired = ostd::cap::ntfy_poll(self.ntfy).unwrap_or(0);
        if self.fired == 0 {
            self.told = false;
            return;
        }
        let level = if self.fired & 2 != 0 {
            Pressure::Critical
        } else {
            Pressure::Low
        };
        let dropped = pager.shed(level, LOW_BUDGET);
        if dropped > 0 && !self.told {
            self.told = true;
            ostd::debug::print_fmt(format_args!(
                "memd: pressão {level:?}: soltando páginas de cache ({dropped} na primeira volta)"
            ));
        }
    }
}

/// O estado do serviço.
#[derive(Default)]
struct Service {
    pager: Pager,
    /// Badge (geração e id) de quem registrou por último, por id.
    badges: BTreeMap<u32, u64>,
    /// O pedido em curso ficou com o objeto recebido.
    kept: bool,
    /// Primeiro id que a próxima varredura pergunta.
    cursor: u32,
    /// Falta negada ainda por contar ao `svcmgr`: badge, motivo e endereço.
    notice: Option<(u64, FaultReason, u64)>,
    /// Badges cuja negação o `svcmgr` já registrou.
    told: BTreeSet<u64>,
}

impl Service {
    /// Conta ao `svcmgr` a falta negada que houver. Se ele não responder no
    /// prazo, a próxima negação da mesma instância tenta de novo.
    fn tell(&mut self, s: &mut Session) {
        let Some((badge, reason, address)) = self.notice.take() else {
            return;
        };
        if self.told.contains(&badge) {
            return;
        }
        let until = ostd::time::now_ns().saturating_add(NOTICE_CALL_NS);
        match s.fault_denied_until(owner_of(badge), reason, address, until) {
            Ok(()) => {
                self.told.insert(badge);
            }
            Err(e) => ostd::debug::print_fmt(format_args!("memd: aviso ao svcmgr falhou: {e:?}")),
        }
    }

    /// Solta as regiões de quem morreu sem esperar o serviço registrar de
    /// novo. Sem resposta do `svcmgr`, nada muda.
    ///
    /// Gasta cerca de [`SWEEP_CALL_NS`] no total, para as faltas não
    /// esperarem; devolve `false` se sobraram donos para a volta seguinte.
    fn sweep(&mut self, s: &mut Session) -> bool {
        let owners: Vec<(u32, u64)> = self
            .badges
            .range(self.cursor..)
            .filter(|&(&owner, _)| self.pager.holds(owner))
            .map(|(&owner, &badge)| (owner, badge))
            .collect();
        let end = ostd::time::now_ns().saturating_add(SWEEP_CALL_NS);
        for (owner, badge) in owners {
            if ostd::time::now_ns() >= end {
                self.cursor = owner;
                return false;
            }
            let until = ostd::time::now_ns().saturating_add(SWEEP_CALL_NS);
            let Ok(live) = s.instance_until(owner, until) else {
                break;
            };
            if u64::from(live) == badge >> 32 {
                continue;
            }
            self.badges.remove(&owner);
            let gone = self.pager.forget(owner);
            let n = gone.len();
            for object in gone {
                let _ = ostd::cap::delete(object);
            }
            ostd::debug::print_fmt(format_args!(
                "memd: cliente {owner} morto: {n} região(ões) solta(s) (t={})",
                ostd::time::now_ns()
            ));
        }
        self.cursor = 0;
        true
    }
}

impl Mem for Service {
    fn manage(
        &mut self,
        ctx: &Contexto,
        object: u64,
        base: u64,
        len: u64,
        kind: RegionKind,
        max_compressed: u64,
    ) -> Result<u32, MemError> {
        if max_compressed != 0 {
            return Err(MemError::InvalidArgument);
        }
        let kind = match kind {
            RegionKind::Heap => Kind::Heap,
            RegionKind::Stack => Kind::Stack,
            RegionKind::Anon => Kind::Anon,
            _ => Kind::Cache,
        };
        let owner = owner_of(ctx.badge);
        // Instância nova do mesmo serviço: as regiões da velha saem.
        if self.badges.insert(owner, ctx.badge) != Some(ctx.badge) {
            for old in self.pager.forget(owner) {
                let _ = ostd::cap::delete(old);
            }
        }
        let object = Handle::from_raw(u32::try_from(object).map_err(|_| MemError::AccessDenied)?);
        let id = self
            .pager
            .manage(owner, object, base, len, kind)
            .map_err(wire)?;
        self.kept = true;
        Ok(id)
    }

    fn unmanage(&mut self, ctx: &Contexto, id: u32) -> Result<(), MemError> {
        let object = self.pager.unmanage(owner_of(ctx.badge), id).map_err(wire)?;
        let _ = ostd::cap::delete(object);
        Ok(())
    }
}

const fn wire(e: Erro) -> MemError {
    match e {
        Erro::AccessDenied => MemError::AccessDenied,
        Erro::InvalidArgument => MemError::InvalidArgument,
        Erro::TooMany => MemError::TooMany,
        Erro::Busy => MemError::Busy,
    }
}

const fn reason_of(d: Denial) -> FaultReason {
    match d {
        Denial::NotPageFault => FaultReason::NotPageFault,
        Denial::Null => FaultReason::Null,
        Denial::Protection => FaultReason::Protection,
        Denial::Exec => FaultReason::Exec,
        Denial::Unmanaged => FaultReason::Unmanaged,
        Denial::Commit(_) => FaultReason::Commit,
    }
}

impl Service {
    /// Atende uma mensagem (falta ou `Mem`) e responde pelo `reply`.
    fn answer(&mut self, buf: &mut Buffer, reply: Handle, badge: u64, msg: &Message) {
        let mut caps = [0u64; MSG_MAX_CAPS];
        let got = usize::from(msg.info.caps).min(MSG_MAX_CAPS);
        let received = buf.get().caps;
        for (dst, c) in caps.iter_mut().zip(received).take(got) {
            *dst = u64::from(c);
        }
        self.kept = false;
        if msg.label >> 32 == u64::from(ID_MEM) {
            let mut body = [0u8; MAX_BODY];
            let mut out = [0u8; MAX_BODY];
            // Corpo maior que o protocolo: o despacho o recusa pelo tamanho.
            let n = ipc::copia(buf, msg, &mut body).unwrap_or(MAX_BODY);
            let entry = Entrada {
                rotulo: msg.label,
                badge,
                corpo: &body[..n],
                caps: &caps[..got],
            };
            if let Some(r) = despacha_mem(self, 0, &entry, &mut out, &mut []) {
                let _ = ipc::responde_corpo(reply, buf, r.rotulo, &out[..r.corpo], 0);
            }
        } else {
            let denied = self.pager.denied;
            let label = self.pager.handle(badge, msg);
            let _ = ipc::send(reply, &Message::new(label, &[]), 0);
            if self.pager.denied != denied
                && let Some((_, address, denial)) = self.pager.last_denial
            {
                self.notice = Some((badge, reason_of(denial), address));
            }
        }
        // Capabilities que ninguém guardou não se acumulam.
        let spare = usize::from(self.kept);
        for &c in caps.iter().take(got).skip(spare) {
            if let Ok(c) = u32::try_from(c) {
                let _ = ostd::cap::delete(Handle::from_raw(c));
            }
        }
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let kernel = |name: &[u8]| {
        let mut found = s
            .boot
            .caps()
            .iter()
            .filter(|c| c.kind == KIND_KERNEL && c.name_hash == hash(name))
            .map(|c| Handle::from_raw(c.handle));
        [found.next(), found.next()]
    };
    if let [Some(log), _] = kernel(b"debug") {
        ostd::debug::set_log(log);
    }
    let pressure = kernel(b"mem-pressure");
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let Some(ep) = s
        .boot
        .provided(hash(b"optimus.mem.Mem@1"))
        .map(Handle::from_raw)
    else {
        ostd::debug::print("memd: descritor sem o endpoint de Mem@1");
        ostd::thread::exit()
    };
    let Ok(reply) = ostd::cap::create(quota, ObjectType::Reply, 0) else {
        ostd::thread::exit()
    };
    let mut lines = match pressure {
        [Some(low), Some(critical)] => Lines::new(quota, [low, critical])
            .inspect_err(|e| {
                ostd::debug::print_fmt(format_args!("memd: sem aviso de pressão: {e:?}"));
            })
            .ok(),
        _ => None,
    };
    if s.ready().is_ok() {
        let mut service = Service::default();
        let mut next = ostd::time::now_ns().saturating_add(TICK_NS);
        let mut sweep_at = next;
        let end = loop {
            // Sem linhas de pressão nem regiões, não há o que fazer no prazo.
            let idle = lines.is_none() && service.pager.is_empty();
            let deadline = if idle { 0 } else { next };
            match ipc::recv(ep, reply, deadline) {
                Ok(m) => {
                    service.answer(&mut s.buffer, reply, m.badge, &m.msg);
                    service.tell(&mut s);
                }
                Err(Error::TimedOut) => {}
                Err(e) => break e,
            }
            let now = ostd::time::now_ns();
            if now >= next {
                if let Some(lines) = lines.as_mut() {
                    lines.tick(&mut service.pager);
                }
                if now >= sweep_at && service.sweep(&mut s) {
                    sweep_at = now.saturating_add(SWEEP_NS);
                }
                next = ostd::time::now_ns().saturating_add(TICK_NS);
            }
        };
        let pager = &service.pager;
        ostd::debug::print_fmt(format_args!(
            "memd: encerrado ({end:?}); {} faltas atendidas, {} negadas, {} páginas soltas",
            pager.served, pager.denied, pager.shed_pages
        ));
    }
    ostd::thread::exit()
}
