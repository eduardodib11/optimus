//! `surfcli-p` (T-714): faz o papel de um serviço autorizado a pedir à Faixa
//! de Confiança. Confere as recusas, abre uma confirmação e espera a resposta.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod sessao;
mod trusted_cliente;

use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use trusted_cliente::{Answer, Kind, TrustedCliente, TrustedError};

ostd::entry!(main);

/// O texto do pedido, que o `xtask` também lê para conferir a captura.
const SUMMARY: &str = include_str!("../pedido.txt");

/// Abre o pedido; devolve o número dele e a `Notification` da resposta.
fn ask(s: &mut Session, faixa: &TrustedCliente) -> Option<(u32, Handle)> {
    let quota = Handle::from_raw(s.boot.quota()?);
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let signal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    faixa.set_notify(&mut s.buffer, signal).ok()?.ok()?;
    let blank = faixa.confirm(&mut s.buffer, Kind::Confirm, " ").ok()?;
    let other = faixa.answer(&mut s.buffer, 999).ok()?;
    if blank != Err(TrustedError::BadRequest) || other != Err(TrustedError::BadRequest) {
        return None;
    }
    let id = faixa
        .confirm(&mut s.buffer, Kind::Confirm, SUMMARY)
        .ok()?
        .ok()?;
    let answer = faixa.answer(&mut s.buffer, id).ok()?;
    (answer == Ok(Answer::Pending)).then_some((id, ntfy))
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    let Ok(ep) = sessao::connect(&mut s, b"optimus.display.Trusted@1") else {
        ostd::debug::print("pedinte: falhou: sem a faixa");
        ostd::thread::exit()
    };
    let faixa = TrustedCliente::new(ep);
    let Some((id, ntfy)) = ask(&mut s, &faixa) else {
        ostd::debug::print("pedinte: falhou: pedido");
        ostd::thread::exit()
    };
    ostd::debug::print("pedinte: pedido aberto");
    let _ = ostd::cap::ntfy_wait(ntfy);
    match faixa.answer(&mut s.buffer, id) {
        Ok(Ok(Answer::Accepted)) => ostd::debug::print("pedinte: confirmado"),
        Ok(Ok(Answer::Refused)) => ostd::debug::print("pedinte: recusado"),
        _ => ostd::debug::print("pedinte: falhou: resposta"),
    }
    ostd::thread::exit()
}
