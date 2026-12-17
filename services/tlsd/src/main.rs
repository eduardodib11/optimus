//! `tlsd` (T-654; ADR 0070 e 0071): sessões TLS 1.3 como serviço.
//!
//! O cliente abre uma conexão por `optimus.net.Tls@1` (`tls.oidl`), entrega
//! o próprio endpoint do `netd` (para o `netd` aplicar o `NetAccess` dele) e
//! os anéis de texto claro. O `tlsd` abre o socket TCP no `netd`, faz o
//! handshake e leva os bytes entre os anéis. As chaves e o estado do
//! handshake ficam neste processo; a lógica está em [`otls::session`] (testada
//! no host contra o `rustls`) e aqui só há a cola com o kernel.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ostd::kabi::{Error, Handle};
use ostd::rt::Start;
use ostd::svc::Session;

mod conn;
mod service;
#[allow(unused_imports, reason = "código gerado")]
mod socket_cliente;
#[allow(unused_imports, clippy::type_complexity, reason = "código gerado")]
mod tls_servidor;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Âncoras de confiança da imagem (ADR 0071, item 5).
static ROOTS: &[u8] = include_bytes!("../../../data/trust/roots.der");

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// `interface_id(nome, 1)` (ADR 0033).
pub(crate) fn interface_id(name: &[u8]) -> u32 {
    let mut full = [0u8; 64];
    full[..name.len()].copy_from_slice(name);
    full[name.len()..name.len() + 2].copy_from_slice(b"@1");
    hash(&full[..name.len() + 2])
}

/// Roda o serviço; `Ok` traz o erro do kernel que o encerrou (o `svcmgr`
/// fecha o `CapSpace` no fim), `Err` o que impediu a partida.
fn run(s: &mut Session) -> Result<Error, &'static str> {
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s
        .boot
        .provided(interface_id(b"optimus.net.Tls"))
        .map(Handle::from_raw)
        .ok_or("sem endpoint do serviço")?;
    // O `timed` já partiu (é `needs` obrigatório); sem ele, só o modo `pin`.
    let clock = s.connect(interface_id(b"optimus.time.Clock"), 0).ok();
    let anchors = ox509::verify::Anchors::parse(ROOTS).map_err(|_| "raízes ilegíveis")?;
    let mut svc =
        service::Tls::new(s, quota, ep, clock, anchors).map_err(|_: Error| "criar o serviço")?;
    svc.ready();
    Ok(svc.run())
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    // O `tlsd` faz cripto: sem entropia do kernel (ADR 0039, item 5), não
    // parte.
    if ostd::rand::secure_fill(&mut [0u8; 1]).is_err() {
        ostd::debug::print("tlsd: falhou (sem entropia do kernel)");
        ostd::thread::exit()
    }
    match run(&mut s) {
        Ok(e) => ostd::debug::print_fmt(format_args!("tlsd: encerrado ({e:?})")),
        Err(e) => ostd::debug::print_fmt(format_args!("tlsd: falhou ({e})")),
    }
    ostd::thread::exit()
}
