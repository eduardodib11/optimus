//! A partição `data` pelo `storaged` (ADR 0056): uma fila do `BlockStore`, um
//! bloco por pedido, como `BlockIo` do `optfs`.
//!
//! Se o `storaged` morre, o `svcmgr` o reinicia (ADR 0067) e o disco religa ao
//! novo e refaz o pedido, sem o `Store` ver a queda (T-879). Refazer é seguro:
//! o `virtio-blk` segue vivo, então o que já concluiu continua no dispositivo
//! e o `flush` seguinte o alcança. O `Reset` (queda do driver de bloco, ADR
//! 0072) não é refeito: escrita sem `flush` pode ter se perdido.

use core::time::Duration;

use optfs::{BlockIo, IoError};
use optfs_format::BLOCK_SIZE;
use ostd::boxed::Box;
use ostd::ipc;
use ostd::kabi::{Error, Handle, MSG_REG_WORDS, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

use crate::mount::{connect, pause};
use crate::storage_cliente::{BlockStoreCliente, StorageCliente};

/// Partição que este `optfs` serve.
const PARTITION: &str = "data";
const SUBMIT_VA: u64 = 0x30_0000_0000;
const DONE_VA: u64 = 0x30_0010_0000;
const DATA_VA: u64 = 0x30_0020_0000;
const RING_BYTES: u32 = 4096;
/// Quanto esperar a conclusão de um pedido.
const DONE_NS: u64 = 5_000_000_000;
/// Intervalo entre as olhadas no anel. Curto demais, o `Timer` já venceu ao
/// ser armado sob TCG e o laço vira `yield`, que não deixa o `storaged` rodar.
const POLL: Duration = Duration::from_millis(1);
/// De quanto em quanto tempo, à espera de uma conclusão, ver se o `storaged`
/// vive, e o prazo dessa pergunta.
const PROBE_NS: u64 = 500_000_000;
const PROBE_CALL_NS: u64 = 100_000_000;
/// `BlockStore.info` (`interface_id` de `optimus.storage.BlockStore`, método 0).
const INFO_LABEL: u64 = 0xCAB5_8499_0000_0000;
/// Quanto esperar o `storaged` novo.
const REATTACH_NS: u64 = 30_000_000_000;
/// Quedas seguidas num mesmo pedido até desistir dele.
const ATTEMPTS: u32 = 3;

/// Handles de uma ligação, apagados quando ela cai.
#[derive(Default)]
struct Caps([Option<Handle>; 8], usize);

impl Caps {
    fn keep(&mut self, h: Handle) -> Handle {
        if let Some(slot) = self.0.get_mut(self.1) {
            *slot = Some(h);
            self.1 += 1;
        }
        h
    }
}

impl Drop for Caps {
    fn drop(&mut self) {
        for h in self.0.into_iter().flatten() {
            let _ = ostd::cap::delete(h);
        }
    }
}

/// Por que um pedido não concluiu.
enum Fail {
    /// O dispositivo falhou ou o pedido foi recusado.
    Io,
    /// O `storaged` morreu.
    Dead,
}

/// Uma fila aberta num `storaged`. A ordem dos campos é a do `Drop`: os
/// mapeamentos saem antes das capabilities.
struct Link {
    store: BlockStoreCliente,
    queue: u32,
    blocks: u64,
    ring: Producer,
    done: Consumer,
    data: Mapping,
    _caps: Caps,
}

impl Link {
    /// Abre a partição e a fila nela, com a área cobrada de `quota`.
    fn open(s: &mut Session, quota: Handle) -> Result<Self, &'static str> {
        let mut caps = Caps::default();
        let storage = caps.keep(connect(s, b"optimus.storage.Storage@1").ok_or("sem o storaged")?);
        let part = StorageCliente::new(storage).open(&mut s.buffer, PARTITION);
        let Ok(Ok(part)) = part else {
            return Err("sem a partição data");
        };
        let part = caps.keep(part);
        Self::queue(&mut s.buffer, quota, part, caps).ok_or("a fila da partição não abriu")
    }

    fn queue(buf: &mut ipc::Buffer, quota: Handle, ep: Handle, mut caps: Caps) -> Option<Self> {
        let store = BlockStoreCliente::new(ep);
        let info = store.info(buf).ok()?.ok()?;
        let ring_area = ostd::ring::object_bytes(RING_BYTES);
        let bytes = ring_area + BLOCK_SIZE as u64;
        let area = caps.keep(ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?);
        let ntfy = caps.keep(ostd::cap::create(quota, ObjectType::Notification, 0).ok()?);
        let done = Consumer::create(area, DONE_VA, RING_BYTES, 0x0B02, ntfy).ok()?;
        let area_rw = ostd::cap::mint(area, Rights::MAP | Rights::READ | Rights::WRITE, 0, None);
        let area_rw = caps.keep(area_rw.ok()?);
        let signal = caps.keep(ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?);
        let queue = store.open_queue(buf, area_rw, signal, 4, 1, 1).ok()?.ok()?;
        let submit = caps.keep(store.submit_ring(buf, queue).ok()?.ok()?);
        let kick = caps.keep(store.kick(buf, queue).ok()?.ok()?);
        let ring = Producer::open(submit, SUBMIT_VA, RING_BYTES, kick, 1).ok()?;
        let data = Mapping::new_at(
            SELF,
            area,
            DATA_VA,
            ring_area,
            BLOCK_SIZE as u64,
            ostd::kabi::vm::WRITE,
        )
        .ok()?;
        Some(Self {
            store,
            queue,
            blocks: info.blocks,
            ring,
            done,
            data,
            _caps: caps,
        })
    }

    /// Se o `storaged` desta ligação morreu: o `svcmgr` revogou o endpoint.
    fn dead(&self) -> bool {
        let until = ostd::time::now_ns().saturating_add(PROBE_CALL_NS);
        let r = ipc::call_palavras(self.store.ep, INFO_LABEL, [0; MSG_REG_WORDS], until);
        matches!(r, Err(Error::PeerClosed | Error::InvalidHandle))
    }

    fn failed(&self) -> Fail {
        if self.dead() { Fail::Dead } else { Fail::Io }
    }

    /// Manda o pedido `op` (0 lê, 1 grava, 2 `flush`) e espera o fim.
    fn run(&mut self, id: u64, op: u8, block: u64) -> Result<(), Fail> {
        let mut request = [0u8; 24];
        request[..8].copy_from_slice(&id.to_le_bytes());
        request[8] = op;
        request[10] = u8::from(op != 2);
        request[16..].copy_from_slice(&block.to_le_bytes());
        if self.ring.push(1, &request).is_err() {
            return Err(self.failed());
        }
        let now = ostd::time::now_ns();
        let until = now.saturating_add(DONE_NS);
        let mut probe = now.saturating_add(PROBE_NS);
        let mut record = [0u8; 16];
        while ostd::time::now_ns() < until {
            match self.done.pop(&mut record) {
                Ok(Some((_, 16))) if record[..8] == id.to_le_bytes() => {
                    return if record[8] == 0 {
                        Ok(())
                    } else {
                        Err(Fail::Io)
                    };
                }
                // Resposta atrasada de um pedido que estourou o prazo.
                Ok(Some((_, 16))) => {}
                Ok(None) => {
                    if ostd::time::now_ns() >= probe {
                        if self.dead() {
                            return Err(Fail::Dead);
                        }
                        probe = ostd::time::now_ns().saturating_add(PROBE_NS);
                    }
                    // Dormir, e não ceder a vez: o `storaged` tem prioridade
                    // menor.
                    ostd::time::sleep(POLL);
                }
                Ok(Some(_)) | Err(_) => break,
            }
        }
        Err(self.failed())
    }
}

/// A partição `data`, religável.
pub struct Disk {
    /// `None` depois de uma queda, até religar.
    link: Option<Link>,
    quota: Handle,
    blocks: u64,
    id: u64,
    /// A sessão com o `svcmgr`, emprestada por quem vai usar o disco. Sem
    /// ela não há como religar.
    session: Option<Box<Session>>,
}

impl Disk {
    /// Abre a fila na partição, com a área cobrada de `quota`.
    pub fn open(s: &mut Session, quota: Handle) -> Result<Self, &'static str> {
        let link = Link::open(s, quota)?;
        Ok(Self {
            blocks: link.blocks,
            link: Some(link),
            quota,
            id: 0,
            session: None,
        })
    }

    /// Empresta a sessão ao disco.
    pub fn lend(&mut self, s: Option<Box<Session>>) {
        self.session = s;
    }

    /// Devolve a sessão emprestada.
    pub fn take_back(&mut self) -> Option<Box<Session>> {
        self.session.take()
    }

    /// Fecha a fila e devolve a sessão ao `storaged`.
    pub fn release(&mut self, buf: &mut ipc::Buffer) {
        if let Some(link) = self.link.take() {
            let _ = link.store.close_queue(buf, link.queue);
            let _ = link.store.release(buf);
        }
    }

    /// Liga ao `storaged` que o `svcmgr` partiu de novo.
    fn reattach(&mut self) -> Result<(), IoError> {
        let s = self.session.as_deref_mut().ok_or(IoError::Io)?;
        let until = ostd::time::now_ns().saturating_add(REATTACH_NS);
        while ostd::time::now_ns() < until {
            if let Ok(link) = Link::open(s, self.quota) {
                // Outra partição no mesmo nome: nada se grava nela.
                if link.blocks != self.blocks {
                    break;
                }
                self.link = Some(link);
                ostd::debug::print("optfs: religado ao storaged");
                return Ok(());
            }
            pause();
        }
        ostd::debug::print("optfs: o storaged não voltou");
        Err(IoError::Io)
    }

    /// Faz o pedido `op`, religando e refazendo se o `storaged` cair.
    fn transfer(&mut self, op: u8, block: u64, data: &mut Data<'_>) -> Result<(), IoError> {
        for _ in 0..ATTEMPTS {
            if self.link.is_none() {
                self.reattach()?;
            }
            let link = self.link.as_mut().ok_or(IoError::Io)?;
            if let Data::Write(from) = data {
                link.data.bytes_mut().ok_or(IoError::Io)?[..BLOCK_SIZE].copy_from_slice(*from);
            }
            self.id += 1;
            match link.run(self.id, op, block) {
                Ok(()) => {
                    if let Data::Read(to) = data {
                        to.copy_from_slice(&link.data.bytes()[..BLOCK_SIZE]);
                    }
                    return Ok(());
                }
                Err(Fail::Io) => return Err(IoError::Io),
                Err(Fail::Dead) => {
                    ostd::debug::print("optfs: o storaged caiu");
                    self.link = None;
                }
            }
        }
        Err(IoError::Io)
    }
}

/// O bloco de um pedido.
enum Data<'a> {
    Read(&'a mut [u8; BLOCK_SIZE]),
    Write(&'a [u8; BLOCK_SIZE]),
    None,
}

impl BlockIo for Disk {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, block: u64, buf: &mut [u8; BLOCK_SIZE]) -> Result<(), IoError> {
        self.transfer(0, block, &mut Data::Read(buf))
    }

    fn write(&mut self, block: u64, buf: &[u8; BLOCK_SIZE]) -> Result<(), IoError> {
        self.transfer(1, block, &mut Data::Write(buf))
    }

    fn flush(&mut self) -> Result<(), IoError> {
        self.transfer(2, 0, &mut Data::None)
    }
}
