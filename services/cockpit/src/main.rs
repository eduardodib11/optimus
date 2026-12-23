//! `cockpit` (T-718): lê o estado local a cada segundo e, quando ele muda,
//! desenha o Repouso e o entrega ao `displayd` na camada `shell`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

// Stubs do `oidlc` que já existem nos clientes dos dois contratos.
#[path = "../../netcli/src/netconfig_cliente.rs"]
mod netconfig_cliente;
#[path = "../../surfcli/src/surface_cliente.rs"]
mod surface_cliente;

use cockpit::estado::{Estado, Rede};
use cockpit::repouso::Tela;
use netconfig_cliente::ConfigCliente;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::{Session, SvcError};
use ostd::time::{Duration, now_ns};
use ostd::vm::{Mapping, SELF};
use surface_cliente::{Role, SurfaceCliente, SurfaceError};

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Onde a superfície fica mapeada.
const SURFACE_VA: u64 = 0x30_0000_0000;
/// Quanto esperar um provedor subir ou um quadro sair.
const WAIT_NS: u64 = 10_000_000_000;
const CALL_NS: u64 = 200_000_000;
const PERIODO: Duration = Duration::from_secs(1);
const MINUTO_NS: i64 = 60_000_000_000;

ostd::entry!(main);

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O endpoint de `interface`, esperando o provedor subir.
fn connect(s: &mut Session, interface: &[u8]) -> Option<Handle> {
    let until = now_ns().saturating_add(WAIT_NS);
    loop {
        let call = now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(hash(interface), 0, call) {
            Ok(Ok(h)) => return Some(h),
            Ok(Err(SvcError::NotInManifest)) => return None,
            _ if now_ns() < until => ostd::time::sleep(Duration::from_millis(50)),
            _ => return None,
        }
    }
}

/// O retrato de agora, só com leituras locais.
fn ler(s: &mut Session, rede: Option<&ConfigCliente>, boot: Option<(i64, u64)>) -> Estado {
    let cpus = ostd::thread::cpus().map_or(1, |(n, _)| u32::try_from(n).unwrap_or(u32::MAX));
    let ram = ostd::mem::stats().map_or(0, |m| {
        let usados = m.total.saturating_sub(m.free);
        u8::try_from(usados.saturating_mul(100) / m.total.max(1)).unwrap_or(100)
    });
    let rede = rede.map_or(Rede::Desconectada, |r| {
        let ip = matches!(r.status(&mut s.buffer), Ok(Ok(n)) if n.ip != 0);
        match r.dns_mode(&mut s.buffer) {
            _ if !ip => Rede::Desconectada,
            Ok(Ok(0)) => Rede::Segura,
            Ok(Ok(2)) => Rede::EmClaro,
            _ => Rede::SemDns,
        }
    });
    let minuto = boot.and_then(|(wall, at)| {
        let wall = wall.checked_add(i64::try_from(now_ns().checked_sub(at)?).ok()?)?;
        u16::try_from(wall.div_euclid(MINUTO_NS).rem_euclid(24 * 60)).ok()
    });
    Estado {
        cpus,
        ram,
        rede,
        dma_isolado: ostd::dev::dma_isolated().unwrap_or(false),
        minuto,
    }
}

/// Espera o buffer ser liberado e o próximo quadro (bits 0 e 1).
fn quadro(notify: Handle) -> bool {
    let until = now_ns().saturating_add(WAIT_NS);
    let mut bits = 0;
    while bits & 0b11 != 0b11 {
        if now_ns() > until {
            return false;
        }
        bits |= ostd::cap::ntfy_poll(notify).unwrap_or(0);
        ostd::time::sleep(Duration::from_millis(5));
    }
    true
}

/// `present` da superfície inteira.
fn present(display: &SurfaceCliente, s: &mut Session, id: u32) -> Option<()> {
    let r = [0u64; 16];
    display
        .present(
            &mut s.buffer,
            id,
            0,
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
            r[5],
            r[6],
            r[7],
            r[8],
            r[9],
            r[10],
            r[11],
            r[12],
            r[13],
            r[14],
            r[15],
        )
        .ok()?
        .ok()
}

/// Liga a superfície `shell` e a mantém em dia; só volta em erro. `mostrou`
/// diz se algum quadro chegou à tela.
fn run(s: &mut Session, mostrou: &mut bool) -> Option<()> {
    let quota = Handle::from_raw(s.boot.quota()?);
    let display = SurfaceCliente::new(connect(s, b"optimus.display.Surface@1")?);
    let notify = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let signal = ostd::cap::mint(notify, Rights::SIGNAL, 0, None).ok()?;
    display.set_notify(&mut s.buffer, signal).ok()?.ok()?;
    let tela_do_displayd = match display.output(&mut s.buffer).ok()? {
        Ok(tela) => tela,
        // Máquina sem dispositivo de vídeo: fica parado, sem reinício em laço.
        Err(SurfaceError::Io) => {
            ostd::debug::print("cockpit: sem vídeo");
            loop {
                ostd::time::sleep(PERIODO);
            }
        }
        Err(_) => return None,
    };
    let largura = tela_do_displayd.width;
    let altura = tela_do_displayd.height.checked_sub(tela_do_displayd.top)?;
    let mut tela = Tela::new(largura, altura, holo::Scale::default())?;

    let stride = u32::from(largura) * 4;
    let stride = stride.next_multiple_of(16);
    let bytes = (u64::from(stride) * u64::from(altura)).next_multiple_of(4096);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let mut map = Mapping::new(SELF, obj, SURFACE_VA, bytes, ostd::kabi::vm::WRITE).ok()?;
    let read = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
    let id = display
        .create_surface(&mut s.buffer, read, largura, altura, stride, Role::Shell)
        .ok()?
        .ok()?;
    let _ = ostd::cap::delete(read);
    let _ = ostd::cap::delete(obj);

    let rede = connect(s, b"optimus.net.Socket@1").map(ConfigCliente::new);
    let boot = ostd::time::boot_wall().ok().flatten();
    let mut anterior = None;
    loop {
        let estado = ler(s, rede.as_ref(), boot);
        if anterior != Some(estado) {
            let pixels = tela.desenhar(&estado)?;
            let linhas = map.bytes_mut()?.chunks_exact_mut(stride as usize);
            for (destino, linha) in linhas.zip(pixels.chunks_exact(usize::from(largura))) {
                for (d, p) in destino.chunks_exact_mut(4).zip(linha) {
                    d.copy_from_slice(&p.to_le_bytes());
                }
            }
            present(&display, s, id)?;
            if !quadro(notify) {
                return None;
            }
            ostd::debug::print_fmt(format_args!("cockpit: repouso {}", estado.linha()));
            anterior = Some(estado);
            *mostrou = true;
        }
        ostd::time::sleep(PERIODO);
    }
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
    // Sem o `displayd` ou na queda dele, sai: o `svcmgr` o parte de novo.
    let mut mostrou = false;
    if s.ready().is_ok() && run(&mut s, &mut mostrou).is_none() {
        // Depois de um quadro, é o desligamento ou a queda do `displayd`.
        ostd::debug::print(if mostrou {
            "cockpit: encerrado: sem o displayd"
        } else {
            "cockpit: falhou: displayd indisponível"
        });
    }
    ostd::thread::exit()
}
