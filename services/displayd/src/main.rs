//! `displayd` (T-713; ADR 0074): o compositor. É o cliente do `DisplayDevice`
//! e serve `optimus.display.Surface@1`: cada cliente entrega o `MemoryObject`
//! da superfície (só `MAP|READ`), e o `displayd` compõe as camadas abaixo da
//! Faixa de Confiança pelo `gpu-hal`, a 30 quadros por segundo e só onde há
//! dano. A composição está em `displayd::compositor`; aqui ficam o IPC, os
//! mapeamentos e o dispositivo. Os pedidos à Faixa de Confiança chegam por
//! `optimus.display.Trusted@1` (T-714), em [`trusted_io`] e `displayd::faixa`.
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
mod trusted_io;
mod trusted_servidor;

use display_cliente::DisplayDeviceCliente;
use displayd::compositor::{self, Compositor, MAX_CLIENTS, MAX_DAMAGE, STRIP_HEIGHT, Spec};
use displayd::faixa::Strip;
use entrada_io::Inputs;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};
use surface_servidor::{Contexto, ID_SURFACE, Output, Role, Surface, SurfaceError};
use trusted_servidor::ID_TRUSTED;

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
/// Modos lidos do driver.
const MAX_MODES: usize = 8;
/// Bits sinalizados ao cliente depois de um quadro: buffer livre e próximo
/// quadro.
const SIGNALS: u64 = 0b11;
/// Bit sinalizado ao pedinte da faixa quando há resposta para ler.
const ANSWERED: u64 = 1;
/// Serviço que pode usar as camadas `shell` e `overlay`.
const SHELL_SERVICE: &[u8] = b"cockpit";
/// Versão menor servida de `Surface@1`.
const MINOR: u16 = 1;
/// A versão menor do `Surface` (1.2: `capturing`).
const SURFACE_MINOR: u16 = 2;
/// Corpo do maior pedido (`confirm`: o resumo de 640 bytes) com folga.
const BODY: usize = 704;
/// Corpo da maior resposta (`password`).
const ANSWER: usize = 72;
const MINUTE_NS: i64 = 60_000_000_000;

/// A `Notification` de cada cliente, pelo badge.
type Notify = [Option<(u64, Handle)>; MAX_CLIENTS];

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

    // Troca de modo e perda não são tratadas na v1: só o `displayd` troca o
    // modo, ao ligar o vídeo, e o `virtio-gpu` tem `restart = "never"`; a
    // perda aparece como erro no `present`.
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

/// Escolhe o modo pelo perfil (`displayd::modo`) e o põe na tela.
fn set_mode(cli: &DisplayDeviceCliente, buf: &mut ipc::Buffer) -> Option<gpu_hal::Mode> {
    let count = usize::from(cli.mode_count(buf).ok()?.ok()?).min(MAX_MODES);
    let mut modes = [gpu_hal::Mode {
        id: 0,
        width: 0,
        height: 0,
    }; MAX_MODES];
    for (index, m) in (0..).zip(&mut modes[..count]) {
        let mode = cli.mode(buf, index).ok()?.ok()?;
        *m = gpu_hal::Mode {
            id: mode.id,
            width: mode.width,
            height: mode.height,
        };
    }
    let cpus = ostd::thread::cpus().map_or(1, |(online, _)| online);
    let mode = displayd::modo::choose(&modes[..count], cpus)?;
    cli.set_mode(buf, mode.id).ok()?.ok()?;
    ostd::debug::print_fmt(format_args!(
        "displayd: modo {}x{}",
        mode.width, mode.height
    ));
    Some(mode)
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
        // Dorme em vez de ceder a CPU: numa máquina sem vídeo a espera dura
        // o prazo todo, e nesta prioridade deixaria os outros sem rodar.
        ostd::time::sleep(ostd::time::Duration::from_nanos(TRY_NS));
    };
    let cli = DisplayDeviceCliente::new(ep);
    let mode = set_mode(&cli, &mut s.buffer)?;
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
    strip: &mut Strip,
    notify: &Notify,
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
    let Ok(signals) = comp.compose(&mut queue, strip) else {
        return false;
    };
    strip.shown(ostd::time::now_ns());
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
    notify: &'a mut Notify,
    input: &'a mut Inputs,
    output: Output,
    /// Há dispositivo de vídeo? Sem ele, `Io`.
    video: bool,
    /// Há pedido aberto na Faixa?
    capturing: bool,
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

/// Guarda a `Notification` de `badge` no lugar da anterior dele; `false` sem
/// vaga.
fn register(notify: &mut Notify, badge: u64, ntfy: u64) -> bool {
    let slot = notify
        .iter()
        .position(|n| n.is_some_and(|(b, _)| b == badge))
        .or_else(|| notify.iter().position(Option::is_none));
    let Some(slot) = slot else { return false };
    if let Some((_, old)) = notify[slot].replace((badge, handle(ntfy))) {
        let _ = ostd::cap::delete(old);
    }
    true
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
        if !register(self.notify, ctx.badge, notify) {
            return Err(SurfaceError::Limit);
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

    fn capturing(&mut self, ctx: &Contexto) -> Result<bool, SurfaceError> {
        if !self.is_shell(ctx.badge) {
            return Err(SurfaceError::Denied);
        }
        Ok(self.capturing)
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

/// As `Notification`s das gerações antigas do serviço de `badge` (um cliente
/// morto) saem.
fn reap_notify(badge: u64, notify: &mut Notify) {
    for slot in notify {
        if let Some((b, ntfy)) = *slot
            && b != badge
            && b & 0xFFFF_FFFF == badge & 0xFFFF_FFFF
        {
            let _ = ostd::cap::delete(ntfy);
            *slot = None;
        }
    }
}

/// Os contratos que o `displayd` serve, cada um no seu endpoint.
#[derive(Clone, Copy)]
enum Contract {
    Surface,
    Trusted,
}

/// O próximo pedido, ou `None` no prazo `deadline` (0 é sem prazo). Uma thread
/// espera num endpoint só: o laço bloqueia no `Surface` até um quadro por vez
/// (o modelo da ADR 0060) e sonda o `Trusted` antes, para um cliente que não
/// para de chamar não atrasar um pedido à faixa.
fn next(
    surface: Handle,
    trusted: Handle,
    reply: Handle,
    deadline: u64,
    buf: &mut ipc::Buffer,
) -> Result<Option<(Contract, Request)>, Error> {
    loop {
        // Prazo vencido: só pega o que já está na fila.
        match ipc::recv(trusted, reply, 1) {
            Ok(rec) => return Ok(Some((Contract::Trusted, take(buf, &rec)))),
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(e) => return Err(e),
        }
        let now = ostd::time::now_ns();
        if deadline != 0 && now >= deadline {
            return Ok(None);
        }
        let until = now.saturating_add(FRAME_NS);
        let until = if deadline == 0 {
            until
        } else {
            until.min(deadline)
        };
        match ipc::recv(surface, reply, until) {
            Ok(rec) => return Ok(Some((Contract::Surface, take(buf, &rec)))),
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(e) => return Err(e),
        }
    }
}

/// O serviço em funcionamento.
struct State {
    screen: Option<Screen>,
    comp: Compositor<Pixels>,
    strip: Strip,
    /// `Notification`s dos clientes de superfície e dos pedintes da faixa.
    clients: Notify,
    askers: Notify,
    input: Inputs,
}

impl State {
    /// O vídeo morreu: ninguém vê a faixa, então os pedidos em aberto valem
    /// como recusados (`BadRequest` ao ler) e os novos dão `NoDisplay`.
    fn lose_screen(&mut self) {
        self.screen = None;
        self.strip = Strip::new(0, 0);
        for (_, ntfy) in self.askers.iter().flatten() {
            let _ = ostd::cap::ntfy_signal(*ntfy, ANSWERED);
        }
    }

    /// Atende um pedido e responde.
    fn answer(
        &mut self,
        s: &mut Session,
        reply: Handle,
        contract: Contract,
        req: &Request,
    ) -> Result<(), Error> {
        let mut out = [0u8; ANSWER];
        let body = req.len.map(|n| &req.body[..n]);
        let caps = &req.caps[..req.ncaps];
        let (done, kept) = match contract {
            Contract::Surface => {
                reap_notify(req.badge, &mut self.clients);
                self.input.reap(req.badge);
                let gone = self.comp.reap(req.badge);
                if gone > 0 {
                    ostd::debug::print_fmt(format_args!(
                        "displayd: cliente reiniciado; {gone} superfície(s) antiga(s) liberada(s)"
                    ));
                }
                let (width, height) = self.screen.as_ref().map_or((0, 0), |s| (s.width, s.height));
                let mut server = Server {
                    session: &mut *s,
                    comp: &mut self.comp,
                    notify: &mut self.clients,
                    input: &mut self.input,
                    output: Output {
                        width: width as u16,
                        height: height as u16,
                        top: STRIP_HEIGHT as u16,
                    },
                    video: self.screen.is_some(),
                    capturing: self.strip.capturing(),
                    kept: 0,
                };
                let done = body.and_then(|corpo| {
                    let call = surface_servidor::Entrada {
                        rotulo: req.label,
                        badge: req.badge,
                        corpo,
                        caps,
                    };
                    surface_servidor::despacha_surface(
                        &mut server,
                        SURFACE_MINOR,
                        &call,
                        &mut out,
                        &mut [],
                    )
                    .map(|d| (d.rotulo, d.corpo))
                });
                (done, server.kept)
            }
            Contract::Trusted => {
                reap_notify(req.badge, &mut self.askers);
                self.strip.reap(req.badge);
                let mut server = trusted_io::Server {
                    session: &mut *s,
                    strip: &mut self.strip,
                    notify: &mut self.askers,
                    kept: 0,
                    secret: None,
                };
                let done = body.and_then(|corpo| {
                    let call = trusted_servidor::Entrada {
                        rotulo: req.label,
                        badge: req.badge,
                        corpo,
                        caps,
                    };
                    trusted_servidor::despacha_trusted(&mut server, MINOR, &call, &mut out, &mut [])
                        .map(|d| (d.rotulo, d.corpo))
                });
                (done, server.kept)
            }
        };
        for &c in caps.iter().filter(|&&c| c != kept) {
            let _ = ostd::cap::delete(handle(c));
        }
        let answer = match done {
            Some((label, len)) => ipc::monta(&mut s.buffer, label, &out[..len])?,
            None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
        };
        let _ = ipc::send(reply, &answer, 0);
        if matches!(contract, Contract::Trusted) {
            // A resposta pode ter levado uma senha.
            out.fill(0);
            core::hint::black_box(&mut out);
            let _ = ipc::monta(&mut s.buffer, 0, &out);
        }
        Ok(())
    }
}

/// O minuto do dia, em UTC, pela hora lida no boot.
fn minute(boot: Option<(i64, u64)>, now: u64) -> Option<u16> {
    let (wall, at) = boot?;
    let wall = wall.checked_add(i64::try_from(now.checked_sub(at)?).ok()?)?;
    u16::try_from(wall.div_euclid(MINUTE_NS).rem_euclid(24 * 60)).ok()
}

fn serve(s: &mut Session, surface: Handle, trusted: Handle, quota: Handle) -> Result<(), Error> {
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
    // O primeiro pedido liga o vídeo.
    let mut pending = next(surface, trusted, reply, 0, &mut s.buffer)?;
    let screen = attach(s);
    if screen.is_none() {
        ostd::debug::print("displayd: sem dispositivo de vídeo");
    }
    let (width, height) = screen.as_ref().map_or((0, 0), |s| (s.width, s.height));
    let mut st = State {
        screen,
        comp: Compositor::new(width, height),
        strip: Strip::new(width, height),
        clients: [None; MAX_CLIENTS],
        askers: [None; MAX_CLIENTS],
        input: Inputs::new(width, height),
    };
    let boot = ostd::time::boot_wall().ok().flatten();
    let mut next_frame = 0u64;
    let mut segmentos = 0;
    loop {
        if let Some((contract, req)) = pending.take() {
            st.answer(s, reply, contract, &req)?;
        }
        if st.input.active(&st.strip) {
            st.input.pump(s, &st.comp, &mut st.strip, &st.askers);
        }
        // Sem ninguém que receba, o ponteiro não é lido: o cursor some.
        let pointed = st.input.active(&st.strip);
        st.comp
            .set_cursor(st.input.router.cursor().filter(|_| pointed));
        let now = ostd::time::now_ns();
        st.strip.set_minute(minute(boot, now));
        let waiting = st.screen.is_some() && (st.comp.pending() || st.strip.changed());
        if waiting && now >= next_frame {
            // O próximo quadro conta do começo deste: contado do fim, o tempo
            // de compor se somaria ao período e os 30 Hz não fechariam.
            next_frame = now.saturating_add(FRAME_NS);
            let ok = st.screen.as_mut().is_some_and(|sc| {
                compose(sc, &mut st.comp, &mut st.strip, &st.clients, &mut s.buffer)
            });
            if !ok {
                ostd::debug::print("displayd: falhou: o dispositivo de vídeo sumiu");
                st.lose_screen();
            }
            // Heap para o `cargo xtask bench-cockpit` (T-743).
            let agora = ostd::alloc::mapped_segments();
            if agora != segmentos {
                segmentos = agora;
                ostd::debug::print_fmt(format_args!("displayd: heap {agora}"));
            }
            continue;
        }
        // Sem dano, acorda para a hora da faixa.
        let mut deadline = if waiting {
            next_frame
        } else {
            now.saturating_add(MINUTE_NS as u64 / 60)
        };
        if st.input.active(&st.strip) {
            deadline = deadline.min(now.saturating_add(entrada_io::POLL_NS));
        }
        pending = next(surface, trusted, reply, deadline, &mut s.buffer)?;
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
    let provided = |id| s.boot.provided(id).map(Handle::from_raw);
    let (Some(surface), Some(trusted)) = (provided(ID_SURFACE), provided(ID_TRUSTED)) else {
        ostd::debug::print("displayd: falhou: descritor sem os endpoints");
        ostd::thread::exit()
    };
    if s.ready().is_ok()
        && let Err(e) = serve(&mut s, surface, trusted, quota)
    {
        ostd::debug::print_fmt(format_args!("displayd: encerrado ({e:?})"));
    }
    ostd::thread::exit()
}
