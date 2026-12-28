//! O serviço `auditd` (T-836; ADR 0086, itens 9 e 10): serve `Audit@1` e
//! grava cada decisão no log encadeado em `/data/audit`. A cadeia, as épocas e
//! a recuperação estão na biblioteca ([`auditd`]); aqui ficam o IPC, os nomes
//! de quem grava e os relógios.
//!
//! Uma thread, sem heap. O log é aberto quando dá: no boot o volume ainda está
//! trancado, e até a senha chegar todo `append` recebe `Unavailable`, o que
//! nega os passos R2 e R3.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[allow(
    clippy::type_complexity,
    reason = "gerado: a tupla dos parâmetros de `append`"
)]
mod audit_servidor;
mod disk;
#[path = "../../fscli/src/fs_cliente.rs"]
mod fs_cliente;
#[path = "../../drvcli/src/keyd_cliente.rs"]
mod keyd_cliente;
mod time_cliente;

use audit_servidor::{self as wire, AuditError, Contexto, Entrada, ID_AUDIT, Verdict};
use auditd::format::{Entry, MAX_NAME};
use auditd::{EPOCH_ITEMS, Log};
use disk::Disk;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use time_cliente::ClockCliente;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Imagem de teste (`xtask test`, `OPTIMUS_KTEST_DEBUG`).
const TESTE: bool = option_env!("OPTIMUS_KTEST_DEBUG").is_some();
/// A de teste fecha épocas curtas, para caberem num boot.
const LIMIT: u64 = if TESTE { 4 } else { EPOCH_ITEMS };
/// Corpo do maior pedido, com folga, e da maior resposta.
const BODY: usize = 1024;
const ANSWER: usize = 16;
/// De quanto em quanto tempo olhar o relógio das épocas e tentar abrir o log.
const IDLE_NS: u64 = 1_000_000_000;
/// Quanto esperar o relógio: sem ele o registro leva zero.
const CLOCK_NS: u64 = 200_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O nome de um serviço, como o `svcmgr` o conhece.
#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; MAX_NAME],
    len: usize,
}

impl Name {
    /// O do dono de `badge`; vazio se o `svcmgr` não o conhece.
    fn of(session: &mut Session, badge: u64) -> Self {
        let mut bytes = [0; MAX_NAME];
        #[allow(clippy::cast_possible_truncation, reason = "o id é a metade baixa")]
        let len = session.name_of(badge as u32, &mut bytes).unwrap_or(0);
        Self { bytes, len }
    }

    fn get(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

struct Service {
    disk: Disk,
    log: Option<Log>,
    clock: Option<Handle>,
}

impl Service {
    /// O log aberto, abrindo-o se preciso.
    fn log(&mut self) -> Option<&mut Log> {
        if self.log.as_ref().is_some_and(Log::lost) {
            self.log = None;
            self.disk.close();
        }
        if self.log.is_none() {
            let now = ostd::time::now_ns();
            let (log, report) = Log::open(&mut self.disk, now, LIMIT).ok()?;
            ostd::debug::print_fmt(format_args!(
                "auditd: aberto: {} registros, {} selos",
                report.entries, report.seals
            ));
            if let Some((segment, _, fault)) = report.first {
                ostd::debug::print_fmt(format_args!(
                    "auditd: ALERTA: {} defeitos; seg {segment}: {fault:?}",
                    report.faults
                ));
            }
            if report.unchecked > 0 {
                ostd::debug::print("auditd: ALERTA: assinaturas sem conferir");
            }
            self.log = Some(log);
        }
        self.log.as_mut()
    }

    /// Fecha a época se é hora.
    fn tick(&mut self) {
        let now = ostd::time::now_ns();
        if self.log().is_some()
            && let Some(log) = self.log.as_mut()
        {
            let open = log.segment();
            log.tick(&mut self.disk, now);
            sealed(open, log);
        }
    }

    /// A hora UTC em ns, ou zero.
    fn utc(&mut self) -> i64 {
        let session = &mut self.disk.session;
        if self.clock.is_none() {
            let until = ostd::time::now_ns().saturating_add(CLOCK_NS);
            let id = hash(b"optimus.time.Clock@1");
            self.clock = session
                .connect_svc_until(id, 0, until)
                .ok()
                .and_then(Result::ok);
        }
        let Some(ep) = self.clock else { return 0 };
        let clock = ClockCliente {
            ep,
            prazo: ostd::time::now_ns().saturating_add(CLOCK_NS),
        };
        match clock.now(&mut session.buffer) {
            Ok(Ok(time)) => time.utc,
            _ => 0,
        }
    }

    /// Atende um pedido de `ep`, se houver até `until`.
    fn turn(&mut self, ep: Handle, reply: Handle, until: u64) -> Result<(), Error> {
        let rec = match ipc::recv(ep, reply, until) {
            Ok(rec) => rec,
            Err(Error::TimedOut | Error::PeerClosed) => return Ok(()),
            Err(e) => return Err(e),
        };
        // Nenhum método recebe capabilities: as que vierem são soltas.
        let caps = self.disk.session.buffer.get().caps;
        for h in caps.into_iter().take(usize::from(rec.msg.info.caps)) {
            let _ = ostd::cap::delete(Handle::from_raw(h));
        }
        let mut body = [0; BODY];
        let mut out = [0; ANSWER];
        let done = match ipc::copia(&mut self.disk.session.buffer, &rec.msg, &mut body) {
            Ok(n) => {
                let call = Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &body[..n],
                    caps: &[],
                };
                wire::despacha_audit(self, 1, &call, &mut out, &mut [])
            }
            Err(_) => None,
        };
        let answer = match done {
            Some(d) => ipc::monta(&mut self.disk.session.buffer, d.rotulo, &out[..d.corpo])?,
            None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
        };
        // Quem desistiu de esperar não muda o que foi gravado.
        let _ = ipc::send(reply, &answer, 0);
        Ok(())
    }
}

impl wire::Audit for Service {
    fn append(
        &mut self,
        ctx: &Contexto,
        at: u64,
        caller: u64,
        request: u64,
        tool: &str,
        verdict: Verdict,
        reason: u8,
        labels: u8,
        hash: &[u8],
        summary: &str,
    ) -> Result<u64, AuditError> {
        let writer_name = Name::of(&mut self.disk.session, ctx.badge);
        let caller_name = Name::of(&mut self.disk.session, caller);
        let utc = self.utc();
        let now = ostd::time::now_ns();
        let at = if at == 0 || at > now { now } else { at };
        // A hora é a da decisão, não a da gravação.
        let waited = i64::try_from(now - at).unwrap_or(0);
        let utc_ns = if utc == 0 { 0 } else { utc - waited };
        let mut args_hash = [0; 32];
        let n = hash.len().min(args_hash.len());
        args_hash[..n].copy_from_slice(&hash[..n]);
        let entry = Entry {
            writer: ctx.badge,
            caller,
            request,
            mono_ns: at,
            utc_ns,
            verdict: verdict.0,
            reason,
            labels,
            args_hash,
            writer_name: writer_name.get(),
            caller_name: caller_name.get(),
            tool,
            summary,
        };
        // Um registro que não se sabe se ficou abre o log de novo na próxima.
        self.log().ok_or(AuditError::Unavailable)?;
        let log = self.log.as_mut().ok_or(AuditError::Unavailable)?;
        let open = log.segment();
        let done = log.append(&mut self.disk, now, &entry);
        sealed(open, log);
        done.map_err(|_| AuditError::Unavailable)
    }
}

/// Diz que a época do segmento `open` fechou, se fechou.
fn sealed(open: u64, log: &Log) {
    if log.segment() != open {
        ostd::debug::print_fmt(format_args!("auditd: época {open} fechada"));
    }
}

fn serve(svc: &mut Service, ep: Handle, quota: Handle) -> Result<(), Error> {
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
    let mut tick_at = 0;
    loop {
        let now = ostd::time::now_ns();
        if now >= tick_at {
            svc.tick();
            tick_at = now.saturating_add(IDLE_NS);
        }
        svc.turn(ep, reply, tick_at)?;
        // Depois da resposta: quem pediu não espera a toa. O `svcmgr` parte
        // outro `auditd`, com a pasta do `optfs` novo.
        if svc.disk.gone {
            ostd::debug::print("auditd: o optfs reiniciou: partindo de novo");
            let _ = ostd::thread::exit_group(1);
        }
    }
}

fn main(start: Start) -> ! {
    let Ok(mut session) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let caps = session.boot.caps();
    if let Some(c) = caps
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(session.boot.quota().unwrap_or(0));
    let Some(ep) = session.boot.provided(ID_AUDIT).map(Handle::from_raw) else {
        ostd::debug::print("auditd: falhou: descritor sem o endpoint");
        ostd::thread::exit()
    };
    // O `svcmgr` só parte o `auditd` depois do `optfs`; um endpoint inválido
    // faz todo `append` receber `Unavailable`.
    let folder = session.boot.folder(hash(b"/data/audit")).unwrap_or(0);
    if session.ready().is_err() {
        ostd::thread::exit()
    }
    let Some(disk) = Disk::new(session, Handle::from_raw(folder), quota) else {
        ostd::debug::print("auditd: falhou: sem memória para a região");
        ostd::thread::exit()
    };
    let mut svc = Service {
        disk,
        log: None,
        clock: None,
    };
    if let Err(e) = serve(&mut svc, ep, quota) {
        ostd::debug::print_fmt(format_args!("auditd: encerrado ({e:?})"));
    }
    ostd::thread::exit()
}
