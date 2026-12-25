//! Página de contadores do kernel (ADR 0089, itens 1 e 2; T-813).
//!
//! Um `MemoryObject` de uma página que o kernel mantém do boot ao fim e que
//! o usuário só lê: quem tem `kernel:stats` a recebe com `READ | MAP`. Tudo
//! é little-endian:
//!
//! - cabeçalho de [`HEADER_BYTES`]: `u32` [`MAGIC`], `u32` [`VERSION`] e
//!   `u32` quantidade de registros; o resto é zero;
//! - um registro de [`RECORD_BYTES`] por CPU, pelo id lógico
//!   ([`record_offset`]): `u32` sequência, `u32` ociosa (0 ou 1), `u64`
//!   tempo ocioso, `u64` tempo ligado e `u64` trocas de contexto
//!   ([`CpuStats`]).
//!
//! Só a própria CPU escreve o registro dela, ao ligar, ao entrar no ocioso e
//! ao sair dele. A sequência fica ímpar durante a escrita: quem lê copia o registro
//! entre duas leituras da sequência e recomeça se ela mudou ou é ímpar
//! ([`CpuStats::from_words`]).
//!
//! Uma CPU ocupada não escreve, então os campos dela ficam como estavam
//! quando ela saiu do ocioso. A carga entre duas leituras é o que falta ao
//! crescimento de [`CpuStats::idle_at`] para chegar ao tempo do relógio.

#[cfg(test)]
mod tests;

/// Mágico `"OCNT"` little-endian.
pub const MAGIC: u32 = u32::from_le_bytes(*b"OCNT");
/// Versão do layout.
pub const VERSION: u32 = 1;
/// Byte do mágico no cabeçalho.
pub const OFF_MAGIC: usize = 0;
/// Byte da versão no cabeçalho.
pub const OFF_VERSION: usize = 4;
/// Byte da quantidade de registros no cabeçalho.
pub const OFF_COUNT: usize = 8;
/// Bytes do cabeçalho.
pub const HEADER_BYTES: usize = 32;
/// Bytes de cada registro.
pub const RECORD_BYTES: usize = 32;
/// Palavras de 32 bits de cada registro.
pub const RECORD_WORDS: usize = RECORD_BYTES / 4;
/// Registros que cabem na página. As CPUs de id maior que o último não têm
/// contadores.
pub const MAX_RECORDS: usize = (4096 - HEADER_BYTES) / RECORD_BYTES;

/// Byte do registro da CPU `cpu`, ou `None` se ela não tem um.
#[must_use]
pub const fn record_offset(cpu: usize) -> Option<usize> {
    if cpu < MAX_RECORDS {
        Some(HEADER_BYTES + cpu * RECORD_BYTES)
    } else {
        None
    }
}

/// Os contadores de uma CPU, como estavam na última escrita dela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuStats {
    /// A CPU entrou no ocioso nessa escrita e ainda não saiu.
    pub idle: bool,
    /// Tempo ocioso acumulado, em ns, sem o período em curso.
    pub idle_ns: u64,
    /// Tempo ligado, em ns: o relógio do kernel (zero no boot) na escrita.
    /// Zero numa CPU que ainda não ligou.
    pub on_ns: u64,
    /// Trocas de contexto desde o boot.
    pub switches: u64,
}

impl CpuStats {
    /// O registro lido como palavras, ou `None` se a escrita estava no meio.
    /// Quem lê ainda confere que a sequência (`words[0]`) não mudou.
    #[must_use]
    pub const fn from_words(words: &[u32; RECORD_WORDS]) -> Option<Self> {
        if !words[0].is_multiple_of(2) {
            return None;
        }
        Some(Self {
            idle: words[1] != 0,
            idle_ns: join(words[2], words[3]),
            on_ns: join(words[4], words[5]),
            switches: join(words[6], words[7]),
        })
    }

    /// As palavras do registro com a sequência `seq`.
    #[must_use]
    pub const fn to_words(&self, seq: u32) -> [u32; RECORD_WORDS] {
        let (idle, on, sw) = (split(self.idle_ns), split(self.on_ns), split(self.switches));
        [
            seq,
            self.idle as u32,
            idle[0],
            idle[1],
            on[0],
            on[1],
            sw[0],
            sw[1],
        ]
    }

    /// Tempo ocioso até `now` (relógio do kernel, em ns), com o período em
    /// curso.
    #[must_use]
    pub const fn idle_at(&self, now: u64) -> u64 {
        if self.idle {
            self.idle_ns.saturating_add(now.saturating_sub(self.on_ns))
        } else {
            self.idle_ns
        }
    }
}

const fn join(low: u32, high: u32) -> u64 {
    low as u64 | (high as u64) << 32
}

#[allow(clippy::cast_possible_truncation, reason = "as duas metades")]
const fn split(v: u64) -> [u32; 2] {
    [v as u32, (v >> 32) as u32]
}
