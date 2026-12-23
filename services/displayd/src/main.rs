//! `displayd` (T-713; ADR 0074): o compositor. É o cliente do `DisplayDevice`
//! e serve `optimus.display.Surface@1`: cada cliente entrega o `MemoryObject`
//! da superfície (só `MAP|READ`), e o `displayd` compõe as camadas abaixo da
//! Faixa de Confiança pelo `gpu-hal`, a 30 quadros por segundo e só onde há
//! dano. A composição está em `displayd::compositor`; aqui ficam o IPC, os
//! mapeamentos e o dispositivo.
//!
//! A entrada do `inputd` vai ao cliente com foco (`entrada_io`, T-715).
//!
//! O vídeo só é ligado no primeiro pedido de um cliente: sem cliente, o
//! serviço fica parado no `recv` e não toca no quadro.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(clippy::cast_possible_truncation)]

mod display_cliente;
mod entrada_io;
#[allow(
    clippy::similar_names,
    clippy::type_complexity,
    reason = "gerado: a tupla dos 16 campos de dano"
)]
mod surface_servidor;

use display_cliente::DisplayDeviceCliente;
use displayd::compositor::{self, Compositor, MAX_CLIENTS, MAX_DAMAGE, STRIP_HEIGHT, Spec};
use entrada_io::Inputs;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};
use surface_servidor::{Contexto, ID_SURFACE, Output, Role, Surface, SurfaceError};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Onde o quadro e as superfícies ficam mapeados.
const FB_VA: u64 = 0x30_0000_0000;
const SURFACE_VA: u64 = 0x31_0000_0000;
/// Passo entre as vagas: cabe a maior superfície (4096 x 4096 x 4).
const SURFACE_STEP: u64 = 0x800_0000;
const PAGE: u64 = 4096;
/// Um quadro a 30 fps (ADR 0074, item 9; o perfil Lite).
const FRAME_NS: u64 = 33_333_333;
/// Quanto esperar o `devmgr` partir o driver de vídeo.
const WAIT_NS: u64 = 8_000_000_000;
const TRY_NS: u64 = 50_000_000;
const CALL_NS: u64 = 200_000_000;
/// Bits sinalizados ao cliente depois de um quadro: buffer livre e próximo
/// quadro.
const SIGNALS: u64 = 0b11;
/// Serviço que pode usar as camadas `shell` e `overlay`.
const SHELL_SERVICE: &[u8] = b"cockpit";
/// Versão menor servida de `Surface@1`.
const MINOR: u16 = 1;
/// Corpo do maior pedido (`present`: 8 bytes mais 16 retângulos) com folga.
const BODY: usize = 256;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Os pixels de um cliente: o mapeamento só de leitura segura o objeto vivo.
struct Pixels(Mapping);

impl AsRef<[u8]> for Pixels {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

/// O `DisplayDevice` do driver visto como `gpu_hal::Device`.
struct Hal<'a> {
    cli: DisplayDeviceCliente,
    buf: &'a mut ipc::Buffer,
}

impl gpu_hal::Device for Hal<'_> {
    fn mode_count(&mut self) -> Result<u16, gpu_hal::Error> {
        match self.cli.mode_count(self.buf) {
            Ok(Ok(n)) => Ok(n),
            _ => Err(gpu_hal::Error::Io),
        }
    }

    fn mode(&mut self, index: u16) -> Result<gpu_hal::Mode, gpu_hal::Error> {
        match self.cli.mode(self.buf, index) {
            Ok(Ok(m)) => Ok(gpu_hal::Mode {
                id: m.id,
                width: m.width,
                height: m.height,
            }),
            Ok(Err(_)) => Err(gpu_hal::Error::BadMode),
            Err(_) => Err(gpu_hal::Error::Io),
        }
    }

    fn set_mode(&mut self, id: u16) -> Result<(), gpu_hal::Error> {
        match self.cli.set_mode(self.buf, id) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(gpu_hal::Error::BadMode),
            Err(_) => Err(gpu_hal::Error::Io),
        }
    }

    fn present(&mut self, r: gpu_hal::Rect) -> Result<(), gpu_hal::Error> {
        let f = |v: u32| u16::try_from(v).map_err(|_| gpu_hal::Error::BadRect);
        match self
            .cli
            .present(self.buf, f(r.x)?, f(r.y)?, f(r.w)?, f(r.h)?)
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(gpu_hal::Error::BadRect),
            Err(_) => Err(gpu_hal::Error::Io),
        }
    }

    // Troca de modo e perda não são tratadas na v1: o `virtio-gpu` tem um
    // modo só e `restart = "never"`; a perda aparece como erro no `present`.
    fn poll_event(&mut self) -> Option<gpu_hal::Event> {
        None
    }
}

/// O quadro do driver, mapeado, e o contrato dele.
struct Screen {
    cli: DisplayDeviceCliente,
    frame: Mapping,
    width: u32,
    height: u32,
}

/// Espera o driver de vídeo partir e mapeia o quadro dele.
fn attach(s: &mut Session) -> Option<Screen> {
    let iid = hash(b"optimus.display.DisplayDevice@1");
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    let ep = loop {
        let call_until = ostd::time::now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(iid, 0, call_until) {
            Ok(Ok(h)) => break h,
            Err(Error::TimedOut) | Ok(Err(_)) if ostd::time::now_ns() < until => {}
            _ => return None,
        }
        let next = ostd::time::now_ns().saturating_add(TRY_NS);
        while ostd::time::now_ns() < next {
            ostd::thread::yield_now();
        }
    };
    let cli = DisplayDeviceCliente::new(ep);
    let mode = cli.mode(&mut s.buffer, 0).ok()?.ok()?;
    let object = cli
        .create_buffer(&mut s.buffer, mode.width, mode.height)
        .ok()?
        .ok()?;
    let (width, height) = (u32::from(mode.width), u32::from(mode.height));
    let len = (u64::from(width) * u64::from(height) * 4).next_multiple_of(PAGE);
    let frame = Mapping::new(SELF, object, FB_VA, len, ostd::kabi::vm::WRITE).ok()?;
    let _ = ostd::cap::delete(object);
    Some(Screen {
        cli,
        frame,
        width,
        height,
    })
}

/// Compõe o que houver de dano e avisa os clientes. `false`: o vídeo morreu.
fn compose(
    screen: &mut Screen,
    comp: &mut Compositor<Pixels>,
    notify: &[Option<(u64, Handle)>; MAX_CLIENTS],
    buf: &mut ipc::Buffer,
) -> bool {
    let (width, height) = (screen.width, screen.height);
    let Some(Ok(frame)) = screen
        .frame
        .bytes_mut()
        .map(|p| gpu_hal::Buffer::new(p, width, height, width * 4))
    else {
        return false;
    };
    let cli = DisplayDeviceCliente::new(screen.cli.ep);
    let mut queue = gpu_hal::Queue::new(Hal { cli, buf }, frame);
    let Ok(signals) = comp.compose(&mut queue) else {
        return false;
    };
    for owner in signals.owners() {
        if let Some((_, ntfy)) = notify.iter().flatten().find(|(b, _)| b == owner) {
            let _ = ostd::cap::ntfy_signal(*ntfy, SIGNALS);
        }
    }
    true
}

/// O estado visto pelos métodos do contrato durante um pedido.
struct Server<'a> {
    session: &'a mut Session,
    comp: &'a mut Compositor<Pixels>,
    notify: &'a mut [Option<(u64, Handle)>; MAX_CLIENTS],
    input: &'a mut Inputs,
    output: Output,
    /// Há dispositivo de vídeo? Sem ele, `Io`.
    video: bool,
    /// Capability recebida que o serviço guarda; as outras são apagadas.
    kept: u64,
}

fn wire(e: compositor::Error) -> SurfaceError {
    match e {
        compositor::Error::BadBuffer => SurfaceError::BadBuffer,
        compositor::Error::BadSurface => SurfaceError::BadSurface,
        compositor::Error::Limit => SurfaceError::Limit,
    }
}

fn handle(raw: u64) -> Handle {
    Handle::from_raw(u32::try_from(raw).unwrap_or(0))
}

impl Server<'_> {
    /// As camadas do `cockpit` são só do serviço com esse nome no manifesto.
    fn is_shell(&mut self, badge: u64) -> bool {
        let mut name = [0u8; 64];
        let id = (badge & 0xFFFF_FFFF) as u32;
        matches!(self.session.name_of(id, &mut name), Ok(n) if &name[..n] == SHELL_SERVICE)
    }
}

#[allow(clippy::similar_names, reason = "os 16 campos de dano do contrato")]
impl Surface for Server<'_> {
    fn output(&mut self, _ctx: &Contexto) -> Result<Output, SurfaceError> {
        self.video.then_some(self.output).ok_or(SurfaceError::Io)
    }

    fn set_notify(&mut self, ctx: &Contexto, notify: u64) -> Result<(), SurfaceError> {
        let slot = self
            .notify
            .iter()
            .position(|n| n.is_some_and(|(b, _)| b == ctx.badge))
            .or_else(|| self.notify.iter().position(Option::is_none))
            .ok_or(SurfaceError::Limit)?;
        if let Some((_, old)) = self.notify[slot].replace((ctx.badge, handle(notify))) {
            let _ = ostd::cap::delete(old);
        }
        self.kept = notify;
        Ok(())
    }

    fn create_surface(
        &mut self,
        ctx: &Contexto,
        buffer: u64,
        width: u16,
        height: u16,
        stride: u32,
        role: Role,
    ) -> Result<u32, SurfaceError> {
        let role = match role {
            Role::App => compositor::Role::App,
            _ if !self.is_shell(ctx.badge) => return Err(SurfaceError::Denied),
            Role::Shell => compositor::Role::Shell,
            _ => compositor::Role::Overlay,
        };
        if !self.video {
            return Err(SurfaceError::Io);
        }
        let spec = Spec {
            role,
            width: u32::from(width),
            height: u32::from(height),
            stride,
        };
        let slot = self.comp.reserve(ctx.badge, &spec).map_err(wire)?;
        // Mapear mais que o objeto do cliente falha aqui: o `displayd` nunca
        // lê fora dele.
        let len = (u64::from(stride) * u64::from(height)).next_multiple_of(PAGE);
        let va = SURFACE_VA + slot as u64 * SURFACE_STEP;
        let pixels =
            Mapping::new(SELF, handle(buffer), va, len, 0).map_err(|_| SurfaceError::BadBuffer)?;
        Ok(self.comp.insert(slot, ctx.badge, spec, Pixels(pixels)))
    }

    fn present(
        &mut self,
        ctx: &Contexto,
        surface: u32,
        count: u8,
        r0: u64,
        r1: u64,
        r2: u64,
        r3: u64,
        r4: u64,
        r5: u64,
        r6: u64,
        r7: u64,
        r8: u64,
        r9: u64,
        r10: u64,
        r11: u64,
        r12: u64,
        r13: u64,
        r14: u64,
        r15: u64,
    ) -> Result<(), SurfaceError> {
        let packed = [
            r0, r1, r2, r3, r4, r5, r6, r7, r8, r9, r10, r11, r12, r13, r14, r15,
        ];
        let count = usize::from(count);
        if count > MAX_DAMAGE {
            return Err(SurfaceError::Limit);
        }
        let mut rects = [gpu_hal::Rect::new(0, 0, 0, 0); MAX_DAMAGE];
        for (r, p) in rects.iter_mut().zip(packed) {
            let part = |shift: u32| u32::from((p >> shift) as u16);
            *r = gpu_hal::Rect::new(part(0), part(16), part(32), part(48));
        }
        self.comp
            .present(ctx.badge, surface, &rects[..count])
            .map_err(wire)
    }

    fn destroy_surface(&mut self, ctx: &Contexto, surface: u32) -> Result<(), SurfaceError> {
        self.comp.destroy(ctx.badge, surface).map_err(wire)
    }

    fn attach_input(&mut self, ctx: &Contexto, ring: u64, signal: u64) -> Result<(), SurfaceError> {
        if !self.video {
            return Err(SurfaceError::Io);
        }
        if !self
            .input
            .attach(self.session, ctx.badge, handle(ring), handle(signal))
        {
            return Err(SurfaceError::BadBuffer);
        }
        self.kept = signal;
        Ok(())
    }

    fn focus(&mut self, ctx: &Contexto, role: Role) -> Result<(), SurfaceError> {
        if !self.is_shell(ctx.badge) {
            return Err(SurfaceError::Denied);
        }
        let role = match role {
            Role::Shell => compositor::Role::Shell,
            Role::App => compositor::Role::App,
            _ => compositor::Role::Overlay,
        };
        if self.input.router.focus_role(self.comp, role) {
            Ok(())
        } else {
            Err(SurfaceError::BadSurface)
        }
    }
}

/// Um pedido copiado para fora do buffer de IPC, que as chamadas feitas para
/// atendê-lo sobrescrevem.
struct Request {
    label: u64,
    badge: u64,
    body: [u8; BODY],
    len: Option<usize>,
    caps: [u64; 4],
    ncaps: usize,
}

fn take(buf: &mut ipc::Buffer, rec: &ipc::Received) -> Request {
    let mut caps = [0u64; 4];
    let ncaps = usize::from(rec.msg.info.caps).min(caps.len());
    for (dst, src) in caps.iter_mut().zip(buf.get().caps.iter()).take(ncaps) {
        *dst = u64::from(*src);
    }
    let mut body = [0u8; BODY];
    let len = ipc::copia(buf, &rec.msg, &mut body).ok();
    Request {
        label: rec.msg.label,
        badge: rec.badge,
        body,
        len,
        caps,
        ncaps,
    }
}

/// Os clientes mortos (mesmo serviço, geração antiga) perdem as superfícies
/// e a `Notification`.
fn reap(
    badge: u64,
    comp: &mut Compositor<Pixels>,
    notify: &mut [Option<(u64, Handle)>; MAX_CLIENTS],
) {
    let gone = comp.reap(badge);
    for slot in notify {
        if let Some((b, ntfy)) = *slot
            && b != badge
            && b & 0xFFFF_FFFF == badge & 0xFFFF_FFFF
        {
            let _ = ostd::cap::delete(ntfy);
            *slot = None;
        }
    }
    if gone > 0 {
        ostd::debug::print_fmt(format_args!(
            "displayd: cliente reiniciado; {gone} superfície(s) antiga(s) liberada(s)"
        ));
    }
}

fn serve(s: &mut Session, ep: Handle, quota: Handle) -> Result<(), Error> {
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
    // O primeiro pedido liga o vídeo.
    let first = loop {
        match ipc::recv(ep, reply, 0) {
            Err(Error::TimedOut | Error::PeerClosed) => {}
            r => break r?,
        }
    };
    let mut pending = Some(take(&mut s.buffer, &first));
    let mut screen = attach(s);
    if screen.is_none() {
        ostd::debug::print("displayd: sem dispositivo de vídeo");
    }
    let (width, height) = screen.as_ref().map_or((0, 0), |s| (s.width, s.height));
    let mut comp = Compositor::<Pixels>::new(width, height);
    let mut notify: [Option<(u64, Handle)>; MAX_CLIENTS] = [None; MAX_CLIENTS];
    let mut input = Inputs::new(width, height);
    let mut next_frame = 0u64;
    loop {
        if let Some(req) = pending.take() {
            reap(req.badge, &mut comp, &mut notify);
            input.reap(req.badge);
            let mut server = Server {
                session: &mut *s,
                comp: &mut comp,
                notify: &mut notify,
                input: &mut input,
                output: Output {
                    width: width as u16,
                    height: height as u16,
                    top: STRIP_HEIGHT as u16,
                },
                video: screen.is_some(),
                kept: 0,
            };
            let mut out = [0u8; 64];
            let done = match req.len {
                Some(n) => surface_servidor::despacha_surface(
                    &mut server,
                    MINOR,
                    &surface_servidor::Entrada {
                        rotulo: req.label,
                        badge: req.badge,
                        corpo: &req.body[..n],
                        caps: &req.caps[..req.ncaps],
                    },
                    &mut out,
                    &mut [],
                ),
                _ => None,
            };
            let kept = server.kept;
            for &c in req.caps[..req.ncaps].iter().filter(|&&c| c != kept) {
                let _ = ostd::cap::delete(handle(c));
            }
            let answer = match done {
                Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &out[..d.corpo])?,
                None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
            };
            let _ = ipc::send(reply, &answer, 0);
        }
        if input.active() {
            input.pump(s, &comp);
        }
        let waiting = screen.is_some() && comp.pending();
        if waiting && ostd::time::now_ns() >= next_frame {
            let ok = screen
                .as_mut()
                .is_some_and(|sc| compose(sc, &mut comp, &notify, &mut s.buffer));
            if !ok {
                ostd::debug::print("displayd: falhou: o dispositivo de vídeo sumiu");
                screen = None;
            }
            next_frame = ostd::time::now_ns().saturating_add(FRAME_NS);
            continue;
        }
        let mut deadline = if waiting { next_frame } else { 0 };
        if input.active() {
            let poll = ostd::time::now_ns().saturating_add(entrada_io::POLL_NS);
            deadline = if waiting { deadline.min(poll) } else { poll };
        }
        match ipc::recv(ep, reply, deadline) {
            Ok(rec) => pending = Some(take(&mut s.buffer, &rec)),
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(e) => return Err(e),
        }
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
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let Some(ep) = s.boot.provided(ID_SURFACE).map(Handle::from_raw) else {
        ostd::debug::print("displayd: falhou: descritor sem o endpoint do Surface");
        ostd::thread::exit()
    };
    if s.ready().is_ok()
        && let Err(e) = serve(&mut s, ep, quota)
    {
        ostd::debug::print_fmt(format_args!("displayd: encerrado ({e:?})"));
    }
    ostd::thread::exit()
}
