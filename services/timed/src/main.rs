//! `timed` como serviço (T-358; ADR 0037): sobe pelo `svcmgr`, pega o
//! endpoint de `optimus.time.Clock@1` no descritor, avisa `ready` e atende
//! `now()` com a hora do boot, se ela passar do piso da imagem
//! ([`timed::Clock::from_image_boot`], ADR 0095).
//!
//! Ao subir, registra a hora do RTC que o `optboot` leu (T-515), para o
//! cenário de integração conferir com a hora do QEMU, ou por que a recusou.
//!
//! `now()` (método 0) responde as palavras `[unix_ns, mono_ns,
//! uncertainty_ns, synced]`. O `set()` e o `Admin@1` vêm com o `connect`
//! dos clientes.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

/// Data do commit de que a imagem saiu, em s Unix, gravada pelo `xtask`
/// (ADR 0095, item 1). Sem ela nenhuma hora do RTC vale.
const IMAGE_UNIX: Option<&str> = option_env!("OPTIMUS_IMAGE_UNIX");

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// `interface_id("optimus.time.Clock", 1)`.
fn clock_id() -> u32 {
    let h = optcrypt::blake3::hash(b"optimus.time.Clock@1");
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn serve(ep: Handle, quota: Handle, clock: &timed::Clock) -> Result<(), Error> {
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
    let iid = u64::from(clock_id());
    loop {
        let r = ipc::recv(ep, reply, 0)?;
        let answer = if r.msg.label >> 32 == iid && r.msg.label.trailing_zeros() >= 16 {
            match clock.now(ostd::time::now_ns()) {
                Ok(t) => Message::new(
                    osvc::REPLY_OK,
                    &[
                        t.unix_ns.cast_unsigned(),
                        t.mono_ns,
                        t.uncertainty_ns,
                        u64::from(t.synced),
                    ],
                ),
                Err(_) => Message::new(osvc::REPLY_ERR, &[0]),
            }
        } else {
            Message::new(osvc::REPLY_UNKNOWN_METHOD, &[])
        };
        let _ = ipc::send(reply, &answer, 0);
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
    let Some(ep) = s.boot.provided(clock_id()).map(Handle::from_raw) else {
        ostd::thread::exit()
    };
    let image = IMAGE_UNIX.and_then(|s| s.parse().ok());
    let rtc = ostd::time::boot_wall().ok().flatten();
    let clock = match rtc {
        Some((wall, at)) => timed::Clock::from_image_boot(wall, at, image),
        None => timed::Clock::from_boot(0, 0, false),
    };
    match (clock.now(ostd::time::now_ns()), rtc) {
        (Ok(t), _) => ostd::debug::print_fmt(format_args!(
            "timed: hora do RTC em {} s (Unix)",
            t.unix_ns / 1_000_000_000
        )),
        (Err(_), None) => ostd::debug::print("timed: sem hora do RTC"),
        (Err(_), Some(_)) if image.is_none() => {
            ostd::debug::print("timed: imagem sem data, RTC ignorado");
        }
        (Err(_), Some((wall, _))) => ostd::debug::print_fmt(format_args!(
            "timed: RTC antes da imagem: {} s",
            wall / 1_000_000_000
        )),
    }
    if s.ready().is_ok() {
        let _ = serve(ep, quota, &clock);
    }
    ostd::thread::exit()
}
