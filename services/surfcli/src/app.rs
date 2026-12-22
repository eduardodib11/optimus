//! `surfcli-a` (T-713): o app de teste. Confere o que o `displayd` recusa
//! (camadas do `cockpit`, geometria, superfície alheia) e mostra um retângulo
//! vermelho na camada `app`. Sem a capability no manifesto (`negado.toml`),
//! confere que nem o endpoint recebe.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod comum;
mod sessao;
mod surface_cliente;

use comum::Client;
use ostd::rt::Start;
use surface_cliente::{Role, SurfaceError};

ostd::entry!(main);

/// Vermelho opaco (`ARGB8888`).
const COLOR: u32 = 0xffff_0000;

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
            } else {
                ostd::debug::print("surfcli: falhou: app");
            }
        }
    }
    ostd::thread::exit()
}
