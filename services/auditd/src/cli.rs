//! `audcli` (T-836): o serviço de teste do `auditd`. Grava seis registros,
//! esperando o volume ser desbloqueado; quem confere a cadeia e as assinaturas
//! é o próprio `auditd`, no boot seguinte.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[path = "../../policyd/src/audit_cliente.rs"]
#[allow(clippy::duplicated_attributes)]
mod audit_cliente;
#[path = "../../surfcli/src/sessao.rs"]
#[allow(dead_code)]
mod sessao;

use audit_cliente::{AuditCliente, Verdict};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const RECORDS: u64 = 6;
/// Quanto esperar o volume abrir.
const WAIT_NS: u64 = 25_000_000_000;

fn run(s: &mut Session) -> Result<(), &'static str> {
    let ep = sessao::connect(s, b"optimus.audit.Audit@1").map_err(|_| "sem o auditd")?;
    let audit = AuditCliente::new(ep);
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    for request in 0..RECORDS {
        loop {
            let done = audit
                .append(
                    &mut s.buffer,
                    0,
                    0,
                    request,
                    "files.list",
                    // O último exercita um veredito do `Audit@1.1` (T-885).
                    if request + 1 == RECORDS {
                        Verdict::Done
                    } else {
                        Verdict::Free
                    },
                    0,
                    0,
                    &[0x5A; 32],
                    "audcli: registro de teste",
                )
                .map_err(|_| "chamada append")?;
            if done.is_ok() {
                break;
            }
            if ostd::time::now_ns() >= until {
                return Err("o volume não abriu");
            }
            sessao::pause();
        }
    }
    ostd::debug::print("audcli: gravado");
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if let Err(e) = run(&mut s) {
        ostd::debug::print_fmt(format_args!("audcli: falhou: {e}"));
    }
    ostd::thread::exit()
}
