//! A partição `models` pelo `storaged` (ADR 0056), só de leitura, como
//! `BlockIo` do `optfs`. Uma leitura em sequência pede até [`JANELA`] blocos
//! de uma vez: os pesos são centenas de MiB, e um bloco por pedido pagaria
//! uma ida ao `storaged` a cada 4 KiB.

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
/// Blocos por pedido, o máximo do `storaged`.
const JANELA: u16 = 32;
/// Quanto esperar a conclusão de um pedido.
const DONE_NS: u64 = 10_000_000_000;
/// Intervalo entre as olhadas no anel: dormir, e não ceder a vez, deixa o
/// `storaged` rodar mesmo com prioridade menor.
/// O `modeld` só lê o disco na carga dos pesos (ADR 0101).
const POLL: Duration = Duration::from_micros(50);

/// Fila aberta na partição.
pub struct Disk {
    store: BlockStoreCliente,
    queue: u32,
    blocks: u64,
    id: u64,
    ring: Producer,
    done: Consumer,
    data: Mapping,
    /// Os blocos que estão em `data`: o primeiro e quantos.
    inicio: u64,
    validos: u64,
    /// O bloco seguinte ao último lido, para saber se a leitura é em sequência.
    proximo: u64,
    /// Os objetos do kernel da fila.
    caps: [Handle; 2],
}

impl Disk {
    /// Abre a fila no `BlockStore` `ep`, com a área cobrada de `quota`.
    pub fn open(buf: &mut ostd::ipc::Buffer, quota: Handle, ep: Handle) -> Option<Self> {
        let store = BlockStoreCliente::new(ep);
        let info = store.info(buf).ok()?.ok()?;
        let ring_area = ostd::ring::object_bytes(RING_BYTES);
        let data_bytes = u64::from(JANELA) * BLOCK_SIZE as u64;
        let area =
            ostd::cap::create(quota, ObjectType::MemoryObject, ring_area + data_bytes).ok()?;
        let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
        let done = Consumer::create(area, DONE_VA, RING_BYTES, 0x0B02, ntfy).ok()?;
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let area_rw = ostd::cap::mint(area, rw, 0, None).ok()?;
        let signal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
        let queue = store.open_queue(buf, area_rw, signal, 4, 1, JANELA);
        let _ = (ostd::cap::delete(area_rw), ostd::cap::delete(signal));
        let queue = queue.ok()?.ok()?;
        let submit = store.submit_ring(buf, queue).ok()?.ok()?;
        let kick = store.kick(buf, queue).ok()?.ok()?;
        let ring = Producer::open(submit, SUBMIT_VA, RING_BYTES, kick, 1).ok()?;
        let flags = ostd::kabi::vm::WRITE;
        let data = Mapping::new_at(SELF, area, DATA_VA, ring_area, data_bytes, flags).ok()?;
        Some(Self {
            store,
            queue,
            blocks: info.blocks,
            id: 0,
            ring,
            done,
            data,
            inicio: 0,
            validos: 0,
            proximo: 0,
            caps: [area, ntfy],
        })
    }

    /// Fecha a fila, devolve a sessão ao `storaged` e solta os objetos.
    pub fn release(self, buf: &mut ostd::ipc::Buffer) {
        let _ = self.store.close_queue(buf, self.queue);
        let _ = self.store.release(buf);
        let caps = self.caps;
        let ep = self.store.ep;
        drop(self);
        for c in caps.into_iter().chain([ep]) {
            let _ = ostd::cap::delete(c);
        }
    }

    /// Pede `count` blocos a partir de `block` e espera o fim.
    fn run(&mut self, block: u64, count: u16) -> Result<(), IoError> {
        self.id += 1;
        let mut request = [0u8; 24];
        request[..8].copy_from_slice(&self.id.to_le_bytes());
        request[10..12].copy_from_slice(&count.to_le_bytes());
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
        if block < self.inicio || block >= self.inicio + self.validos {
            let resto = self.blocks.checked_sub(block).ok_or(IoError::Io)?;
            // Em sequência, ou quase: o `optfs` intercala nós da árvore com os
            // blocos de dados de um arquivo grande, e um pulo curto para a
            // frente ainda vale a janela. Sem isso, cada bloco é um pedido
            // (medido no 350M: cerca de 60 mil, contra 27 mil assim; T-866).
            let salto = block.wrapping_sub(self.proximo);
            let janela = if salto < u64::from(JANELA) { JANELA } else { 1 };
            let count = u64::from(janela).min(resto);
            if count == 0 {
                return Err(IoError::Io);
            }
            self.validos = 0;
            self.run(block, u16::try_from(count).map_err(|_| IoError::Io)?)?;
            (self.inicio, self.validos) = (block, count);
        }
        self.proximo = block + 1;
        let at = usize::try_from(block - self.inicio).map_err(|_| IoError::Io)? * BLOCK_SIZE;
        buf.copy_from_slice(&self.data.bytes()[at..at + BLOCK_SIZE]);
        Ok(())
    }

    fn write(&mut self, _block: u64, _buf: &[u8; BLOCK_SIZE]) -> Result<(), IoError> {
        Err(IoError::BadRequest)
    }

    fn flush(&mut self) -> Result<(), IoError> {
        Err(IoError::BadRequest)
    }
}
