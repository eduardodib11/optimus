//! `virtio-gpu` (T-416; ADR 0042, 0046 e 0047): driver de vídeo virtio 2D em
//! processo de usuário. Pergunta o tamanho da tela (`GET_DISPLAY_INFO`) e
//! oferece os tamanhos que cabem nela, do maior ao menor (T-872; ADR 0091).
//! Cria a memória de apoio do maior (uma página por entrada, que serve com e
//! sem IOMMU), pinta de cor sólida e a põe no scanout 0 com um recurso 2D
//! `XRGB8888`, `SET_SCANOUT`, `TRANSFER_TO_HOST_2D` e `RESOURCE_FLUSH`. Depois
//! serve o `DisplayDevice` gerado do `idl/optimus/display.oidl` (T-514): modos,
//! troca de modo (um recurso por tamanho, todos sobre a mesma memória),
//! `create_buffer`, eventos e apresentação de um retângulo.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(clippy::cast_possible_truncation)]

use core::cell::RefCell;

use ostd::ipc;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};
use vdrv::{Dma, Irq, Regs};
use virtio_core::{F_ACCESS_PLATFORM, Mmio, Queue, Seg, Transport};

mod display_servidor;

use display_servidor::{
    Contexto, DisplayDevice, DisplayError, DisplayEvent, ID_DISPLAYDEVICE, Mode,
};

ostd::entry!(main);

const KIND_KERNEL: u8 = 5;
const CFG_VA: u64 = 0x20_0000_0000;
const BAR_VA: u64 = 0x20_0010_0000;
const QUEUE_VA: u64 = 0x20_0020_0000;
const CMD_VA: u64 = 0x20_0021_0000;
const ENTRIES_VA: u64 = 0x20_0022_0000;
const FB_VA: u64 = 0x20_0030_0000;
const QUEUE_IOVA: u64 = 0x10_0000;
const CMD_IOVA: u64 = 0x10_1000;
const ENTRIES_IOVA: u64 = 0x10_2000;
const FB_IOVA: u64 = ENTRIES_IOVA + MAX_ENTRY_PAGES as u64 * 4096;
/// Cabem o pedido, a resposta e as 8 páginas de entradas de um quadro de
/// 1920x1080.
const QUEUE_SIZE: usize = 16;
const WAIT_NS: u64 = 1_000_000_000;
/// Intervalo do laço de serviço (não há nada a fazer entre pedidos).
const POLL_NS: u64 = 100_000_000;
/// Offsets do pedido e da resposta na página de comandos.
const RESP_AT: usize = 512;
/// Bytes de uma entrada do `ATTACH_BACKING` (addr, len, padding). A lista
/// delas não cabe na página de comandos.
const ENTRY: usize = 16;
/// `B8G8R8X8_UNORM`: o `XRGB8888` do `DisplayDevice` (ADR 0047).
const FORMAT_XRGB8888: u32 = 2;
/// A cor sólida (R, G, B) que o aceite procura no quadro.
const COLOR: [u8; 3] = [0x20, 0x80, 0xe0];
/// Tipos de comando e as respostas de sucesso.
const CMD_GET_DISPLAY_INFO: u32 = 0x100;
const CMD_CREATE_2D: u32 = 0x101;
const CMD_UNREF: u32 = 0x102;
const CMD_SET_SCANOUT: u32 = 0x103;
const CMD_FLUSH: u32 = 0x104;
const CMD_TRANSFER: u32 = 0x105;
const CMD_ATTACH: u32 = 0x106;
const RESP_OK_NODATA: u32 = 0x1100;
const RESP_OK_DISPLAY_INFO: u32 = 0x1101;
const HDR: usize = 24;
/// A resposta do `GET_DISPLAY_INFO`: 16 scanouts de 24 bytes.
const DISPLAY_INFO: usize = HDR + 16 * 24;

/// Páginas de um quadro de `width` x `height`.
const fn pages((width, height): (u16, u16)) -> usize {
    (width as u32 * height as u32 * 4).div_ceil(4096) as usize
}

/// Páginas da lista de entradas de um quadro.
const fn entry_pages(size: (u16, u16)) -> usize {
    (pages(size) * ENTRY).div_ceil(4096)
}

/// Páginas da lista de entradas do maior tamanho.
const MAX_ENTRY_PAGES: usize = entry_pages(gpu_hal::SIZES[0]);

struct Gpu<'a> {
    queue: Queue<Dma<'a>, QUEUE_SIZE>,
    notify: Regs<'a>,
    notify_at: usize,
    cmd: Mapping,
    cmd_iova: u64,
    irq: Irq,
    /// O `MemoryObject` do quadro e a `Notification` de eventos.
    fb_obj: Handle,
    ev_ntfy: Handle,
    /// Evento por entregar: 0 nenhum, 1 troca de modo, 2 perdido.
    ev_kind: u8,
    /// Os tamanhos que cabem na tela (o índice é o id do modo) e o que está
    /// no scanout.
    sizes: &'static [(u16, u16)],
    current: u16,
    /// Os modos cujo recurso 2D já existe.
    created: [bool; gpu_hal::SIZES.len()],
    /// Onde o dispositivo enxerga cada página da lista de entradas.
    entries_at: [u64; MAX_ENTRY_PAGES],
}

impl Gpu<'_> {
    /// Manda `body` (após o cabeçalho de 24 bytes) e confere `OK_NODATA`.
    fn command(&mut self, kind: u32, body: &[u8]) -> Result<(), &'static str> {
        self.command_with(kind, body, &[])
    }

    /// Como [`Self::command`], com `extra` (só leitura) depois do corpo.
    fn command_with(&mut self, kind: u32, body: &[u8], extra: &[Seg]) -> Result<(), &'static str> {
        self.exchange(kind, body, extra, HDR, RESP_OK_NODATA)
    }

    /// Manda o comando e confere que a resposta, de até `response_len` bytes,
    /// é do tipo `expect`.
    fn exchange(
        &mut self,
        kind: u32,
        body: &[u8],
        extra: &[Seg],
        response_len: usize,
        expect: u32,
    ) -> Result<(), &'static str> {
        let len = HDR + body.len();
        let buf = self.cmd.bytes_mut().ok_or("buffer só de leitura")?;
        buf[..len].fill(0);
        buf[..4].copy_from_slice(&kind.to_le_bytes());
        buf[HDR..len].copy_from_slice(body);
        buf[RESP_AT..RESP_AT + response_len].fill(0);
        let request = Seg {
            addr: self.cmd_iova,
            len: len as u32,
            write: false,
        };
        let response = Seg {
            addr: self.cmd_iova + RESP_AT as u64,
            len: response_len as u32,
            write: true,
        };
        let mut segs = [response; QUEUE_SIZE];
        let count = extra.len() + 2;
        let chain = segs.get_mut(..count).ok_or("cadeia longa demais")?;
        chain[0] = request;
        chain[1..count - 1].copy_from_slice(extra);
        self.queue.push(chain).map_err(|_| "push na fila")?;
        self.notify.write16(self.notify_at, 0);
        self.irq.wait(WAIT_NS)?;
        match self.queue.pop() {
            Ok(Some(_)) => {}
            Ok(None) => return Err("fila sem cadeia usada"),
            Err(_) => return Err("dispositivo devolveu cadeia inválida"),
        }
        let resp = self.word(RESP_AT);
        if resp == expect {
            Ok(())
        } else {
            self.event(2);
            ostd::debug::print_fmt(format_args!("virtio-gpu: comando {kind:#x}: {resp:#x}"));
            Err("o dispositivo recusou o comando")
        }
    }

    /// A palavra em `at` da página de comandos.
    fn word(&self, at: usize) -> u32 {
        let b = self.cmd.bytes();
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    /// O tamanho que a tela do scanout 0 pede; `(0, 0)` se ela não diz.
    fn display_size(&mut self) -> Result<(u32, u32), &'static str> {
        self.exchange(
            CMD_GET_DISPLAY_INFO,
            &[],
            &[],
            DISPLAY_INFO,
            RESP_OK_DISPLAY_INFO,
        )?;
        // Cada scanout: retângulo (x, y, largura, altura), ligado e flags.
        let at = RESP_AT + HDR;
        let enabled = self.word(at + 16) != 0;
        Ok(if enabled {
            (self.word(at + 8), self.word(at + 12))
        } else {
            (0, 0)
        })
    }

    /// Cria o recurso do modo `id` sobre o começo do quadro.
    fn create_resource(&mut self, id: u16) -> Result<(), &'static str> {
        let size = self.sizes[usize::from(id)];
        let (width, height) = (u32::from(size.0), u32::from(size.1));
        let resource = u32::from(id) + 1;
        // RESOURCE_CREATE_2D: `resource_id`, `format`, `width`, `height`.
        self.command(
            CMD_CREATE_2D,
            &le(&[resource, FORMAT_XRGB8888, width, height])[..16],
        )?;
        // ATTACH_BACKING: `resource_id`, `nr_entries` e, em descritores à
        // parte, as entradas (addr, len).
        let mut segs = [Seg {
            addr: 0,
            len: 0,
            write: false,
        }; MAX_ENTRY_PAGES];
        let mut left = pages(size) * ENTRY;
        let mut count = 0;
        for (seg, &addr) in segs.iter_mut().zip(&self.entries_at) {
            if left == 0 {
                break;
            }
            seg.addr = addr;
            seg.len = left.min(4096) as u32;
            left -= seg.len as usize;
            count += 1;
        }
        let attached = self.command_with(
            CMD_ATTACH,
            &le(&[resource, pages(size) as u32])[..8],
            &segs[..count],
        );
        if attached.is_err() {
            // Sem a memória o recurso não serve, e o próximo `set_mode` o
            // criaria de novo com o mesmo número.
            let _ = self.command(CMD_UNREF, &le(&[resource])[..8]);
        }
        attached
    }

    /// Põe o modo `id` no scanout 0 e manda o quadro ao dispositivo.
    fn scanout(&mut self, id: u16) -> Result<(), &'static str> {
        let index = usize::from(id);
        if !self.created[index] {
            self.create_resource(id)?;
            self.created[index] = true;
        }
        let (width, height) = (
            u32::from(self.sizes[index].0),
            u32::from(self.sizes[index].1),
        );
        let resource = u32::from(id) + 1;
        // SET_SCANOUT: retângulo, `scanout_id` 0 e o recurso.
        self.command(
            CMD_SET_SCANOUT,
            &le(&[0, 0, width, height, 0, resource])[..24],
        )?;
        self.current = id;
        self.transfer(0, 0, width, height)
    }

    /// `TRANSFER_TO_HOST_2D` e `RESOURCE_FLUSH` do retângulo no modo atual.
    fn transfer(&mut self, x: u32, y: u32, w: u32, h: u32) -> Result<(), &'static str> {
        let width = u32::from(self.sizes[usize::from(self.current)].0);
        let resource = u32::from(self.current) + 1;
        let offset = u64::from(y * width + x) * 4;
        self.command(
            CMD_TRANSFER,
            &le(&[x, y, w, h, offset as u32, (offset >> 32) as u32, resource])[..32],
        )?;
        self.command(CMD_FLUSH, &le(&[x, y, w, h, resource])[..24])
    }
}

impl Gpu<'_> {
    /// Guarda o evento (perda vale mais que troca de modo) e sinaliza.
    fn event(&mut self, kind: u8) {
        if kind > self.ev_kind {
            self.ev_kind = kind;
        }
        let _ = ostd::cap::ntfy_signal(self.ev_ntfy, 1);
    }
}

impl DisplayDevice for Gpu<'_> {
    fn mode_count(&mut self, _ctx: &Contexto) -> Result<u16, DisplayError> {
        Ok(self.sizes.len() as u16)
    }

    fn mode(&mut self, _ctx: &Contexto, index: u16) -> Result<Mode, DisplayError> {
        let &(width, height) = self
            .sizes
            .get(usize::from(index))
            .ok_or(DisplayError::BadMode)?;
        Ok(Mode {
            id: index,
            width,
            height,
        })
    }

    fn set_mode(&mut self, _ctx: &Contexto, id: u16) -> Result<(), DisplayError> {
        if usize::from(id) >= self.sizes.len() {
            return Err(DisplayError::BadMode);
        }
        self.scanout(id).map_err(|_| DisplayError::Io)?;
        self.event(1);
        Ok(())
    }

    fn create_buffer(
        &mut self,
        _ctx: &Contexto,
        width: u16,
        height: u16,
    ) -> Result<u64, DisplayError> {
        if (width, height) != self.sizes[usize::from(self.current)] {
            return Err(DisplayError::BadMode);
        }
        ostd::cap::mint(
            self.fb_obj,
            Rights::MAP | Rights::READ | Rights::WRITE,
            0,
            None,
        )
        .map(|c| u64::from(c.raw()))
        .map_err(|_| DisplayError::Io)
    }

    fn events(&mut self, _ctx: &Contexto) -> Result<u64, DisplayError> {
        ostd::cap::mint(self.ev_ntfy, Rights::WAIT, 0, None)
            .map(|c| u64::from(c.raw()))
            .map_err(|_| DisplayError::Io)
    }

    fn poll_event(&mut self, _ctx: &Contexto) -> Result<DisplayEvent, DisplayError> {
        let kind = core::mem::take(&mut self.ev_kind);
        Ok(DisplayEvent {
            kind,
            mode: self.current,
        })
    }

    fn present(
        &mut self,
        _ctx: &Contexto,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
    ) -> Result<(), DisplayError> {
        let (x, y, w, h) = (
            u32::from(x),
            u32::from(y),
            u32::from(width),
            u32::from(height),
        );
        let (width, height) = self.sizes[usize::from(self.current)];
        if w == 0 || h == 0 || x + w > u32::from(width) || y + h > u32::from(height) {
            return Err(DisplayError::BadRect);
        }
        self.transfer(x, y, w, h).map_err(|_| DisplayError::Io)
    }
}

/// Atende o contrato `DisplayDevice` em `ep` até o endpoint ser revogado.
fn serve(ep: Handle, quota: Handle, buf: &mut ipc::Buffer, gpu: &mut Gpu<'_>) -> Error {
    let gpu = RefCell::new(gpu);
    vdrv::serve::serve(
        ep,
        quota,
        buf,
        POLL_NS,
        &mut || {},
        &mut |req, saida, caps_out| {
            let entrada = display_servidor::Entrada {
                rotulo: req.rotulo,
                badge: req.badge,
                corpo: req.corpo,
                caps: req.caps,
            };
            let d = display_servidor::despacha_display_device(
                &mut **gpu.borrow_mut(),
                0,
                &entrada,
                saida,
                caps_out,
            )?;
            Some(vdrv::serve::Resp {
                rotulo: d.rotulo,
                corpo: d.corpo,
                caps: d.caps,
            })
        },
    )
}

fn le(fields: &[u32]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, f) in fields.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&f.to_le_bytes());
    }
    out
}

/// O quadro: um `MemoryObject` só, do maior tamanho (o `displayd` o mapeia
/// por `create_buffer`), pintado de `COLOR`. O dispositivo o enxerga uma
/// página por entrada, escrita em `entries` no formato do `ATTACH_BACKING`.
fn make_frame(
    quota: Handle,
    domain: Handle,
    entries: &mut Mapping,
    frame_pages: usize,
) -> Result<(Handle, Mapping), &'static str> {
    let bytes = frame_pages as u64 * 4096;
    let fb_obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes)
        .map_err(|_| "memória do quadro")?;
    let mut fb_map = Mapping::new(SELF, fb_obj, FB_VA, bytes, ostd::kabi::vm::WRITE)
        .map_err(|_| "mapear o quadro")?;
    for px in fb_map
        .bytes_mut()
        .ok_or("quadro só de leitura")?
        .chunks_exact_mut(4)
    {
        px.copy_from_slice(&[COLOR[2], COLOR[1], COLOR[0], 0xff]);
    }
    let list = entries.bytes_mut().ok_or("entradas só de leitura")?;
    for (i, e) in list.chunks_exact_mut(ENTRY).take(frame_pages).enumerate() {
        let off = i as u64 * 4096;
        let at = ostd::dev::dma_map(domain, fb_obj, FB_IOVA + off, off, 4096, false)
            .map_err(|_| "dma_map do quadro")?;
        e.fill(0);
        e[..8].copy_from_slice(&at.to_le_bytes());
        e[8..12].copy_from_slice(&4096u32.to_le_bytes());
    }
    Ok((fb_obj, fb_map))
}

fn run(s: &mut Session, quota: Handle) -> Result<(), &'static str> {
    let (Some(irq), Some(domain)) = (vdrv::resource(s, b"irq0"), vdrv::resource(s, b"dma")) else {
        return Err("faltou irq0 ou dma");
    };
    let caps = vdrv::read_caps(s, CFG_VA)?;
    let bar_map = vdrv::map_bar(s, BAR_VA, &[caps.common, caps.notify, caps.isr])?;
    let mem = |size: u64| ostd::cap::create(quota, ObjectType::MemoryObject, size);
    let queue_obj = mem(4096).map_err(|_| "página da fila")?;
    let cmd_obj = mem(4096).map_err(|_| "página de comandos")?;
    let map = |obj, va| {
        Mapping::new(SELF, obj, va, 4096, ostd::kabi::vm::WRITE).map_err(|_| "mapear memória")
    };
    let queue_map = RefCell::new(map(queue_obj, QUEUE_VA)?);
    let cmd = map(cmd_obj, CMD_VA)?;
    let dma = |obj, iova, dev_writes| {
        ostd::dev::dma_map(domain, obj, iova, 0, 4096, dev_writes).map_err(|_| "dma_map")
    };
    let queue_at = dma(queue_obj, QUEUE_IOVA, true)?;
    let cmd_at = dma(cmd_obj, CMD_IOVA, true)?;
    let ev_ntfy = ostd::cap::create(quota, ObjectType::Notification, 0)
        .map_err(|_| "notificação de eventos")?;
    // Com IOMMU o `dma_map` devolve a IOVA; o dispositivo precisa de
    // `ACCESS_PLATFORM` para endereçar por ela.
    let required = if queue_at == QUEUE_IOVA {
        F_ACCESS_PLATFORM
    } else {
        0
    };
    let mut transport = Transport::new(Regs::new(&bar_map, caps.common.offset as usize));
    transport
        .negotiate(F_ACCESS_PLATFORM, required)
        .map_err(|_| "negociar as features")?;
    let (queue, notify_off) = transport
        .setup_queue::<_, QUEUE_SIZE>(0, Dma::new(&queue_map, queue_at), 0)
        .map_err(|_| "montar a fila de controle")?;
    let irq = Irq::new(quota, irq)?;
    transport.driver_ok();
    let notify_at =
        caps.notify.offset as usize + usize::from(notify_off) * caps.notify_multiplier as usize;
    let mut gpu = Gpu {
        queue,
        notify: Regs::new(&bar_map, 0),
        notify_at,
        cmd,
        cmd_iova: cmd_at,
        irq,
        ev_ntfy,
        ev_kind: 0,
        fb_obj: Handle::from_raw(0),
        sizes: &[],
        current: 0,
        created: [false; gpu_hal::SIZES.len()],
        entries_at: [0; MAX_ENTRY_PAGES],
    };
    ostd::debug::print("virtio-gpu: fila de controle pronta");
    let (width, height) = gpu.display_size()?;
    gpu.sizes = gpu_hal::fitting_sizes(width, height);
    let largest = gpu.sizes[0];
    let entries_bytes = entry_pages(largest) as u64 * 4096;
    let entries_obj = mem(entries_bytes).map_err(|_| "páginas das entradas do quadro")?;
    let mut entries = Mapping::new(
        SELF,
        entries_obj,
        ENTRIES_VA,
        entries_bytes,
        ostd::kabi::vm::WRITE,
    )
    .map_err(|_| "mapear as entradas")?;
    for (i, at) in gpu.entries_at[..entry_pages(largest)]
        .iter_mut()
        .enumerate()
    {
        let off = i as u64 * 4096;
        *at = ostd::dev::dma_map(domain, entries_obj, ENTRIES_IOVA + off, off, 4096, false)
            .map_err(|_| "dma_map das entradas")?;
    }
    let (fb_obj, _fb_map) = make_frame(quota, domain, &mut entries, pages(largest))?;
    gpu.fb_obj = fb_obj;
    ostd::debug::print_fmt(format_args!(
        "virtio-gpu: tela {width}x{height}, modo {}x{}",
        largest.0, largest.1
    ));
    gpu.scanout(0)?;
    ostd::debug::print("virtio-gpu: quadro de cor sólida enviado");
    let ep = s
        .boot
        .provided(ID_DISPLAYDEVICE)
        .map(Handle::from_raw)
        .ok_or("descritor sem o endpoint do DisplayDevice")?;
    let e = serve(ep, quota, &mut s.buffer, &mut gpu);
    ostd::debug::print_fmt(format_args!("virtio-gpu: encerrado ({e:?})"));
    Ok(())
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == vdrv::hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let _ = s.ready();
    if let Err(e) = run(&mut s, quota) {
        ostd::debug::print_fmt(format_args!("virtio-gpu: falhou: {e}"));
    }
    ostd::thread::exit()
}
