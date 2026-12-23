//! `hudcli` (T-719): manda ao `cockpit` uma spec malformada, um `fechar` sem
//! spec (ambos recusados) e então a spec de `spec.json`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod hud_cliente;
// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../surfcli/src/sessao.rs"]
mod sessao;

use hud_cliente::{HudCliente, HudError};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

const SPEC: &[u8] = include_bytes!("../spec.json");
const SPEC_VA: u64 = 0x30_0000_0000;

ostd::entry!(main);

/// O endpoint do `cockpit`, que pode ainda estar partindo.
fn esperar(s: &mut Session) -> Option<Handle> {
    for _ in 0..6 {
        match sessao::connect(s, b"optimus.hud.Hud@1") {
            Ok(h) => return Some(h),
            // Fora do manifesto: não adianta insistir.
            Err(true) => return None,
            Err(false) => {}
        }
    }
    None
}

fn run(s: &mut Session) -> Option<()> {
    let quota = Handle::from_raw(s.boot.quota()?);
    let hud = HudCliente::new(esperar(s)?);
    let bytes = (SPEC.len() as u64).next_multiple_of(4096);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let mut map = Mapping::new(SELF, obj, SPEC_VA, bytes, ostd::kabi::vm::WRITE).ok()?;
    let destino = map.bytes_mut()?.get_mut(..SPEC.len())?;
    destino.copy_from_slice(SPEC);
    let len = u32::try_from(SPEC.len()).ok()?;
    let mut mostrar = |len: u32| {
        let read = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
        let r = hud.mostrar(&mut s.buffer, read, len).ok();
        let _ = ostd::cap::delete(read);
        r
    };
    // Cortada no meio, a spec é recusada inteira.
    if mostrar(len / 2)? != Err(HudError::BadSpec) {
        return None;
    }
    if hud.fechar(&mut s.buffer, "teste").ok()? != Err(HudError::BadSpec) {
        return None;
    }
    let read = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
    hud.mostrar(&mut s.buffer, read, len).ok()?.ok()
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    ostd::debug::print(if run(&mut s).is_some() {
        "hudcli: spec entregue"
    } else {
        "hudcli: falhou"
    });
    ostd::thread::exit()
}
