//! `optfs` (T-814; ADR 0083): o serviço de arquivos do volume `data`, pelos
//! contratos `Directory` e `File` de `idl/optimus/fs.oidl`, no mesmo
//! endpoint.
//!
//! O volume ainda não é montado: está trancado e toda chamada devolve
//! `Locked`. A montagem vem com o cabeçalho de chaves (ADR 0093).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod fs_servidor;

use fs_servidor::{
    Contexto, Directory, Entrada, File, FsError, ID_DIRECTORY, ID_FILE, Stat, despacha_directory,
    despacha_file,
};
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, MSG_MAX_CAPS, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Maior corpo de um pedido (`list`: o caminho de 1024 bytes e a posição).
const MAX_BODY: usize = 1040;
/// Maior corpo de uma resposta (`list`: 3072 bytes de entradas).
const MAX_REPLY: usize = 3080;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O volume trancado.
struct Locked;

impl Directory for Locked {
    fn stat(&mut self, _: &Contexto, _: &str) -> Result<Stat, FsError> {
        Err(FsError::Locked)
    }

    fn list(&mut self, _: &Contexto, _: &str, _: u32) -> Result<&[u8], FsError> {
        Err(FsError::Locked)
    }

    fn open(&mut self, _: &Contexto, _: &str) -> Result<u64, FsError> {
        Err(FsError::Locked)
    }
}

impl File for Locked {
    fn attach(&mut self, _: &Contexto, _: u64, _: u32) -> Result<(), FsError> {
        Err(FsError::Locked)
    }

    fn read(&mut self, _: &Contexto, _: u64, _: u32) -> Result<u32, FsError> {
        Err(FsError::Locked)
    }

    fn close(&mut self, _: &Contexto) -> Result<(), FsError> {
        Err(FsError::Locked)
    }
}

/// Atende `Directory` e `File` em `ep` até o endpoint ser revogado.
fn serve(ep: Handle, quota: Handle, s: &mut Session, svc: &mut Locked) -> Error {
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
        // Capabilities de um pedido (a região do `attach`) não se acumulam.
        let n_caps = usize::from(rec.msg.info.caps).min(MSG_MAX_CAPS);
        let received = s.buffer.get().caps;
        let mut caps = [0u64; MSG_MAX_CAPS];
        for (dst, c) in caps.iter_mut().zip(received).take(n_caps) {
            *dst = u64::from(c);
        }
        let dispatched = ipc::copia(&mut s.buffer, &rec.msg, &mut body)
            .ok()
            .and_then(|n| {
                let entry = Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &body[..n],
                    caps: &caps[..n_caps],
                };
                match (rec.msg.label >> 32) as u32 {
                    ID_FILE => despacha_file(svc, 0, &entry, &mut out, &mut []),
                    // Outra interface: o `despacha_directory` responde
                    // `UnknownInterface`.
                    _ => despacha_directory(svc, 0, &entry, &mut out, &mut [0]),
                }
            });
        for c in received.into_iter().take(n_caps) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
        let resp = match dispatched {
            Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &out[..d.corpo]),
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
    ostd::debug::print("optfs: volume trancado");
    let e = serve(ep, quota, &mut s, &mut Locked);
    ostd::debug::print_fmt(format_args!("optfs: encerrado ({e:?})"));
    ostd::thread::exit()
}
