//! `surfcli-a` (T-713): o app de teste. Confere o que o `displayd` recusa
//! (camadas do `cockpit`, geometria, superfície alheia) e mostra um retângulo
//! vermelho na camada `app`. Sem a capability no manifesto (`negado.toml`),
//! confere que nem o endpoint recebe.
//!
//! Depois (T-715) liga o anel de entrada: nada chega enquanto o foco é do
//! `cockpit`; com o foco, chega só a tecla `b` (e não o Super+Esc).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod comum;
mod sessao;
mod surface_cliente;

use comum::{Client, after, next_key};
use ostd::rt::Start;
use surface_cliente::{Role, SurfaceError};

ostd::entry!(main);

/// Vermelho opaco (`ARGB8888`).
const COLOR: u32 = 0xffff_0000;
/// Scancode da tecla `b`.
const KEY_B: u16 = 0x30;

fn input(c: &mut Client) -> Option<()> {
    let mut ring = c.attach_input()?;
    ostd::debug::print("surfcli: app ouvindo");
    // A primeira tecla que chegar tem de ser a `b`.
    if next_key(&mut ring, after(20_000_000_000))? != (KEY_B, true) {
        return None;
    }
    ostd::debug::print("surfcli: app recebeu b");
    let until = after(3_000_000_000);
    while let Some((code, _)) = next_key(&mut ring, until) {
        if code != KEY_B {
            return None;
        }
    }
    Some(())
}

fn refusals(c: &mut Client) -> Option<()> {
    let denied = |r| r == Some(Err(SurfaceError::Denied));
    if !denied(c.create(8, 8, Role::Shell, COLOR)) || !denied(c.create(8, 8, Role::Overlay, COLOR))
    {
        return None;
    }
    // Linha desalinhada e altura maior que o objeto entregue (uma página).
    for (width, height, stride) in [(8, 8, 36), (64, 64, 256)] {
        let (cap, _map) = c.buffer(4096, COLOR)?;
        let r =
            c.display
                .create_surface(&mut c.session.buffer, cap, width, height, stride, Role::App);
        if !matches!(r, Ok(Err(SurfaceError::BadBuffer))) {
            return None;
        }
    }
    // Objeto `LAZY` sem páginas (ADR 0079): derrubava o `displayd`.
    let lazy = c.lazy_buffer(4096)?;
    let r = c
        .display
        .create_surface(&mut c.session.buffer, lazy, 8, 8, 32, Role::App);
    if !matches!(r, Ok(Err(SurfaceError::BadBuffer))) {
        return None;
    }
    let focus = c.display.focus(&mut c.session.buffer, Role::App).ok();
    if !denied(focus.map(|r| r.map(|()| 0))) {
        return None;
    }
    (c.present(999) == Some(Err(SurfaceError::BadSurface))).then_some(())
}

fn main(start: Start) -> ! {
    let Some(session) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match Client::connect(session) {
        Err(true) => ostd::debug::print("surfcli: sem capability: Surface negada"),
        Err(false) => ostd::debug::print("surfcli: falhou: sem displayd"),
        Ok(mut c) => {
            if refusals(&mut c).is_some() {
                ostd::debug::print("surfcli: recusas do displayd ok");
            } else {
                ostd::debug::print("surfcli: falhou: recusas");
            }
            if c.show(32, 16, Role::App, COLOR) {
                ostd::debug::print("surfcli: app composto");
                if input(&mut c).is_some() {
                    ostd::debug::print("surfcli: app só com a tecla dele");
                } else {
                    ostd::debug::print("surfcli: falhou: entrada do app");
                }
            } else {
                ostd::debug::print("surfcli: falhou: app");
            }
        }
    }
    ostd::thread::exit()
}
