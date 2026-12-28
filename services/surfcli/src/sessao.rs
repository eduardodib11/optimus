//! A partida dos clientes de teste: sessão, log e ligação ao `displayd`.

use ostd::kabi::Handle;
use ostd::rt::Start;
use ostd::svc::{Session, SvcError};

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Quanto esperar o `displayd` subir e o quadro sair.
pub const WAIT_NS: u64 = 10_000_000_000;
const CALL_NS: u64 = 200_000_000;

pub fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

pub fn pause() {
    let until = ostd::time::now_ns().saturating_add(50_000_000);
    while ostd::time::now_ns() < until {
        ostd::thread::yield_now();
    }
}

/// A capability `kernel:<name>` que o manifesto deu ao processo.
pub fn kernel_cap(s: &Session, name: &[u8]) -> Option<Handle> {
    s.boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(name))
        .map(|c| Handle::from_raw(c.handle))
}

/// Sessão com o `svcmgr`, o log ligado e `ready` dado.
pub fn start(start: &Start) -> Option<Session> {
    let mut s = Session::start(start.args).ok()?;
    if let Some(log) = kernel_cap(&s, b"debug") {
        ostd::debug::set_log(log);
    }
    s.ready().ok()?;
    Some(s)
}

/// O endpoint de `interface`, esperando o provedor subir. `Err(true)`: o
/// `svcmgr` negou por o manifesto não ter a capability.
pub fn connect(session: &mut Session, interface: &[u8]) -> Result<Handle, bool> {
    let iid = hash(interface);
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    loop {
        let call_until = ostd::time::now_ns().saturating_add(CALL_NS);
        match session.connect_svc_until(iid, 0, call_until) {
            Ok(Ok(h)) => return Ok(h),
            Ok(Err(SvcError::NotInManifest)) => return Err(true),
            _ if ostd::time::now_ns() < until => pause(),
            _ => return Err(false),
        }
    }
}
