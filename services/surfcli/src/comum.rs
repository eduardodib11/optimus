//! O que os dois clientes de teste fazem: conectar ao `displayd`, criar uma
//! superfície de cor sólida, apresentá-la e esperar o quadro.

use oinput::client::{self, Input};
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::Consumer;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

use crate::sessao::{self, WAIT_NS};
use crate::surface_cliente::{Role, SurfaceCliente, SurfaceError};

/// Onde as superfícies ficam mapeadas.
const SURFACE_VA: u64 = 0x30_0000_0000;
const VA_STEP: u64 = 0x10_0000;
/// Onde o anel de entrada fica mapeado.
const INPUT_VA: u64 = 0x31_0000_0000;

/// Um cliente ligado ao `displayd`.
pub struct Client {
    /// A sessão.
    pub session: Session,
    /// O contrato.
    pub display: SurfaceCliente,
    notify: Handle,
    quota: Handle,
    surfaces: u64,
}

impl Client {
    /// Conecta e registra a `Notification`. `Err(true)`: o `svcmgr` negou
    /// por o manifesto não ter a capability.
    pub fn connect(mut session: Session) -> Result<Self, bool> {
        let quota = Handle::from_raw(session.boot.quota().unwrap_or(0));
        let (display, notify) = Self::attach(&mut session, quota)?;
        Ok(Self {
            session,
            display,
            notify,
            quota,
            surfaces: 0,
        })
    }

    /// Endpoint do `displayd` com uma `Notification` nova registrada.
    fn attach(session: &mut Session, quota: Handle) -> Result<(SurfaceCliente, Handle), bool> {
        let until = ostd::time::now_ns().saturating_add(WAIT_NS);
        loop {
            let ep = sessao::connect(session, b"optimus.display.Surface@1")?;
            let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).map_err(|_| false)?;
            let signal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).map_err(|_| false)?;
            let display = SurfaceCliente::new(ep);
            match display.set_notify(&mut session.buffer, signal) {
                Ok(Ok(())) => return Ok((display, ntfy)),
                // O cliente pode notar a queda antes do `svcmgr`, que ainda
                // entrega o endpoint da instância morta: pede outro.
                Err(Error::PeerClosed | Error::InvalidHandle) if ostd::time::now_ns() < until => {
                    let _ = (ostd::cap::delete(ep), ostd::cap::delete(ntfy));
                    sessao::pause();
                }
                _ => return Err(false),
            }
        }
    }

    /// Depois de `PeerClosed`: volta ao `displayd` novo pelo `svcmgr` (ADR
    /// 0074, item 10). A `Notification` é nova para não sobrar bit de quadro
    /// da instância morta.
    #[allow(dead_code, reason = "só o cliente de caos")]
    pub fn reconnect(&mut self) -> bool {
        let Ok((display, notify)) = Self::attach(&mut self.session, self.quota) else {
            return false;
        };
        let _ = ostd::cap::delete(self.notify);
        self.display = display;
        self.notify = notify;
        true
    }

    /// Um `MemoryObject` de `bytes` pintado de `argb` e a cópia só de leitura
    /// que vai ao `displayd`.
    pub fn buffer(&mut self, bytes: u64, argb: u32) -> Option<(Handle, Mapping)> {
        let bytes = bytes.next_multiple_of(4096);
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, bytes).ok()?;
        let va = SURFACE_VA + self.surfaces * VA_STEP;
        self.surfaces += 1;
        let mut map = Mapping::new(SELF, obj, va, bytes, ostd::kabi::vm::WRITE).ok()?;
        for px in map.bytes_mut()?.chunks_exact_mut(4) {
            px.copy_from_slice(&argb.to_le_bytes());
        }
        let read = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
        // O mapeamento e a cópia seguram o objeto: sem a original, a cota
        // volta quando o `displayd` larga a superfície (ou morre).
        let _ = ostd::cap::delete(obj);
        Some((read, map))
    }

    /// Uma cópia só de leitura de um objeto `LAZY` sem nenhuma página.
    pub fn lazy_buffer(&mut self, bytes: u64) -> Option<Handle> {
        let obj = ostd::mem::create_lazy(self.quota, bytes).ok()?;
        ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()
    }

    /// `create_surface` de cor sólida.
    pub fn create(
        &mut self,
        width: u16,
        height: u16,
        role: Role,
        argb: u32,
    ) -> Option<Result<u32, SurfaceError>> {
        let stride = (u32::from(width) * 4).next_multiple_of(16);
        let (cap, _map) = self.buffer(u64::from(stride) * u64::from(height), argb)?;
        let r =
            self.display
                .create_surface(&mut self.session.buffer, cap, width, height, stride, role);
        let _ = ostd::cap::delete(cap);
        r.ok()
    }

    /// `present` da superfície inteira.
    pub fn present(&mut self, surface: u32) -> Option<Result<(), SurfaceError>> {
        self.try_present(surface).ok()
    }

    /// Como [`Client::present`], com o erro de IPC.
    pub fn try_present(
        &mut self,
        surface: u32,
    ) -> Result<Result<(), SurfaceError>, ostd::kabi::Error> {
        // `count` 0 e os 16 retângulos zerados.
        let r = [0u64; 16];
        self.display.present(
            &mut self.session.buffer,
            surface,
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
    }

    /// Espera o buffer ser liberado e o bit de próximo quadro.
    pub fn wait_frame(&self) -> bool {
        let until = ostd::time::now_ns().saturating_add(WAIT_NS);
        let mut bits = 0;
        while bits & 0b11 != 0b11 {
            if ostd::time::now_ns() > until {
                return false;
            }
            bits |= ostd::cap::ntfy_poll(self.notify).unwrap_or(0);
            ostd::thread::yield_now();
        }
        true
    }

    /// Cria o anel de entrada e o entrega ao `displayd`.
    pub fn attach_input(&mut self) -> Option<Consumer> {
        let bytes = ostd::ring::object_bytes(client::RING_BYTES);
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, bytes).ok()?;
        let ring = Consumer::create(
            obj,
            INPUT_VA,
            client::RING_BYTES,
            client::RING_KIND,
            self.notify,
        )
        .ok()?;
        let rw = ostd::cap::mint(obj, Rights::MAP | Rights::READ | Rights::WRITE, 0, None).ok()?;
        let signal = ostd::cap::mint(self.notify, Rights::SIGNAL, 0, None).ok()?;
        self.display
            .attach_input(&mut self.session.buffer, rw, signal)
            .ok()?
            .ok()?;
        Some(ring)
    }

    /// Cria, apresenta e espera o quadro.
    pub fn show(&mut self, width: u16, height: u16, role: Role, argb: u32) -> bool {
        self.show_id(width, height, role, argb).is_some()
    }

    /// [`Client::show`] que devolve o id da superfície.
    pub fn show_id(&mut self, width: u16, height: u16, role: Role, argb: u32) -> Option<u32> {
        match self.create(width, height, role, argb) {
            Some(Ok(id)) if matches!(self.present(id), Some(Ok(()))) && self.wait_frame() => {
                Some(id)
            }
            _ => None,
        }
    }
}

/// A próxima tecla do anel (código e aperto) antes de `until`.
pub fn next_key(ring: &mut Consumer, until: u64) -> Option<(u16, bool)> {
    let mut rec = [0u8; 8];
    loop {
        match ring.pop(&mut rec) {
            Ok(Some((kind, n))) => {
                if let Some(Input::Key { code, pressed }) = client::decode(kind, &rec[..n]) {
                    return Some((code, pressed));
                }
            }
            Ok(None) if ostd::time::now_ns() < until => sessao::pause(),
            _ => return None,
        }
    }
}

/// Prazo de `ns` a partir de agora.
pub fn after(ns: u64) -> u64 {
    ostd::time::now_ns().saturating_add(ns)
}
