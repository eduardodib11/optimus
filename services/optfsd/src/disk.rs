//! A partição `data` pelo `storaged` (ADR 0056): uma fila do `BlockStore`, um
//! bloco por pedido, como `BlockIo` do `optfs`.

use core::time::Duration;

use optfs::{BlockIo, IoError};
use optfs_format::BLOCK_SIZE;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::vm::{Mapping, SELF};

use crate::storage_cliente::BlockStoreCliente;

const SUBMIT_VA: u64 = 0x30_0000_0000;
const DONE_VA: u64 = 0x30_0010_0000;
const DATA_VA: u64 = 0x30_0020_0000;
const RING_BYTES: u32 = 4096;
/// Quanto esperar a conclusão de um pedido.
const DONE_NS: u64 = 5_000_000_000;
/// Intervalo entre as olhadas no anel. Curto demais, o `Timer` já venceu ao
/// ser armado sob TCG e o laço vira `yield`, que não deixa o `storaged` rodar.
const POLL: Duration = Duration::from_millis(1);

/// Fila aberta na partição.
pub struct Disk {
    store: BlockStoreCliente,
    queue: u32,
    blocks: u64,
    id: u64,
    ring: Producer,
    done: Consumer,
    data: Mapping,
}

impl Disk {
    /// Abre a fila no `BlockStore` `ep`, com a área cobrada de `quota`.
    pub fn open(buf: &mut ostd::ipc::Buffer, quota: Handle, ep: Handle) -> Option<Self> {
        let store = BlockStoreCliente::new(ep);
        let info = store.info(buf).ok()?.ok()?;
        let ring_area = ostd::ring::object_bytes(RING_BYTES);
        let bytes = ring_area + BLOCK_SIZE as u64;
        let area = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
        let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
        let done = Consumer::create(area, DONE_VA, RING_BYTES, 0x0B02, ntfy).ok()?;
        let area_rw =
            ostd::cap::mint(area, Rights::MAP | Rights::READ | Rights::WRITE, 0, None).ok()?;
        let signal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
        let queue = store.open_queue(buf, area_rw, signal, 4, 1, 1).ok()?.ok()?;
        let submit = store.submit_ring(buf, queue).ok()?.ok()?;
        let kick = store.kick(buf, queue).ok()?.ok()?;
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
            id: 0,
            ring,
            done,
            data,
        })
    }

    /// Fecha a fila e devolve a sessão ao `storaged`.
    pub fn release(&mut self, buf: &mut ostd::ipc::Buffer) {
        let _ = self.store.close_queue(buf, self.queue);
        let _ = self.store.release(buf);
    }

    /// Manda o pedido `op` (0 lê, 1 grava, 2 `flush`) e espera o fim.
    fn run(&mut self, op: u8, block: u64) -> Result<(), IoError> {
        self.id += 1;
        let mut request = [0u8; 24];
        request[..8].copy_from_slice(&self.id.to_le_bytes());
        request[8] = op;
        request[10] = u8::from(op != 2);
        request[16..].copy_from_slice(&block.to_le_bytes());
        self.ring.push(1, &request).map_err(|_| IoError::Io)?;
        let until = ostd::time::now_ns().saturating_add(DONE_NS);
        let mut record = [0u8; 16];
        while ostd::time::now_ns() < until {
            match self.done.pop(&mut record) {
                Ok(Some((_, 16))) if record[..8] == self.id.to_le_bytes() => {
                    return if record[8] == 0 {
                        Ok(())
                    } else {
                        Err(IoError::Io)
                    };
                }
                // Resposta atrasada de um pedido que estourou o prazo.
                Ok(Some((_, 16))) => {}
                // Dormir, e não ceder a vez: o `storaged` tem prioridade menor.
                Ok(None) => ostd::time::sleep(POLL),
                Ok(Some(_)) | Err(_) => break,
            }
        }
        Err(IoError::Io)
    }
}

impl BlockIo for Disk {
    fn blocks(&self) -> u64 {
        self.blocks
    }

    fn read(&mut self, block: u64, buf: &mut [u8; BLOCK_SIZE]) -> Result<(), IoError> {
        self.run(0, block)?;
        buf.copy_from_slice(&self.data.bytes()[..BLOCK_SIZE]);
        Ok(())
    }

    fn write(&mut self, block: u64, buf: &[u8; BLOCK_SIZE]) -> Result<(), IoError> {
        self.data.bytes_mut().ok_or(IoError::Io)?[..BLOCK_SIZE].copy_from_slice(buf);
        self.run(1, block)
    }

    fn flush(&mut self) -> Result<(), IoError> {
        self.run(2, 0)
    }
}
