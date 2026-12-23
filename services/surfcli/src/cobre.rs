//! `surfcli-t` (T-714): um app que tenta tomar o lugar da Faixa de Confiança.
//! Sem a capability no manifesto, não recebe o endpoint de `Trusted`; e a
//! superfície dele, do tamanho da tela inteira, fica fora da faixa.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[allow(dead_code, reason = "este cliente não usa a entrada")]
mod comum;
mod sessao;
mod surface_cliente;

use comum::Client;
use ostd::rt::Start;
use surface_cliente::Role;

ostd::entry!(main);

/// Vermelho opaco (`ARGB8888`).
const COLOR: u32 = 0xffff_0000;

fn cover(c: &mut Client) -> bool {
    let Ok(Ok(out)) = c.display.output(&mut c.session.buffer) else {
        return false;
    };
    c.show(out.width, out.height, Role::App, COLOR)
}

fn main(start: Start) -> ! {
    let Some(mut session) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if sessao::connect(&mut session, b"optimus.display.Trusted@1") == Err(true) {
        ostd::debug::print("cobre: sem capability: Trusted negada");
    } else {
        ostd::debug::print("cobre: falhou: Trusted sem capability");
    }
    if Client::connect(session).is_ok_and(|mut c| cover(&mut c)) {
        ostd::debug::print("cobre: tela coberta");
    } else {
        ostd::debug::print("cobre: falhou: superfície");
    }
    ostd::thread::exit()
}
