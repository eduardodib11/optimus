//! `surfcli-s` (T-818): faz o papel de quem abre um volume. Cria um, o
//! desbloqueia e, na segunda vez, tem o pedido recusado com Esc. A senha é
//! digitada na Faixa de Confiança pelo `xtask`; este cliente nunca a vê.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[path = "../../drvcli/src/keyd_cliente.rs"]
mod keyd_cliente;
mod sessao;

use keyd_cliente::{KeydError, KeyringCliente};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const UUID: &str = "0102030405060708090a0b0c0d0e0f10";

fn run(s: &mut Session, keyring: &KeyringCliente) -> Option<()> {
    let slots = keyring.create_volume(&mut s.buffer, UUID).ok()?.ok()?;
    ostd::debug::print("senha: volume criado");
    let mut hex = [0u8; 404];
    let n = optcrypt::keyring::to_hex(slots.as_slice(), &mut hex);
    let hex = core::str::from_utf8(&hex[..n]).ok()?;
    let keys = keyring.unlock(&mut s.buffer, UUID, hex).ok()?.ok()?;
    if keys.as_slice().len() != 96 {
        return None;
    }
    ostd::debug::print("senha: volume desbloqueado");
    let again = keyring.unlock(&mut s.buffer, UUID, hex).ok()?;
    matches!(again, Err(KeydError::Cancelled)).then_some(())?;
    ostd::debug::print("senha: pedido recusado");
    Some(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    let Ok(ep) = sessao::connect(&mut s, b"optimus.keyd.Keyring@1") else {
        ostd::debug::print("senha: falhou: sem o keyd");
        ostd::thread::exit()
    };
    if run(&mut s, &KeyringCliente::new(ep)).is_none() {
        ostd::debug::print("senha: falhou");
    }
    ostd::thread::exit()
}
