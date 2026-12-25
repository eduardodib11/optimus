//! `fscli` (T-814): o serviço de teste do `optfs`. Com o volume trancado,
//! toda chamada tem de devolver `Locked`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod fs_cliente;
// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../surfcli/src/sessao.rs"]
mod sessao;

use fs_cliente::{DirectoryCliente, FsError};
use ostd::ipc::{self, Message};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

fn run(s: &mut Session) -> Result<(), &'static str> {
    let ep = sessao::connect(s, b"optimus.fs.Directory@1").map_err(|_| "sem o optfs")?;
    let dir = DirectoryCliente::new(ep);
    let stat = dir.stat(&mut s.buffer, "").map_err(|_| "chamada stat")?;
    let list = dir.list(&mut s.buffer, "", 0).map_err(|_| "chamada list")?;
    let open = dir
        .open(&mut s.buffer, "nota.txt")
        .map_err(|_| "chamada open")?;
    if stat.err() != Some(FsError::Locked)
        || list.err() != Some(FsError::Locked)
        || open.err() != Some(FsError::Locked)
    {
        return Err("volume trancado devia dar Locked");
    }
    // Interface que o endpoint não conhece: erro de protocolo 1,
    // `UnknownInterface` (ADR 0033, seção 2).
    let other = ipc::call(ep, &Message::new(1 << 32, &[]), 0).map_err(|_| "chamada alheia")?;
    if other.msg.label != (2 << 62) | 1 {
        return Err("interface alheia devia dar UnknownInterface");
    }
    ostd::debug::print("fscli: trancado: Locked");
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if let Err(e) = run(&mut s) {
        ostd::debug::print_fmt(format_args!("fscli: falhou: {e}"));
    }
    ostd::thread::exit()
}
