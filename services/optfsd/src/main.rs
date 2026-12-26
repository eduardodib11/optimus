//! `optfs` (T-814; ADR 0083): o serviço de arquivos do volume `data`, pelos
//! contratos `Directory` e `File` de `idl/optimus/fs.oidl`, no mesmo
//! endpoint.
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
mod fs_servidor;
#[path = "../../drvcli/src/keyd_cliente.rs"]
mod keyd_cliente;
#[path = "../../memcli/src/mem_cliente.rs"]
mod mem_cliente;
mod mount;
mod serve;
#[path = "../../drvcli/src/storage_cliente.rs"]
mod storage_cliente;

use fs_servidor::{Entrada, ID_DIRECTORY, ID_FILE, despacha_directory, despacha_file};
use mount::{Pending, WAKE_BADGE};
use ostd::boxed::Box;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use serve::{Server, is_folder_badge};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Maior corpo de um pedido (`rename`: dois caminhos de 1024 bytes).
const MAX_BODY: usize = 2080;
/// Maior corpo de uma resposta (`list`: 3072 bytes de entradas).
const MAX_REPLY: usize = 3080;
/// Versão menor de `optimus.fs` servida (a do `fs.oidl` e do manifesto).
const MINOR: u16 = 1;
/// Quanto esperar o `svcmgr` dizer de que pasta é um badge.
const FOLDER_NS: u64 = 500_000_000;
/// Prioridade do processo (a do manifesto), também a da thread da senha.
const PRIORITY: u8 = 120;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Atende `Directory` e `File` em `ep` até o endpoint ser revogado.
fn serve(
    ep: Handle,
    quota: Handle,
    session: &mut Option<Box<Session>>,
    svc: &mut Server,
    pending: &mut Option<Pending>,
) -> Error {
    let reply = match ostd::cap::create(quota, ObjectType::Reply, 0) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let (mut body, mut out) = ([0u8; MAX_BODY], [0u8; MAX_REPLY]);
    let mut got = ipc::recv(ep, reply, 0);
    loop {
        let rec = match got {
            Ok(rec) => rec,
            Err(e) => return e,
        };
        // A thread da senha terminou: monta e volta a ouvir. É um `send`, sem
        // resposta.
        if rec.badge == WAKE_BADGE {
            if let Some(p) = pending.take() {
                svc.volume = p.finish(session, quota);
                log_state(svc.volume.as_ref());
            }
            got = ipc::recv(ep, reply, 0);
            continue;
        }
        let Some(s) = session.as_deref_mut() else {
            return Error::InvalidHandle;
        };
        // Capabilities de um pedido (a região do `attach`) não se acumulam.
        let n_caps = usize::from(rec.msg.info.caps).min(MSG_MAX_CAPS);
        let received = s.buffer.get().caps;
        let mut caps = [0u64; MSG_MAX_CAPS];
        for (dst, c) in caps.iter_mut().zip(received).take(n_caps) {
            *dst = u64::from(c);
        }
        let mut caps_out = [0u64; 1];
        let copied = ipc::copia(&mut s.buffer, &rec.msg, &mut body).ok();
        // O primeiro pedido de um badge de pasta: pergunta ao `svcmgr` qual é
        // (o corpo já saiu do buffer). Sem resposta, o pedido é recusado.
        if svc.volume.is_some() && is_folder_badge(rec.badge) && !svc.knows(rec.badge) {
            let mut answer = [0u8; osvc::MAX_FOLDER_BYTES];
            let until = ostd::time::now_ns().saturating_add(FOLDER_NS);
            if let Ok((write, path)) = s.folder_until(rec.badge, &mut answer, until) {
                svc.learn(rec.badge, path, write);
            }
        }
        // O disco leva a sessão durante o pedido, para religar ao `storaged`.
        if let Some(v) = svc.volume.as_mut() {
            v.io_mut().inner_mut().lend(session.take());
        }
        let dispatched = copied.and_then(|n| {
            let entry = Entrada {
                rotulo: rec.msg.label,
                badge: rec.badge,
                corpo: &body[..n],
                caps: &caps[..n_caps],
            };
            match (rec.msg.label >> 32) as u32 {
                ID_FILE => despacha_file(svc, MINOR, &entry, &mut out, &mut []),
                // O `Directory`; para outra interface, o mesmo despacho
                // responde `UnknownInterface`.
                _ => despacha_directory(svc, MINOR, &entry, &mut out, &mut caps_out),
            }
        });
        if let Some(v) = svc.volume.as_mut() {
            *session = v.io_mut().inner_mut().take_back();
        }
        let Some(s) = session.as_deref_mut() else {
            return Error::InvalidHandle;
        };
        for c in received.into_iter().take(n_caps) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
        let resp = match dispatched {
            Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &out[..d.corpo]).map(|mut m| {
                if d.caps == 1 {
                    s.buffer.get().caps[0] = caps_out[0] as u32;
                    m.info.caps = 1;
                }
                m
            }),
            None => Ok(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
        };
        let resp = match resp {
            Ok(m) => m,
            Err(e) => return e,
        };
        got = match ipc::reply_recv(ep, reply, &resp, 0) {
            // O chamador sumiu enquanto a resposta ia (prazo vencido ou
            // morte): isso não encerra o serviço. Se o endpoint caiu, o
            // `recv` falha e o laço sai.
            Err(Error::PeerClosed) => ipc::recv(ep, reply, 0),
            other => other,
        };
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
    let mut session = Some(Box::new(s));
    let e = serve(ep, quota, &mut session, &mut server, &mut pending);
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
