//! `optfs` (T-814; ADR 0083): o serviço de arquivos do volume `data`, pelos
//! contratos de `idl/optimus/fs.oidl`: `Directory` e `File` num endpoint,
//! `Files` (as ferramentas da IA, T-845) em outro.
//!
//! Uma thread: espera no `Directory` e olha o `Files` a cada volta, como o
//! `policyd` com os dois dele. Um passo R2 ou R3 é resgatado no `policyd`
//! antes do despacho; o `policyd` pode estar, nesse instante, gravando no
//! `auditd`, que grava aqui: ele desiste no prazo dele e responde.
//!
//! Na partida pede ao `keyd` a chave do volume (ADR 0093) e monta quando ela
//! chega; numa partição em branco, pede antes a senha nova e cria o volume
//! (T-815). Sem volume, sem chave ou enquanto a senha não é digitada, fica
//! trancado e toda chamada devolve `Locked`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(clippy::cast_possible_truncation)]

mod disk;
#[allow(clippy::needless_borrow, reason = "código gerado pelo oidlc")]
mod fs_servidor;
#[path = "../../drvcli/src/keyd_cliente.rs"]
mod keyd_cliente;
#[path = "../../memcli/src/mem_cliente.rs"]
mod mem_cliente;
mod mount;
#[path = "../../polcli/src/policy_cliente.rs"]
mod policy_cliente;
mod serve;
#[path = "../../drvcli/src/storage_cliente.rs"]
mod storage_cliente;
mod tools;

use fs_servidor::{
    Despacho, Entrada, ID_DIRECTORY, ID_FILE, ID_FILES, despacha_directory, despacha_file,
    despacha_files,
};
use mount::{Pending, WAKE_BADGE};
use ostd::boxed::Box;
use ostd::ipc::{self, Message, Received};
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vec;
use ostd::vec::Vec;
use policy_cliente::RedeemCliente;
use serve::{Server, is_folder_badge};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Maior corpo de um pedido (`files.write`: caminho e texto).
const MAX_BODY: usize = 3584;
/// Maior corpo de uma resposta (`files.search` e `files.read`).
const MAX_REPLY: usize = 4032;
/// Versão menor de `optimus.fs` servida (a do `fs.oidl` e do manifesto).
const MINOR: u16 = 3;
/// Quanto esperar o `svcmgr` dizer de que pasta é um badge.
const FOLDER_NS: u64 = 500_000_000;
/// Prioridade do processo (a do manifesto), também a da thread da senha.
const PRIORITY: u8 = 120;
/// Quanto esperar no `Directory` antes de olhar o `Files`: o quanto uma
/// ferramenta da IA pode demorar a mais para ser atendida.
const IDLE_NS: u64 = 20_000_000;
/// Prazo já vencido: o `recv` só pega o que está na fila.
const POLL: u64 = 1;
/// Quanto esperar o `policyd` num resgate.
const REDEEM_NS: u64 = 10_000_000_000;
/// Quanto esperar a hora do `timed`, e de quanto em quanto tempo tentar.
const CLOCK_NS: u64 = 200_000_000;
const CLOCK_RETRY_NS: u64 = 10_000_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// A hora de parede, perguntada uma vez ao `timed` e levada pelo relógio
/// monotônico.
#[derive(Default)]
struct Wall {
    /// Segundos UTC menos segundos desde o boot.
    offset: Option<u64>,
    next_try: u64,
}

impl Wall {
    fn secs(&mut self, s: &mut Session) -> Option<u64> {
        let now = ostd::time::now_ns();
        if self.offset.is_none() && now >= self.next_try {
            self.next_try = now.saturating_add(CLOCK_RETRY_NS);
            self.offset = ask(s).map(|utc| utc.saturating_sub(now / 1_000_000_000));
        }
        self.offset.map(|o| o + now / 1_000_000_000)
    }
}

/// `Clock.now` do `timed`, em segundos UTC.
fn ask(s: &mut Session) -> Option<u64> {
    let iface = hash(b"optimus.time.Clock@1");
    let until = ostd::time::now_ns().saturating_add(CLOCK_NS);
    let clock = s.connect_svc_until(iface, 0, until).ok()?.ok()?;
    let msg = Message::new(u64::from(iface) << 32, &[]);
    let reply = ipc::call(clock, &msg, until).ok();
    let _ = ostd::cap::delete(clock);
    let r = reply?;
    match (r.msg.label == osvc::REPLY_OK, r.msg.payload()) {
        (true, &[unix_ns, ..]) => Some(unix_ns / 1_000_000_000),
        _ => None,
    }
}

/// Pergunta ao `policyd` se o passo `tool` pedido por `caller`, com o corpo
/// `body`, foi autorizado. Sem `policyd` ou sem resposta, não (ADR 0086, item
/// 7).
fn redeem(s: &mut Session, tool: &str, body: &[u8], caller: u64) -> bool {
    let until = ostd::time::now_ns().saturating_add(REDEEM_NS);
    let Some((auth, args)) = body
        .first_chunk()
        .map(|b| u64::from_le_bytes(*b))
        .zip(policyd::args_hash(body))
    else {
        return false;
    };
    let id = hash(b"optimus.policy.Redeem@1");
    let Ok(Ok(ep)) = s.connect_svc_until(id, 0, until) else {
        return false;
    };
    let client = RedeemCliente { ep, prazo: until };
    let ok = client.redeem(&mut s.buffer, auth, tool, &args, caller) == Ok(Ok(()));
    let _ = ostd::cap::delete(ep);
    ok
}

/// O que o laço leva de um pedido para o outro.
struct Loop<'a> {
    quota: Handle,
    /// Emprestada ao disco durante cada pedido, para religar ao `storaged`.
    s: &'a mut Option<Box<Session>>,
    svc: &'a mut Server,
    wall: Wall,
    body: Vec<u8>,
    out: Vec<u8>,
}

impl Loop<'_> {
    /// Atende o pedido `rec`, que chegou no endpoint de `Files` se `files`, e
    /// monta a resposta.
    fn answer(&mut self, rec: &Received, files: bool) -> Result<Message, Error> {
        let Some(s) = self.s.as_deref_mut() else {
            return Err(Error::InvalidHandle);
        };
        // Capabilities de um pedido (a região do `attach`) não se acumulam.
        let n_caps = usize::from(rec.msg.info.caps).min(MSG_MAX_CAPS);
        let received = s.buffer.get().caps;
        let mut caps = [0u64; MSG_MAX_CAPS];
        for (dst, c) in caps.iter_mut().zip(received).take(n_caps) {
            *dst = u64::from(c);
        }
        let mut caps_out = [0u64; 1];
        let copied = ipc::copia(&mut s.buffer, &rec.msg, &mut self.body).ok();
        let label = rec.msg.label;
        let (body, out) = (&self.body, &mut self.out);
        // Só o `Files` tem autorização a resgatar.
        let (now, authorized) = if files {
            let now = self.wall.secs(s);
            // O resgate só quando há volume: trancado, a resposta é `Locked` e
            // a autorização não se gasta.
            let authorized = copied.is_some_and(|n| {
                self.svc.volume.is_some()
                    && tools::needs_auth(label)
                        .is_some_and(|tool| redeem(s, tool, &body[..n], rec.badge))
            });
            (now, authorized)
        } else {
            // O primeiro pedido de um badge de pasta: pergunta ao `svcmgr`
            // qual é (o corpo já saiu do buffer). Sem resposta, o pedido é
            // recusado.
            if self.svc.volume.is_some() && is_folder_badge(rec.badge) && !self.svc.knows(rec.badge)
            {
                let mut answer = [0u8; osvc::MAX_FOLDER_BYTES];
                let until = ostd::time::now_ns().saturating_add(FOLDER_NS);
                if let Ok((write, path)) = s.folder_until(rec.badge, &mut answer, until) {
                    self.svc.learn(rec.badge, path, write);
                }
            }
            if let Some(v) = self.svc.volume.as_mut() {
                v.set_now(self.wall.secs(s).unwrap_or(0));
            }
            (None, false)
        };
        // O disco leva a sessão durante o pedido, para religar ao `storaged`.
        if let Some(v) = self.svc.volume.as_mut() {
            v.io_mut().inner_mut().lend(self.s.take());
        }
        let dispatched: Option<Despacho> = copied.and_then(|n| {
            let entry = Entrada {
                rotulo: label,
                badge: rec.badge,
                corpo: &body[..n],
                caps: if files { &[] } else { &caps[..n_caps] },
            };
            if files {
                let texts = tools::Texts::default();
                let mut t = tools::Tools::new(self.svc, authorized, now, &texts);
                return despacha_files(&mut t, MINOR, &entry, out, &mut []);
            }
            match (label >> 32) as u32 {
                ID_FILE => despacha_file(self.svc, MINOR, &entry, out, &mut []),
                // O `Directory`; para outra interface, o mesmo despacho
                // responde `UnknownInterface`.
                _ => despacha_directory(self.svc, MINOR, &entry, out, &mut caps_out),
            }
        });
        if let Some(v) = self.svc.volume.as_mut() {
            *self.s = v.io_mut().inner_mut().take_back();
        }
        let Some(s) = self.s.as_deref_mut() else {
            return Err(Error::InvalidHandle);
        };
        for c in received.into_iter().take(n_caps) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
        match dispatched {
            Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &self.out[..d.corpo]).map(|mut m| {
                if d.caps == 1 {
                    s.buffer.get().caps[0] = caps_out[0] as u32;
                    m.info.caps = 1;
                }
                m
            }),
            None => Ok(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
        }
    }
}

/// Atende `Directory` e `File` em `ep` e `Files` em `files`, até um deles ser
/// revogado.
fn serve(
    ep: Handle,
    files: Option<Handle>,
    l: &mut Loop<'_>,
    pending: &mut Option<Pending>,
) -> Error {
    let reply = match ostd::cap::create(l.quota, ObjectType::Reply, 0) {
        Ok(r) => r,
        Err(e) => return e,
    };
    loop {
        let until = if files.is_some() {
            ostd::time::now_ns().saturating_add(IDLE_NS)
        } else {
            0
        };
        match ipc::recv(ep, reply, until) {
            // A thread da senha terminou: monta e volta a ouvir. É um `send`,
            // sem resposta.
            Ok(rec) if rec.badge == WAKE_BADGE => {
                if let Some(p) = pending.take() {
                    l.svc.volume = p.finish(l.s, l.quota);
                    log_state(l.svc.volume.as_ref());
                }
            }
            Ok(rec) => {
                if let Err(e) = handle(l, &rec, false, reply) {
                    return e;
                }
            }
            // O chamador sumiu antes da resposta: o serviço segue.
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(e) => return e,
        }
        let Some(files) = files else { continue };
        match ipc::recv(files, reply, POLL) {
            Ok(rec) => {
                if let Err(e) = handle(l, &rec, true, reply) {
                    return e;
                }
            }
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(e) => return e,
        }
    }
}

/// Responde um pedido. O chamador que sumiu (prazo vencido ou morte) não
/// encerra o serviço.
fn handle(l: &mut Loop<'_>, rec: &Received, files: bool, reply: Handle) -> Result<(), Error> {
    let answer = l.answer(rec, files)?;
    let sent = ipc::send(reply, &answer, 0);
    l.svc.settle(sent.is_ok());
    match sent {
        Ok(()) | Err(Error::PeerClosed) => Ok(()),
        Err(e) => Err(e),
    }
}

fn log_state(volume: Option<&mount::Volume>) {
    match volume {
        Some(v) => ostd::debug::print_fmt(format_args!("optfs: volume montado (txg {})", v.txg())),
        None => ostd::debug::print("optfs: volume trancado"),
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let Some(ep) = s.boot.provided(ID_DIRECTORY).map(Handle::from_raw) else {
        ostd::debug::print("optfs: sem o endpoint do Directory");
        ostd::thread::exit()
    };
    let _ = s.ready();
    let mut pending = mount::start(&mut s, quota, ep, PRIORITY);
    match &pending {
        Some(_) => ostd::debug::print("optfs: esperando a senha"),
        None => log_state(None),
    }
    let mut server = Server::new(ep, None);
    let files = s.boot.provided(ID_FILES).map(Handle::from_raw);
    let mut session = Some(Box::new(s));
    let e = serve(
        ep,
        files,
        &mut Loop {
            quota,
            s: &mut session,
            svc: &mut server,
            wall: Wall::default(),
            body: vec![0; MAX_BODY],
            out: vec![0; MAX_REPLY],
        },
        &mut pending,
    );
    if let Some(s) = session.as_deref_mut() {
        if let Some(v) = server.volume.take() {
            v.into_io().into_inner().release(&mut s.buffer);
        }
        if let Some(p) = pending.take() {
            p.release(&mut s.buffer);
        }
    }
    ostd::debug::print_fmt(format_args!("optfs: encerrado ({e:?})"));
    // A thread da senha pode estar presa no `keyd`: sai o processo inteiro.
    let _ = ostd::thread::exit_group(0);
    ostd::thread::exit()
}
