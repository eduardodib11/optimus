//! `surfcli-b` (T-713): faz o papel do `cockpit` (o nome do manifesto de
//! teste) e mostra a camada `shell`, azul na área inteira, e a `overlay`,
//! verde no canto inferior direito. Depois (T-715) liga o anel de entrada:
//! sem escolha o foco é dele, e a tecla `a` chega; então passa o foco ao app
//! e confere que mais nenhuma tecla vem.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod comum;
mod sessao;
mod surface_cliente;

use comum::{Client, after, next_key};
use ostd::rt::Start;
use surface_cliente::Role;

ostd::entry!(main);

/// Azul e verde opacos (`ARGB8888`).
const SHELL: u32 = 0xff00_00ff;
const OVERLAY: u32 = 0xff00_ff00;
/// Scancode da tecla `a`.
const KEY_A: u16 = 0x1e;

fn input(c: &mut Client) -> Option<()> {
    let mut ring = c.attach_input()?;
    ostd::debug::print("surfcli: cockpit ouvindo");
    let until = after(15_000_000_000);
    // Espera a soltura: senão ela iria ao app depois da troca de foco.
    while next_key(&mut ring, until)? != (KEY_A, false) {}
    ostd::debug::print("surfcli: cockpit recebeu a");
    let until = after(5_000_000_000);
    while c.display.focus(&mut c.session.buffer, Role::App).ok()? != Ok(()) {
        if ostd::time::now_ns() > until {
            return None;
        }
        ostd::thread::yield_now();
    }
    ostd::debug::print("surfcli: foco no app");
    // Só as repetições de `a` podem ter ficado.
    let until = after(3_000_000_000);
    while let Some((code, _)) = next_key(&mut ring, until) {
        if code != KEY_A {
            return None;
        }
    }
    Some(())
}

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
                if input(&mut c).is_some() {
                    ostd::debug::print("surfcli: cockpit sem a tecla do app");
                } else {
                    ostd::debug::print("surfcli: falhou: entrada do cockpit");
                }
            } else {
                ostd::debug::print("surfcli: falhou: cockpit");
            }
        }
        Err(_) => ostd::debug::print("surfcli: falhou: sem displayd"),
    }
    ostd::thread::exit()
}
