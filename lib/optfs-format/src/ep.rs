//! Tabela de sais de época (ADR 0093, item 2): 6 blocos a partir do bloco 4,
//! com cópia a partir do 10.

use crate::{BLOCK_SIZE, Error, all_zero, rd_u32};

/// `"OPTFSEP1"`.
pub const EP_MAGIC: [u8; 8] = *b"OPTFSEP1";
/// Onde começa o HMAC-SHA-256 dos bytes anteriores.
pub const EP_MAC_OFFSET: usize = BLOCK_SIZE - 32;
/// Primeiro bloco da tabela.
pub const EPOCH_PRIMARY: u64 = 4;
/// Primeiro bloco da cópia.
pub const EPOCH_COPY: u64 = 10;
/// Blocos da tabela.
pub const EPOCH_BLOCKS: u32 = 6;
/// Sais por bloco.
pub const SALTS_PER_BLOCK: usize = 126;
/// Bytes de um sal.
pub const SALT_LEN: usize = 32;
/// Épocas que a tabela guarda.
pub const MAX_EPOCHS: u32 = EPOCH_BLOCKS * 126;

const SALTS_AT: usize = 32;

/// Um bloco da tabela. O sal `i` é o da época `index * 126 + i + 1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EpochBlock {
    /// UUID do volume.
    pub uuid: [u8; 16],
    /// Posição do bloco na tabela (0 a 5).
    pub index: u32,
    /// Sais usados neste bloco (0 a 126).
    pub count: u32,
    /// Os sais; os de `count` em diante são zero.
    pub salts: [[u8; SALT_LEN]; SALTS_PER_BLOCK],
}

impl EpochBlock {
    /// Serializa em um bloco, com o HMAC zerado (como o cabeçalho).
    #[must_use]
    pub fn encode(&self) -> [u8; BLOCK_SIZE] {
        let mut b = [0u8; BLOCK_SIZE];
        b[0..8].copy_from_slice(&EP_MAGIC);
        b[8..24].copy_from_slice(&self.uuid);
        b[24..28].copy_from_slice(&self.index.to_le_bytes());
        b[28..32].copy_from_slice(&self.count.to_le_bytes());
        for (d, s) in b[SALTS_AT..].chunks_exact_mut(SALT_LEN).zip(&self.salts) {
            d.copy_from_slice(s);
        }
        b
    }

    /// Lê um bloco da tabela. O HMAC fica para o chamador.
    ///
    /// # Errors
    /// [`Error::BadLen`], [`Error::BadMagic`], [`Error::BadField`] ou
    /// [`Error::Reserved`].
    pub fn decode(b: &[u8]) -> Result<Self, Error> {
        if b.len() != BLOCK_SIZE {
            return Err(Error::BadLen);
        }
        if b[0..8] != EP_MAGIC {
            return Err(Error::BadMagic);
        }
        let (index, count) = (rd_u32(b, 24), rd_u32(b, 28));
        if index >= EPOCH_BLOCKS || count as usize > SALTS_PER_BLOCK {
            return Err(Error::BadField);
        }
        let free = SALTS_AT + count as usize * SALT_LEN;
        if !all_zero(&b[free..EP_MAC_OFFSET]) {
            return Err(Error::Reserved);
        }
        let mut salts = [[0u8; SALT_LEN]; SALTS_PER_BLOCK];
        for (d, s) in salts.iter_mut().zip(b[SALTS_AT..].chunks_exact(SALT_LEN)) {
            d.copy_from_slice(s);
        }
        Ok(Self {
            uuid: b[8..24].try_into().map_err(|_| Error::BadLen)?,
            index,
            count,
            salts,
        })
    }
}
