//! `drvcli` (T-514; ADR 0046, item 5): o cliente de teste dos contratos OIDL
//! dos drivers virtio. Sobe no boot, espera o `devmgr` partir cada driver,
//! conecta ao endpoint dele pelo `svcmgr` (`connect`) e faz uma chamada pelo
//! cliente gerado do `.oidl`. Cada contrato que responde vira uma linha
//! `drvcli: <contrato> ok`, que o `cargo xtask test` confere.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(clippy::cast_possible_truncation)]

use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

mod caos_step;
mod console_cliente;
mod crash_step;
mod display_cliente;
mod entropy_cliente;
mod input_cliente;
mod keyd_cliente;
mod optfs_step;
mod persist_step;
mod socket_cliente;
mod storage_cliente;

use console_cliente::ConsoleCliente;
use display_cliente::DisplayDeviceCliente;
use entropy_cliente::EntropySourceCliente;
use input_cliente::InputDeviceCliente;
use keyd_cliente::{KeydError, KeyringCliente};
use socket_cliente::SocketCliente;
use storage_cliente::{BlockStoreCliente, StorageCliente};

/// O que o xtask digita no console (`CONSOLE_INPUT` do xtask).
const CONSOLE_INPUT: &str = "optimus-entrada\n";

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Quanto esperar cada driver partir e o intervalo entre as tentativas.
/// Nenhum `connect` passa de partida do `svcmgr` enquanto ele sobe os níveis,
/// então o prazo é longo; o serviço fica Running (`ready`) para não parar a
/// partida dos outros.
const WAIT_NS: u64 = 8_000_000_000;
const TRY_NS: u64 = 50_000_000;
/// Prazo de cada `connect`: curto, para sair logo se o `svcmgr` desligar.
const CALL_NS: u64 = 200_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// `interface_id(nome, 1)` (ADR 0033).
fn interface_id(name: &[u8]) -> u32 {
    let mut full = [0u8; 64];
    full[..name.len()].copy_from_slice(name);
    full[name.len()..name.len() + 2].copy_from_slice(b"@1");
    hash(&full[..name.len() + 2])
}

/// Avisa o `svcmgr` de que o teste de caos já está gravando (`svcmgr.mata`
/// com `escrita`): um `connect` numa interface sem provedor, sempre recusado.
fn avisar_escrita(s: &mut Session) {
    let until = ostd::time::now_ns().saturating_add(CALL_NS);
    let _ = s.connect_svc_until(interface_id(b"optimus.test.Escrita"), 0, until);
}

/// Pausa entre as tentativas: cede a vez até passar `TRY_NS`. Não usa
/// notificação nem timer: uma thread parada numa notificação da própria
/// tabela não morre no desligamento do `svcmgr` e prenderia a cota (ADR 0029).
fn pause() {
    let until = ostd::time::now_ns().saturating_add(TRY_NS);
    while ostd::time::now_ns() < until {
        ostd::thread::yield_now();
    }
}

/// Espera o driver partir: `connect` devolve `NotRunning` até ele chamar
/// `ready`.
fn connect(s: &mut Session, name: &[u8]) -> Option<Handle> {
    let iid = interface_id(name);
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    while ostd::time::now_ns() < until {
        let call_until = ostd::time::now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(iid, 0, call_until) {
            Ok(Ok(h)) => return Some(h),
            // O `svcmgr` encerrou (canal de controle revogado): sair já, para
            // não prender a cota além do desligamento.
            Err(Error::TimedOut) | Ok(Err(_)) => {}
            Err(_) => return None,
        }
        pause();
    }
    None
}

fn console(s: &mut Session) {
    let Some(ep) = connect(s, b"optimus.console.Console") else {
        ostd::debug::print("drvcli: console: sem driver");
        return;
    };
    let text = "drvcli: ola pelo contrato Console\n";
    match ConsoleCliente::new(ep).write(&mut s.buffer, text) {
        Ok(Ok(n)) if n as usize == text.len() => ostd::debug::print("drvcli: console ok"),
        r => ostd::debug::print_fmt(format_args!("drvcli: console: falhou ({r:?})")),
    }
    // A entrada da porta 0 (T-527): o xtask digita `CONSOLE_INPUT` no
    // `chardev` do QEMU.
    match ConsoleCliente::new(ep).read(&mut s.buffer, CONSOLE_INPUT.len() as u8, 2000) {
        Ok(Ok(b)) if b.as_slice() == CONSOLE_INPUT.as_bytes() => {
            ostd::debug::print("drvcli: console: entrada ok");
        }
        r => ostd::debug::print_fmt(format_args!(
            "drvcli: console: entrada falhou ({:?})",
            r.map(|x| x.map(|b| b.as_slice().len()))
        )),
    }
}

/// O `DisplayDevice` do driver visto como `gpu_hal::Device` (T-710).
struct DisplayHal<'a> {
    cli: DisplayDeviceCliente,
    buf: &'a mut ostd::ipc::Buffer,
}

impl gpu_hal::Device for DisplayHal<'_> {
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

    fn poll_event(&mut self) -> Option<gpu_hal::Event> {
        let Ok(Ok(e)) = self.cli.poll_event(self.buf) else {
            return None;
        };
        match e.kind {
            1 => Some(gpu_hal::Event::ModeChanged(gpu_hal::Mode {
                id: e.mode,
                width: MODE.0,
                height: MODE.1,
            })),
            2 => Some(gpu_hal::Event::Lost),
            _ => None,
        }
    }
}

/// O modo único do `virtio-gpu`.
const MODE: (u16, u16) = (640, 480);
const FB_VA: u64 = 0x30_0400_0000;
/// Cor sólida que o `drvcli` pinta pelo `gpu-hal` (R, G, B).
const HAL_COLOR: u32 = 0x00c0_4020;

fn display(s: &mut Session) {
    let Some(ep) = connect(s, b"optimus.display.DisplayDevice") else {
        ostd::debug::print("drvcli: display: sem driver");
        return;
    };
    let cli = DisplayDeviceCliente::new(ep);
    let buf = &mut s.buffer;
    let ok = matches!(cli.mode_count(buf), Ok(Ok(1)))
        && matches!(cli.mode(buf, 0), Ok(Ok(m)) if (m.width, m.height) == MODE)
        && matches!(cli.mode(buf, 1), Ok(Err(e)) if e == display_cliente::DisplayError::BadMode)
        && matches!(cli.set_mode(buf, 0), Ok(Ok(())))
        && matches!(cli.present(buf, 0, 0, MODE.0, MODE.1), Ok(Ok(())))
        && matches!(cli.present(buf, MODE.0 - 4, 0, 8, 8), Ok(Err(e)) if e == display_cliente::DisplayError::BadRect)
        && matches!(cli.create_buffer(buf, 32, 32), Ok(Err(e)) if e == display_cliente::DisplayError::BadMode);
    let ok = ok && { matches!(cli.events(buf), Ok(Ok(_))) };
    if ok {
        ostd::debug::print("drvcli: display ok");
    } else {
        ostd::debug::print("drvcli: display: falhou");
    }
    if hal(&cli, buf) {
        ostd::debug::print("drvcli: gpu-hal: quadro de cor sólida ok");
    } else {
        ostd::debug::print("drvcli: gpu-hal: falhou");
    }
}

/// T-710: mapeia o quadro do driver, pinta de `HAL_COLOR` pela fila do
/// `gpu-hal` e confere pixels e o evento de troca de modo.
fn hal(cli: &DisplayDeviceCliente, buf: &mut ostd::ipc::Buffer) -> bool {
    let Ok(Ok(obj)) = cli.create_buffer(buf, MODE.0, MODE.1) else {
        return false;
    };
    let (width, height) = (u32::from(MODE.0), u32::from(MODE.1));
    let len = u64::from(width * height * 4).next_multiple_of(PAGE as u64);
    let Ok(mut map) = Mapping::new(SELF, obj, FB_VA, len, ostd::kabi::vm::WRITE) else {
        return false;
    };
    let Some(pixels) = map.bytes_mut() else {
        return false;
    };
    let Ok(frame) = gpu_hal::Buffer::new(pixels, width, height, width * 4) else {
        return false;
    };
    let mut q = gpu_hal::Queue::new(
        DisplayHal {
            cli: DisplayDeviceCliente::new(cli.ep),
            buf,
        },
        frame,
    );
    let all = gpu_hal::Rect::new(0, 0, width, height);
    let Ok(f) = q.submit(&[
        gpu_hal::Command::Fill {
            rect: all,
            color: HAL_COLOR,
        },
        gpu_hal::Command::Present(all),
    ]) else {
        return false;
    };
    let pintado = (0..height)
        .all(|y| (0..width).all(|x| q.frame().pixel(x, y) == Some(0xff00_0000 | HAL_COLOR)));
    // `set_mode` gera o evento de troca de modo.
    let modo = gpu_hal::Device::set_mode(q.device(), 0).is_ok()
        && matches!(q.drain_events(), Some(m) if m.width == MODE.0);
    pintado
        && q.is_signaled(f)
        && modo
        && !q.is_lost()
        && q.submit(&[gpu_hal::Command::Present(gpu_hal::Rect::new(
            width - 4,
            0,
            8,
            8,
        ))]) == Err(gpu_hal::Error::BadRect)
}

/// Onde os anéis e a área do `BlockStore` ficam mapeados.
const SUBMIT_VA: u64 = 0x30_0000_0000;
const DONE_VA: u64 = 0x30_0010_0000;
const DATA_VA: u64 = 0x30_0020_0000;
const RING_BYTES: u32 = 4096;
const PAGE: usize = 4096;
/// Blocos da região de dados da fila de teste.
const DATA_BLOCKS: u16 = 8;
/// Prazo de uma conclusão. É também como o teste de caos nota o `storaged`
/// morto. Sob TCG carregado uma E/S legítima passa de 2 s, e o cliente a
/// tomava por falha; 15 s ainda cabem antes de o `svcmgr` desligar.
const WINDOW_NS: u64 = 15_000_000_000;
/// Blocos da partição `data` do disco de teste (`xtask`: 14303 setores).
const DATA_PART_BLOCKS: u64 = 1787;

/// Espera a conclusão de `id` no anel de conclusões e devolve o status.
fn completion(done: &mut Consumer, id: u64) -> Option<u8> {
    let until = ostd::time::now_ns().saturating_add(WINDOW_NS);
    let mut rec = [0u8; 16];
    while ostd::time::now_ns() < until {
        match done.pop(&mut rec) {
            Ok(Some((_, 16))) if u64::from_le_bytes(rec[..8].try_into().ok()?) == id => {
                return Some(rec[8]);
            }
            // Resposta atrasada de um pedido que estourou o prazo: descarta,
            // senão a fila fica para sempre uma resposta atrás.
            Ok(Some((_, 16))) => {}
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) => ostd::thread::yield_now(),
        }
    }
    None
}

/// Um pedido de submissão (24 bytes de carga; ADR 0056, item 4).
fn submit(
    ring: &mut Producer,
    id: u64,
    op: u8,
    flags: u8,
    count: u16,
    offset: u32,
    block: u64,
) -> bool {
    let mut b = [0u8; 24];
    b[..8].copy_from_slice(&id.to_le_bytes());
    b[8] = op;
    b[9] = flags;
    b[10..12].copy_from_slice(&count.to_le_bytes());
    b[12..16].copy_from_slice(&offset.to_le_bytes());
    b[16..24].copy_from_slice(&block.to_le_bytes());
    ring.push(1, &b).is_ok()
}

/// Uma fila aberta num `BlockStore`: o cliente do contrato.
struct Fila {
    store: BlockStoreCliente,
    id: u32,
    ring: Producer,
    done: Consumer,
    data: Mapping,
}

/// Abre uma fila no `BlockStore` `ep` (a área é do cliente: anel de
/// conclusões e região de dados).
fn open_fila(buf: &mut ostd::ipc::Buffer, quota: Handle, ep: Handle) -> Option<Fila> {
    let store = BlockStoreCliente::new(ep);
    let bytes = ostd::ring::object_bytes(RING_BYTES) + u64::from(DATA_BLOCKS) * PAGE as u64;
    let area = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let done = Consumer::create(area, DONE_VA, RING_BYTES, 0x0B02, ntfy).ok()?;
    let area_rw =
        ostd::cap::mint(area, Rights::MAP | Rights::READ | Rights::WRITE, 0, None).ok()?;
    let sig = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    let id = store
        .open_queue(buf, area_rw, sig, 4, 1, DATA_BLOCKS)
        .ok()?
        .ok()?;
    let submit_obj = store.submit_ring(buf, id).ok()?.ok()?;
    let kick = store.kick(buf, id).ok()?.ok()?;
    let ring = Producer::open(submit_obj, SUBMIT_VA, RING_BYTES, kick, 1).ok()?;
    let data = Mapping::new_at(
        SELF,
        area,
        DATA_VA,
        ostd::ring::object_bytes(RING_BYTES),
        u64::from(DATA_BLOCKS) * PAGE as u64,
        ostd::kabi::vm::WRITE,
    )
    .ok()?;
    Some(Fila {
        store,
        id,
        ring,
        done,
        data,
    })
}

/// Pedidos de bloco na partição `data`, num quadro de pilha próprio (o
/// padrão de 8 KiB não fica vivo durante o `OptFS`).
#[inline(never)]
fn block_steps(buf: &mut ostd::ipc::Buffer, quota: Handle, data: Handle) -> Option<()> {
    let mut f = open_fila(buf, quota, data)?;
    let mut pattern = [0u8; 2 * PAGE];
    for (i, b) in pattern.iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(13) ^ 0x3c;
    }
    f.data.bytes_mut()?[..2 * PAGE].copy_from_slice(&pattern);
    // Escreve 2 blocos com FUA no bloco 3, zera o buffer e lê de volta.
    if !submit(&mut f.ring, 1, 1, 1, 2, 0, 3) || completion(&mut f.done, 1)? != 0 {
        return None;
    }
    f.data.bytes_mut()?[..2 * PAGE].fill(0);
    if !submit(&mut f.ring, 2, 0, 0, 2, 0, 3) || completion(&mut f.done, 2)? != 0 {
        return None;
    }
    if optcrypt::blake3::hash(&f.data.bytes()[..2 * PAGE]) != optcrypt::blake3::hash(&pattern) {
        return None;
    }
    // O último bloco da partição lê, e um além dele não.
    if !submit(&mut f.ring, 3, 0, 0, 1, 0, DATA_PART_BLOCKS - 1) || completion(&mut f.done, 3)? != 0
    {
        return None;
    }
    if !submit(&mut f.ring, 4, 0, 0, 1, 0, DATA_PART_BLOCKS) || completion(&mut f.done, 4)? != 1 {
        return None;
    }
    // FLUSH; operação desconhecida; mais blocos que o máximo; deslocamento
    // desalinhado; região de dados estourada.
    if !submit(&mut f.ring, 5, 2, 0, 0, 0, 0) || completion(&mut f.done, 5)? != 0 {
        return None;
    }
    if !submit(&mut f.ring, 6, 9, 0, 1, 0, 0) || completion(&mut f.done, 6)? != 5 {
        return None;
    }
    if !submit(&mut f.ring, 7, 0, 0, 33, 0, 0) || completion(&mut f.done, 7)? != 5 {
        return None;
    }
    if !submit(&mut f.ring, 8, 0, 0, 1, 1, 0) || completion(&mut f.done, 8)? != 5 {
        return None;
    }
    if !submit(
        &mut f.ring,
        9,
        0,
        0,
        2,
        (u32::from(DATA_BLOCKS) - 1) * PAGE as u32,
        0,
    ) || completion(&mut f.done, 9)? != 5
    {
        return None;
    }
    if !matches!(f.store.close_queue(buf, f.id), Ok(Ok(()))) {
        return None;
    }
    // Solta os mapeamentos: a próxima fila usa os mesmos endereços.
    drop(f);
    Some(())
}

/// Faz o papel de um cliente do `storaged` (T-520): lê e escreve blocos da
/// partição `data` com checksum igual, recusa pedidos ruins e confere que a
/// `sys-a` é só de leitura.
fn storage_steps(s: &mut Session, ep: Handle, quota: Handle) -> Option<()> {
    let storage = StorageCliente::new(ep);
    // Queda do `storaged` (T-541): a partição `caos` troca todo o resto.
    if let Ok(Ok(_)) = storage.open(&mut s.buffer, "caos") {
        if caos_step::run(s, ep, quota).is_some() {
            ostd::debug::print("fsstress: caos do storaged ok");
        } else {
            ostd::debug::print("fsstress: erro");
        }
        return None;
    }
    // Volume cifrado entre dois boots (T-540): a partição `cifra` troca todo
    // o resto, e o `keyd` pede as senhas no console.
    if let Ok(Ok(cifra)) = storage.open(&mut s.buffer, "cifra") {
        if cifrado_steps(s, quota, cifra).is_none() {
            ostd::debug::print("drvcli: optfs cifrado: erro");
        }
        return None;
    }
    let buf = &mut s.buffer;
    // Disco do teste de queda (T-533): a partição `crash` troca todo o resto.
    if let Ok(Ok(crash)) = storage.open(buf, "crash") {
        let info = BlockStoreCliente::new(crash).info(buf).ok()?.ok()?;
        let mut q = open_fila(buf, quota, crash)?;
        if crash_step::run(&mut q, info.blocks).is_none() {
            ostd::debug::print("fsstress: erro");
        }
        return None;
    }
    // Partição que não existe.
    if !matches!(storage.open(buf, "nada"), Ok(Err(_))) {
        return None;
    }
    let data = storage.open(buf, "data").ok()?.ok()?;
    let info = BlockStoreCliente::new(data).info(buf).ok()?.ok()?;
    if info.blocks != DATA_PART_BLOCKS || info.read_only || info.max_blocks != 32 {
        return None;
    }
    block_steps(buf, quota, data)?;
    // O `OptFS` sobre a mesma partição (T-522).
    let mut o = open_fila(buf, quota, data)?;
    optfs_step::run(&mut o, info.blocks)?;
    ostd::debug::print("drvcli: optfs ok");
    if !matches!(o.store.close_queue(buf, o.id), Ok(Ok(()))) {
        return None;
    }
    drop(o);
    // A `sys-a` é só de leitura no M5: a escrita volta `ReadOnly` e a
    // leitura funciona.
    let sys = storage.open(buf, "sys-a").ok()?.ok()?;
    if !BlockStoreCliente::new(sys).info(buf).ok()?.ok()?.read_only {
        return None;
    }
    let mut g = open_fila(buf, quota, sys)?;
    if !submit(&mut g.ring, 1, 1, 0, 1, 0, 0) || completion(&mut g.done, 1)? != 2 {
        return None;
    }
    if !submit(&mut g.ring, 2, 0, 0, 1, 0, 0) || completion(&mut g.done, 2)? != 0 {
        return None;
    }
    if !matches!(g.store.release(buf), Ok(Ok(()))) {
        return None;
    }
    Some(())
}

/// O volume cifrado na partição `cifra` (T-540). Toda falha volta `None`, e o
/// chamador a registra: nenhum passo termina em silêncio.
fn cifrado_steps(s: &mut Session, quota: Handle, cifra: Handle) -> Option<()> {
    let info = BlockStoreCliente::new(cifra)
        .info(&mut s.buffer)
        .ok()?
        .ok()?;
    let mut q = open_fila(&mut s.buffer, quota, cifra)?;
    let Some(ep) = connect(s, b"optimus.keyd.Keyring") else {
        ostd::debug::print("drvcli: optfs cifrado: sem keyd");
        return None;
    };
    persist_step::run(&mut q, info.blocks, &KeyringCliente::new(ep), &mut s.buffer)
}

fn storage(s: &mut Session, quota: Handle) {
    let Some(ep) = connect(s, b"optimus.storage.Storage") else {
        ostd::debug::print("drvcli: storage: sem serviço");
        return;
    };
    if storage_steps(s, ep, quota).is_some() {
        ostd::debug::print("drvcli: storage ok");
    } else {
        ostd::debug::print("drvcli: storage: falhou");
    }
}

/// Anel de eventos do `InputDevice`: 4 KiB de dados (o que `info()` informa).
const INPUT_VA: u64 = 0x30_0300_0000;
const INPUT_RING_BYTES: u32 = 4096;
/// Quanto esperar a tecla que o xtask injeta.
const KEY_WAIT_NS: u64 = 4_000_000_000;

/// Faz o papel do `inputd`: liga o anel de eventos pelo contrato e
/// espera a tecla `a` (evdev 30) que o xtask injeta pelo monitor.
fn input_steps(s: &mut Session, ep: Handle, quota: Handle) -> Option<Consumer> {
    let cli = InputDeviceCliente::new(ep);
    let buf = &mut s.buffer;
    let info = cli.info(buf).ok()?.ok()?;
    if info.ring_bytes != INPUT_RING_BYTES {
        return None;
    }
    let session = InputDeviceCliente::new(cli.session(buf).ok()?.ok()?);
    let obj = ostd::cap::create(
        quota,
        ObjectType::MemoryObject,
        ostd::ring::object_bytes(INPUT_RING_BYTES),
    )
    .ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let ring = Consumer::create(obj, INPUT_VA, INPUT_RING_BYTES, 0x1502, ntfy).ok()?;
    let sig = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    let rw = ostd::cap::mint(obj, Rights::MAP | Rights::READ | Rights::WRITE, 0, None).ok()?;
    session.attach_events(buf, rw, sig).ok()?.ok()?;
    if !matches!(session.attach_events(buf, rw, sig), Ok(Err(_))) {
        return None;
    }
    Some(ring)
}

fn input(s: &mut Session, quota: Handle) {
    let Some(ep) = connect(s, b"optimus.input.InputDevice") else {
        ostd::debug::print("drvcli: input: sem driver");
        return;
    };
    let Some(mut ring) = input_steps(s, ep, quota) else {
        ostd::debug::print("drvcli: input: falhou");
        return;
    };
    ostd::debug::print("drvcli: input ok");
    let until = ostd::time::now_ns().saturating_add(KEY_WAIT_NS);
    let mut rec = [0u8; 8];
    while ostd::time::now_ns() < until {
        match ring.pop(&mut rec) {
            Ok(Some((1, 8))) if rec[0..2] == [1, 0] && rec[2..4] == [30, 0] => {
                ostd::debug::print("drvcli: input evento 0x1e");
                return;
            }
            Ok(Some(_)) => {}
            Ok(None) => ostd::thread::yield_now(),
            Err(_) => return,
        }
    }
}

fn entropy(s: &mut Session) {
    let Some(ep) = connect(s, b"optimus.dev.EntropySource") else {
        ostd::debug::print("drvcli: entropy: sem driver");
        return;
    };
    let cli = EntropySourceCliente::new(ep);
    let first = cli.read(&mut s.buffer, 32);
    let second = cli.read(&mut s.buffer, 32);
    // Dois blocos de 32 bytes que diferem entre si, pelo contrato gerado.
    let ok = matches!((&first, &second), (Ok(Ok(one)), Ok(Ok(two)))
        if one.as_slice().len() == 32 && two.as_slice().len() == 32 && one.as_slice() != two.as_slice());
    if ok {
        ostd::debug::print("drvcli: entropy ok");
    } else {
        ostd::debug::print("drvcli: entropy: falhou");
    }
}

/// O papel do `optfs` (T-527): cria um volume pelo `keyd`, desbloqueia com a
/// senha certa (o xtask digita uma errada antes) e confere que o volume não
/// destranca com três senhas erradas. As senhas vão pelo console; este
/// cliente nunca as vê.
fn keyd(s: &mut Session) {
    let Some(ep) = connect(s, b"optimus.keyd.Keyring") else {
        ostd::debug::print("drvcli: keyd: sem serviço");
        return;
    };
    let keyring = KeyringCliente::new(ep);
    let uuid = "0102030405060708090a0b0c0d0e0f10";
    let slots = match keyring.create_volume(&mut s.buffer, uuid) {
        Ok(Ok(b)) => b,
        r => {
            ostd::debug::print_fmt(format_args!("drvcli: keyd: criar falhou ({r:?})"));
            return;
        }
    };
    ostd::debug::print("drvcli: keyd: volume criado");
    let mut hex = [0u8; 404];
    let n = optcrypt::keyring::to_hex(slots.as_slice(), &mut hex);
    let Ok(hex) = core::str::from_utf8(&hex[..n]) else {
        return;
    };
    match keyring.unlock(&mut s.buffer, uuid, hex) {
        Ok(Ok(k)) if k.as_slice().len() == 96 && k.as_slice().iter().any(|&b| b != 0) => {
            ostd::debug::print("drvcli: keyd: volume desbloqueado");
        }
        r => {
            ostd::debug::print_fmt(format_args!("drvcli: keyd: desbloqueio falhou ({r:?})"));
            return;
        }
    }
    match keyring.unlock(&mut s.buffer, uuid, hex) {
        Ok(Err(KeydError::WrongPassword)) => {
            ostd::debug::print("drvcli: keyd: volume trancado sem a senha");
        }
        r => ostd::debug::print_fmt(format_args!(
            "drvcli: keyd: trancado falhou ({:?})",
            r.map(|x| x.map(|b| b.as_slice().len()))
        )),
    }
    abandoned_unlock(s, &keyring, uuid, hex);
}

/// Label de `Keyring.unlock` (o cliente gerado não tem prazo).
const UNLOCK_LABEL: u64 = 0x7656_5134_0001_0001;
/// Menor que as esperas do `keyd` por três senhas erradas a essa altura
/// (560 ms na imagem de teste): a resposta sai sem ninguém para receber.
const ABANDON_NS: u64 = 200_000_000;

/// T-870: desiste de um `unlock` antes da resposta, que para o `keyd` é o
/// mesmo que o chamador morrer, e confere que ele continua atendendo.
fn abandoned_unlock(s: &mut Session, keyring: &KeyringCliente, uuid: &str, slots: &str) {
    let mut body = [0u8; 1664];
    let encode = |out: &mut [u8]| -> Result<usize, oidl_rt::Error> {
        let mut w = oidl_rt::Writer::new(out, 16)?;
        w.seek(0);
        w.string(uuid, 32)?;
        w.seek(8);
        w.string(slots, 1616)?;
        Ok(w.finish())
    };
    let Ok(n) = encode(&mut body) else {
        ostd::debug::print("drvcli: keyd: abandono falhou (pedido)");
        return;
    };
    let mut out = [0u8; 104];
    let until = ostd::time::now_ns().saturating_add(ABANDON_NS);
    let gave_up = ostd::ipc::call_corpo(
        keyring.ep,
        &mut s.buffer,
        UNLOCK_LABEL,
        &body[..n],
        &mut out,
        until,
    );
    if gave_up != Err(Error::TimedOut) {
        ostd::debug::print_fmt(format_args!("drvcli: keyd: abandono falhou ({gave_up:?})"));
        return;
    }
    match keyring.dataset_key(&mut s.buffer, uuid, 0) {
        Ok(Ok(_)) => ostd::debug::print("drvcli: keyd: vivo depois do pedido abandonado"),
        r => ostd::debug::print_fmt(format_args!(
            "drvcli: keyd: abandono falhou ({:?})",
            r.map(|x| x.map(|b| b.as_slice().len()))
        )),
    }
}

/// Sem `net:access:` no manifesto, o `netd` nega o socket (T-637; ADR 0068,
/// item 3). O `netcli` é quem tem política e faz o tráfego.
fn net(s: &mut Session, quota: Handle) {
    let Some(ep) = connect(s, b"optimus.net.Socket") else {
        ostd::debug::print("drvcli: net: sem serviço");
        return;
    };
    let rx = ostd::cap::create(
        quota,
        ObjectType::MemoryObject,
        ostd::ring::object_bytes(8192),
    );
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0);
    let (Ok(rx), Ok(ntfy)) = (rx, ntfy) else {
        ostd::debug::print("drvcli: net: falhou (criar o anel)");
        return;
    };
    let rx_rw = ostd::cap::mint(rx, Rights::MAP | Rights::READ | Rights::WRITE, 0, None);
    let wake = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None);
    let (Ok(rx_rw), Ok(wake)) = (rx_rw, wake) else {
        ostd::debug::print("drvcli: net: falhou (cunhar)");
        return;
    };
    match SocketCliente::new(ep).open(&mut s.buffer, 1, rx_rw, wake) {
        Ok(Err(e)) if e == socket_cliente::SocketError::Denied => {
            ostd::debug::print("drvcli: net: sem NetAccess, socket negado");
        }
        r => ostd::debug::print_fmt(format_args!("drvcli: net: falhou ({r:?})")),
    }
}

fn main(start: Start) -> ! {
    let mut s = match Session::start(start.args) {
        Ok(s) => s,
        Err(e) => {
            ostd::debug::print_fmt(format_args!("drvcli: Session::start {e:?}"));
            ostd::thread::exit()
        }
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let _ = s.ready();
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    console(&mut s);
    display(&mut s);
    storage(&mut s, quota);
    entropy(&mut s);
    input(&mut s, quota);
    net(&mut s, quota);
    // Por último: pede senhas no console e é o passo mais demorado do cliente.
    keyd(&mut s);
    ostd::thread::exit()
}
