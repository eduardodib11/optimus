//! `surfcli-b` (T-713): faz o papel do `cockpit` (o nome do manifesto de
//! teste) e mostra a camada `shell`, azul na área inteira, e a `overlay`,
//! verde no canto inferior direito.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod comum;
mod sessao;
mod surface_cliente;

use comum::Client;
use ostd::rt::Start;
use surface_cliente::Role;

ostd::entry!(main);

/// Azul e verde opacos (`ARGB8888`).
const SHELL: u32 = 0xff00_00ff;
const OVERLAY: u32 = 0xff00_ff00;

fn run(c: &mut Client) -> bool {
    let Ok(Ok(out)) = c.display.output(&mut c.session.buffer) else {
        return false;
    };
    c.show(out.width, out.height - out.top, Role::Shell, SHELL)
        && c.show(16, 8, Role::Overlay, OVERLAY)
}

fn main(start: Start) -> ! {
    let Some(session) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match Client::connect(session) {
        Ok(mut c) => {
            if run(&mut c) {
                ostd::debug::print("surfcli: cockpit composto");
            } else {
                ostd::debug::print("surfcli: falhou: cockpit");
            }
        }
        Err(_) => ostd::debug::print("surfcli: falhou: sem displayd"),
    }
    ostd::thread::exit()
}
