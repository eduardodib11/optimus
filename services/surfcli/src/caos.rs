//! `surfcli-c` (T-741): o cliente do caos da interface. Sobe com um dos dois
//! manifestos de teste (`cockpit`: camadas `shell` e `overlay`; o outro:
//! `app`), mostra as superfícies, espera o `displayd` morrer,
//! volta ao `displayd` novo e refaz tudo em outras cores.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod comum;
mod sessao;
mod surface_cliente;

use comum::Client;
use ostd::kabi::Error;
use ostd::rt::Start;
use surface_cliente::Role;

ostd::entry!(main);

/// Cores (`ARGB8888`) antes e depois da queda: app, `shell` e `overlay`.
const BEFORE: [u32; 3] = [0xffff_0000, 0xff00_00ff, 0xff00_ff00];
const AFTER: [u32; 3] = [0xffff_ff00, 0xff00_ffff, 0xffff_00ff];
/// Quanto esperar a queda.
const FALL_NS: u64 = 60_000_000_000;

/// Só o `cockpit` cria `overlay`; a superfície de sondagem é apagada.
fn is_cockpit(c: &mut Client) -> bool {
    let Some(Ok(id)) = c.create(8, 8, Role::Overlay, 0) else {
        return false;
    };
    let _ = c.display.destroy_surface(&mut c.session.buffer, id);
    true
}

/// Mostra as superfícies do papel; devolve o id de uma delas.
fn show(c: &mut Client, cockpit: bool, colors: [u32; 3]) -> Option<u32> {
    if !cockpit {
        return c.show_id(32, 16, Role::App, colors[0]);
    }
    let out = c.display.output(&mut c.session.buffer).ok()?.ok()?;
    c.show_id(out.width, out.height - out.top, Role::Shell, colors[1])?;
    c.show_id(16, 8, Role::Overlay, colors[2])
}

/// Apresenta até o `displayd` morrer. O pedido em voo na hora da queda volta
/// com `PeerClosed`; o seguinte, com `InvalidHandle`, porque o `svcmgr`
/// revoga as cópias do endpoint da instância morta.
fn wait_fall(c: &mut Client, surface: u32) -> bool {
    let until = ostd::time::now_ns().saturating_add(FALL_NS);
    while ostd::time::now_ns() < until {
        match c.try_present(surface) {
            Ok(Ok(())) => sessao::pause(),
            Err(Error::PeerClosed | Error::InvalidHandle) => return true,
            r => {
                ostd::debug::print_fmt(format_args!("surfcli: caos: present: {r:?}"));
                return false;
            }
        }
    }
    false
}

fn run(c: &mut Client) -> Option<()> {
    let cockpit = is_cockpit(c);
    let role = if cockpit { "cockpit" } else { "app" };
    let surface = show(c, cockpit, BEFORE)?;
    ostd::debug::print_fmt(format_args!("surfcli: caos: {role} no ar"));
    if !wait_fall(c, surface) {
        return None;
    }
    ostd::debug::print_fmt(format_args!("surfcli: caos: queda vista ({role})"));
    if !c.reconnect() {
        return None;
    }
    show(c, cockpit, AFTER)?;
    ostd::debug::print_fmt(format_args!("surfcli: caos: {role} refeito"));
    Some(())
}

fn main(start: Start) -> ! {
    let Some(session) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match Client::connect(session) {
        Ok(mut c) => {
            if run(&mut c).is_none() {
                ostd::debug::print("surfcli: falhou: caos");
            }
        }
        Err(_) => ostd::debug::print("surfcli: falhou: sem displayd"),
    }
    ostd::thread::exit()
}
