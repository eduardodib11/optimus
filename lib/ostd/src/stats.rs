//! Leitura da página de contadores do kernel (ADR 0089; T-813), que chega a
//! quem tem `kernel:stats` no manifesto. O layout é o de [`kabi::stats`].

use core::sync::atomic::{Ordering, fence};

use kabi::stats::{
    CpuStats, MAGIC, MAX_RECORDS, OFF_COUNT, OFF_MAGIC, OFF_VERSION, RECORD_WORDS, VERSION,
    record_offset,
};
use kabi::vm::PAGE_SIZE;
use kabi::{Error, Handle};

use crate::vm::Mapping;

/// Leituras de um registro antes de desistir. O kernel o escreve em poucas
/// instruções; só uma CPU virtual parada no meio delas gasta mais de uma.
const TRIES: usize = 1000;

/// A página de contadores, mapeada só para leitura.
#[derive(Debug)]
pub struct Stats {
    map: Mapping,
    cpus: usize,
}

impl Stats {
    /// Mapeia a página `page` em `va` do espaço `aspace` (o do próprio
    /// processo).
    ///
    /// # Errors
    ///
    /// Os de [`Mapping::new`]; `NotSupported` se a página é de outra versão.
    pub fn new(aspace: Handle, page: Handle, va: u64) -> Result<Self, Error> {
        let map = Mapping::new(aspace, page, va, PAGE_SIZE, 0)?;
        if (map.read32(OFF_MAGIC), map.read32(OFF_VERSION)) != (Some(MAGIC), Some(VERSION)) {
            return Err(Error::NotSupported);
        }
        let count = map.read32(OFF_COUNT).unwrap_or(0);
        let cpus = usize::try_from(count).map_or(MAX_RECORDS, |n| n.min(MAX_RECORDS));
        Ok(Self { map, cpus })
    }

    /// CPUs com registro. Uma que não ligou tem `on_ns` zero.
    #[must_use]
    pub const fn cpus(&self) -> usize {
        self.cpus
    }

    /// Os contadores da CPU `cpu`, numa cópia inteira; `None` se ela não tem
    /// registro ou se a escrita dele não termina.
    #[must_use]
    pub fn cpu(&self, cpu: usize) -> Option<CpuStats> {
        if cpu >= self.cpus {
            return None;
        }
        let at = record_offset(cpu)?;
        for _ in 0..TRIES {
            let mut words = [0u32; RECORD_WORDS];
            for (i, w) in words.iter_mut().enumerate() {
                *w = self.map.read32(at + 4 * i)?;
                if i == 0 {
                    // Os campos só depois da sequência.
                    fence(Ordering::Acquire);
                }
            }
            fence(Ordering::Acquire);
            if self.map.read32(at) == Some(words[0])
                && let Some(s) = CpuStats::from_words(&words)
            {
                return Some(s);
            }
            crate::thread::yield_now();
        }
        None
    }
}
