//! Cabeçalho do volume (ADR 0053, item 3; ADR 0093, item 1).

use crate::{BLOCK_SIZE, Error, all_zero, rd_u32};

/// `"OPTFSVH1"`.
pub const VH_MAGIC: [u8; 8] = *b"OPTFSVH1";
/// Versão do formato.
pub const VH_VERSION: u32 = 1;
/// Onde começa o HMAC-SHA-256 dos bytes anteriores.
pub const VH_MAC_OFFSET: usize = BLOCK_SIZE - 32;
/// Bytes de um keyslot (`optcrypt::keyring::Slot`).
pub const KEYSLOT_LEN: usize = 101;
/// Keyslots que o cabeçalho guarda.
pub const MAX_KEYSLOTS: usize = 8;

const SLOTS_AT: usize = 32;
/// Modo de integridade: só AEAD.
const INTEGRITY_AEAD: u8 = 1;

/// AEAD do volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderAead {
    /// ChaCha20-Poly1305.
    ChaCha20Poly1305 = 0,
    /// AES-256-GCM.
    Aes256Gcm = 1,
}

/// Cabeçalho decodificado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeHeader {
    /// AEAD do volume.
    pub aead: HeaderAead,
    /// UUID do volume.
    pub uuid: [u8; 16],
    /// Os 8 keyslots; os de `used` em diante são zero.
    pub keyslots: [[u8; KEYSLOT_LEN]; MAX_KEYSLOTS],
    /// Quantos keyslots valem (1 a 8).
    pub used: u8,
}

impl VolumeHeader {
    /// Serializa em um bloco, com o HMAC zerado. Quem tem a `K_cab` calcula o
    /// HMAC sobre `block[..VH_MAC_OFFSET]` e o grava no resto.
    #[must_use]
    pub fn encode(&self) -> [u8; BLOCK_SIZE] {
        let mut b = [0u8; BLOCK_SIZE];
        b[0..8].copy_from_slice(&VH_MAGIC);
        b[8..12].copy_from_slice(&VH_VERSION.to_le_bytes());
        b[12] = self.aead as u8;
        b[13] = INTEGRITY_AEAD;
        b[14] = self.used;
        b[16..32].copy_from_slice(&self.uuid);
        for (d, s) in b[SLOTS_AT..]
            .chunks_exact_mut(KEYSLOT_LEN)
            .zip(&self.keyslots)
        {
            d.copy_from_slice(s);
        }
        b
    }

    /// Lê um cabeçalho. O HMAC fica para o chamador, depois do desbloqueio
    /// (ver [`VolumeHeader::encode`]).
    ///
    /// # Errors
    /// [`Error::BadLen`], [`Error::BadMagic`], [`Error::BadVersion`],
    /// [`Error::Reserved`] ou [`Error::BadField`].
    pub fn decode(b: &[u8]) -> Result<Self, Error> {
        if b.len() != BLOCK_SIZE {
            return Err(Error::BadLen);
        }
        if b[0..8] != VH_MAGIC {
            return Err(Error::BadMagic);
        }
        if rd_u32(b, 8) != VH_VERSION {
            return Err(Error::BadVersion);
        }
        let aead = match b[12] {
            0 => HeaderAead::ChaCha20Poly1305,
            1 => HeaderAead::Aes256Gcm,
            _ => return Err(Error::BadField),
        };
        let used = b[14];
        if b[13] != INTEGRITY_AEAD || used == 0 || usize::from(used) > MAX_KEYSLOTS {
            return Err(Error::BadField);
        }
        let free = SLOTS_AT + usize::from(used) * KEYSLOT_LEN;
        if b[15] != 0 || !all_zero(&b[free..VH_MAC_OFFSET]) {
            return Err(Error::Reserved);
        }
        let mut keyslots = [[0u8; KEYSLOT_LEN]; MAX_KEYSLOTS];
        for (d, s) in keyslots
            .iter_mut()
            .zip(b[SLOTS_AT..].chunks_exact(KEYSLOT_LEN))
        {
            d.copy_from_slice(s);
        }
        Ok(Self {
            aead,
            uuid: b[16..32].try_into().map_err(|_| Error::BadLen)?,
            keyslots,
            used,
        })
    }
}
