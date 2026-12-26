//! Montagem de um volume cifrado (ADR 0052, item 6; ADR 0093): confere os
//! HMACs do cabeçalho, do superbloco e da tabela de épocas com a `K_cab` e
//! devolve o superbloco e a cifra. Criar e gravar ficam em [`crate::Store`].

use alloc::boxed::Box;
use alloc::vec::Vec;

use optcrypt::block::{Algo, SALT_LEN};
use optcrypt::hmac::{hmac_sha256, verify};
use optcrypt::secret::Secret;
use optfs_format::{
    BLOCK_SIZE, EPOCH_BLOCKS, EPOCH_COPY, EPOCH_PRIMARY, EpochBlock, HeaderAead, Integrity,
    MAX_EPOCHS, Sha256, Superblock, VH_MAC_OFFSET, VolumeHeader,
};

use crate::txg::mount_with;
use crate::{BlockIo, IoError, VolumeCipher};

// Cabeçalho, superbloco e tabela de épocas guardam o HMAC no mesmo lugar.
const MAC_AT: usize = VH_MAC_OFFSET;
const PER_BLOCK: u32 = MAX_EPOCHS / EPOCH_BLOCKS;
const _: () = assert!(MAC_AT == optfs_format::EP_MAC_OFFSET);
const _: () = assert!(MAC_AT == optfs_format::SB_HMAC_OFFSET);

/// Chaves que o `keyd` entrega para montar.
pub struct VolumeKeys {
    /// `K_cab`: HMAC do cabeçalho, do superbloco e da tabela de épocas.
    pub header: Secret<32>,
    /// `K_meta`: nós.
    pub meta: Secret<32>,
    /// `K_ds` do dataset montado: dados.
    pub data: Secret<32>,
}

/// Volume montado.
pub struct Volume {
    /// Superbloco em vigor.
    pub sb: Superblock,
    /// Cifra com todas as épocas usadas, para o [`crate::Tx`]. Só abre: selar
    /// pede uma época nova (ADR 0093).
    pub cipher: VolumeCipher,
    /// O outro superbloco está inválido (ADR 0052, item 6).
    pub other_invalid: bool,
    /// `K_cab`, para quem for gravar.
    pub header: Secret<32>,
}

/// Por que o volume não monta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeError {
    /// O disco não respondeu.
    Io(IoError),
    /// Nenhum cabeçalho válido, ou o HMAC não confere (chave errada).
    Header,
    /// Nenhum superbloco cifrado e autêntico deste volume.
    Superblock,
    /// Um bloco usado da tabela de épocas falha no principal e na cópia.
    Epochs,
    /// O AEAD do volume não roda nesta CPU.
    Unsupported,
}

/// Grava no fim de `block` o HMAC-SHA-256 com `K_cab` dos bytes anteriores.
pub fn sign(block: &mut [u8; BLOCK_SIZE], k_cab: &[u8; 32]) {
    let mac = hmac_sha256(k_cab, &block[..MAC_AT]);
    block[MAC_AT..].copy_from_slice(&mac);
}

pub(crate) fn signed(block: &[u8; BLOCK_SIZE], k_cab: &[u8; 32]) -> bool {
    verify(k_cab, &block[..MAC_AT], &block[MAC_AT..])
}

pub(crate) fn block(io: &mut impl BlockIo, at: u64) -> Result<Box<[u8; BLOCK_SIZE]>, IoError> {
    let mut b = Box::new([0; BLOCK_SIZE]);
    io.read(at, &mut b)?;
    Ok(b)
}

/// Primeiro cabeçalho que `accept` aceita: o do bloco 0, senão a cópia.
fn header_where(
    io: &mut impl BlockIo,
    accept: impl Fn(&[u8; BLOCK_SIZE], &VolumeHeader) -> bool,
) -> Result<VolumeHeader, VolumeError> {
    let mut failed = None;
    for at in [0, io.blocks().saturating_sub(1)] {
        match block(io, at) {
            Ok(b) => {
                if let Ok(h) = VolumeHeader::decode(&b[..])
                    && accept(&b, &h)
                {
                    return Ok(h);
                }
            }
            Err(e) => failed = Some(e),
        }
    }
    Err(failed.map_or(VolumeError::Header, VolumeError::Io))
}

/// Cabeçalhos que decodificam, o do bloco 0 antes do da cópia, ainda sem
/// conferir o HMAC: deles saem o UUID e os keyslots que o `keyd` abre. A cópia
/// só entra se difere, porque um bit trocado num keyslot do bloco 0 passa na
/// decodificação.
///
/// # Errors
/// [`VolumeError::Header`] ou [`VolumeError::Io`].
pub fn read_headers(io: &mut impl BlockIo) -> Result<Vec<VolumeHeader>, VolumeError> {
    let (mut found, mut failed) = (Vec::new(), None);
    for at in [0, io.blocks().saturating_sub(1)] {
        match block(io, at) {
            Ok(b) => {
                if let Ok(h) = VolumeHeader::decode(&b[..])
                    && !found.contains(&h)
                {
                    found.push(h);
                }
            }
            Err(e) => failed = Some(e),
        }
    }
    if found.is_empty() {
        return Err(failed.map_or(VolumeError::Header, VolumeError::Io));
    }
    Ok(found)
}

/// O AEAD que o cabeçalho diz usar.
pub(crate) const fn algo_of(aead: HeaderAead) -> Algo {
    match aead {
        HeaderAead::ChaCha20Poly1305 => Algo::ChaCha20Poly1305,
        HeaderAead::Aes256Gcm => Algo::Aes256Gcm,
    }
}

/// Bloco `index` da tabela de épocas, com pelo menos `need` sais.
pub(crate) fn epoch_block(
    io: &mut impl BlockIo,
    k_cab: &[u8; 32],
    uuid: [u8; 16],
    index: u32,
    need: u32,
) -> Result<EpochBlock, VolumeError> {
    for base in [EPOCH_PRIMARY, EPOCH_COPY] {
        let Ok(b) = block(io, base + u64::from(index)) else {
            continue;
        };
        if !signed(&b, k_cab) {
            continue;
        }
        if let Ok(e) = EpochBlock::decode(&b[..])
            && e.uuid == uuid
            && e.index == index
            && e.count >= need
        {
            return Ok(e);
        }
    }
    Err(VolumeError::Epochs)
}

/// Monta o volume `uuid` para ler o dataset `dataset`.
///
/// # Errors
/// Ver [`VolumeError`].
pub fn mount_volume(
    io: &mut impl BlockIo,
    h: &impl Sha256,
    uuid: [u8; 16],
    dataset: u64,
    keys: VolumeKeys,
) -> Result<Volume, VolumeError> {
    let k_cab = keys.header.expose();
    let header = header_where(io, |b, hd| hd.uuid == uuid && signed(b, k_cab))?;
    let algo = algo_of(header.aead);
    let mounted = mount_with(io, h, |b| signed(b, k_cab)).map_err(|e| match e {
        IoError::Integrity => VolumeError::Superblock,
        e => VolumeError::Io(e),
    })?;
    let sb = mounted.sb;
    // Um superbloco sem cifra ou de outro volume não é deste cabeçalho.
    if sb.uuid != uuid
        || sb.integrity != Integrity::Aead
        || sb.epochs == 0
        || sb.epochs > MAX_EPOCHS
    {
        return Err(VolumeError::Superblock);
    }
    let salt = |io: &mut _, index: u32| {
        let need = (sb.epochs - index * PER_BLOCK).min(PER_BLOCK);
        epoch_block(io, k_cab, uuid, index, need).map(|e| (e, need))
    };
    let (first, _) = salt(io, 0)?;
    let first_salt: [u8; SALT_LEN] = first.salts[0];
    let mut cipher = VolumeCipher::new(algo, uuid, dataset, keys.meta, keys.data, 1, &first_salt)
        .map_err(|_| VolumeError::Unsupported)?;
    for index in 0..sb.epochs.div_ceil(PER_BLOCK) {
        let (table, need) = salt(io, index)?;
        for (i, s) in (0..need).zip(&table.salts) {
            cipher
                .add_epoch(index * PER_BLOCK + i + 1, s)
                .map_err(|_| VolumeError::Unsupported)?;
        }
    }
    cipher.seal_off();
    Ok(Volume {
        sb,
        cipher,
        other_invalid: mounted.other_invalid,
        header: keys.header,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::cast_possible_truncation)]

    use optcrypt::block::Algo;
    use optcrypt::secret::Secret;
    use optfs_format::{
        BLOCK_SIZE, BlockPtr, EPOCH_BLOCKS, EPOCH_COPY, EPOCH_PRIMARY, EpochBlock, HeaderAead,
        Integrity, KEYSLOT_LEN, MAX_KEYSLOTS, PtrKind, SALTS_PER_BLOCK, SUPERBLOCKS, Sha256,
        Superblock, VolumeHeader,
    };

    use super::{VolumeError, VolumeKeys, mount_volume, read_headers, sign};
    use crate::sim::Sim;
    use crate::{Allocator, BlockCipher, BlockIo, Fs, Tx, VolumeCipher};

    struct Sha;
    impl Sha256 for Sha {
        fn sha256(&self, data: &[u8]) -> [u8; 32] {
            optcrypt::sha256::hash(data)
        }
    }

    const N: u64 = 256;
    const CAB: [u8; 32] = [1; 32];
    const NOME: [u8; 32] = [4; 32];
    const UUID: [u8; 16] = [9; 16];

    fn secret(v: u8) -> Secret<32> {
        Secret::take(&mut [v; 32])
    }

    fn keys() -> VolumeKeys {
        VolumeKeys {
            header: secret(1),
            meta: secret(2),
            data: secret(3),
        }
    }

    fn salt(epoch: u32) -> [u8; 32] {
        let mut s = [7; 32];
        s[..4].copy_from_slice(&epoch.to_le_bytes());
        s
    }

    fn gravar(d: &mut Sim, at: u64, mut b: [u8; BLOCK_SIZE]) {
        sign(&mut b, &CAB);
        d.write(at, &b).unwrap();
    }

    fn superbloco(txg: u64, root: BlockPtr, epochs: u32) -> Superblock {
        Superblock {
            uuid: UUID,
            txg,
            integrity: Integrity::Aead,
            root,
            volume_blocks: N,
            epochs,
            free_blocks: N,
        }
    }

    /// Volume com `a.txt` (`conteudo`) gravado na época `epochs`, no txg 2.
    fn volume(epochs: u32) -> Sim {
        let mut d = Sim::new(N as usize);
        let header = VolumeHeader {
            aead: HeaderAead::ChaCha20Poly1305,
            uuid: UUID,
            keyslots: [[0; KEYSLOT_LEN]; MAX_KEYSLOTS],
            used: 1,
        };
        for at in [0, N - 1] {
            gravar(&mut d, at, header.encode());
        }
        for index in 0..EPOCH_BLOCKS {
            let first = index * SALTS_PER_BLOCK as u32;
            let count = epochs.saturating_sub(first).min(SALTS_PER_BLOCK as u32);
            let mut e = EpochBlock {
                uuid: UUID,
                index,
                count,
                salts: [[0; 32]; SALTS_PER_BLOCK],
            };
            for i in 0..count {
                e.salts[i as usize] = salt(first + i + 1);
            }
            for base in [EPOCH_PRIMARY, EPOCH_COPY] {
                gravar(&mut d, base + u64::from(index), e.encode());
            }
        }
        let first = superbloco(1, BlockPtr::null(), epochs);
        gravar(&mut d, SUPERBLOCKS[1], first.encode(&Sha));
        let mut cipher = VolumeCipher::new(
            Algo::ChaCha20Poly1305,
            UUID,
            1,
            secret(2),
            secret(3),
            epochs,
            &salt(epochs),
        )
        .unwrap();
        let mut al = Allocator::new(N);
        let mut tx = Tx::new(&mut d, &Sha, &mut al, 2, 1).with_cipher(&mut cipher);
        let mut fs = Fs::create(&mut tx, NOME).unwrap();
        let a = fs.create_file(&mut tx, 1, "a.txt").unwrap();
        fs.write(&mut tx, a, 0, b"conteudo").unwrap();
        let sb = tx.commit(&first, superbloco(2, fs.root, epochs)).unwrap();
        gravar(&mut d, SUPERBLOCKS[0], sb.encode(&Sha));
        d.flush().unwrap();
        d
    }

    fn ler(d: &mut Sim) -> Result<alloc::vec::Vec<u8>, VolumeError> {
        let mut v = mount_volume(d, &Sha, UUID, 1, keys())?;
        let mut al = Allocator::new(N);
        let mut tx = Tx::new(d, &Sha, &mut al, v.sb.txg + 1, 1).with_cipher(&mut v.cipher);
        let fs = Fs::from_root(v.sb.root, NOME);
        let a = fs.lookup(&mut tx, 1, "a.txt").unwrap().unwrap().0;
        Ok(fs.read(&mut tx, a, 0, 100).unwrap())
    }

    fn estragar(d: &mut Sim, at: u64) {
        let mut b = [0; BLOCK_SIZE];
        d.read(at, &mut b).unwrap();
        b[100] ^= 1;
        d.write(at, &b).unwrap();
    }

    #[test]
    fn monta_e_le_o_que_foi_gravado() {
        assert_eq!(ler(&mut volume(1)).unwrap(), b"conteudo");
    }

    #[test]
    fn le_sais_do_segundo_bloco_da_tabela() {
        assert_eq!(ler(&mut volume(130)).unwrap(), b"conteudo");
    }

    #[test]
    fn cabecalho_para_os_keyslots_vem_da_copia_se_o_principal_sumiu() {
        let mut d = volume(1);
        // Iguais: um só, para a senha não ser pedida duas vezes.
        assert_eq!(read_headers(&mut d).unwrap().len(), 1);
        d.write(0, &[0; BLOCK_SIZE]).unwrap();
        assert_eq!(read_headers(&mut d).unwrap()[0].uuid, UUID);
        assert_eq!(ler(&mut d).unwrap(), b"conteudo");
        d.write(N - 1, &[0; BLOCK_SIZE]).unwrap();
        assert_eq!(read_headers(&mut d), Err(VolumeError::Header));
    }

    #[test]
    fn keyslot_trocado_no_principal_ainda_oferece_o_da_copia() {
        let mut d = volume(1);
        let good = read_headers(&mut d).unwrap()[0];
        let mut bad = good;
        bad.keyslots[0][0] ^= 1;
        // Decodifica bem; só o HMAC, que pede a chave, o acusaria.
        d.write(0, &bad.encode()).unwrap();
        assert_eq!(read_headers(&mut d).unwrap(), [bad, good]);
        assert_eq!(ler(&mut d).unwrap(), b"conteudo");
    }

    #[test]
    fn a_cifra_da_montagem_nao_sela() {
        let mut d = volume(1);
        let mut v = mount_volume(&mut d, &Sha, UUID, 1, keys()).unwrap();
        // Selar pede uma época nova (ADR 0093): a primeira escrita pela cifra
        // da montagem repetiria o nonce da época 1.
        let mut b = [0; BLOCK_SIZE];
        assert!(v.cipher.seal(PtrKind::Data, 9, 3, &mut b).is_err());
    }

    #[test]
    fn avisa_que_o_outro_superbloco_nao_vale() {
        let mut d = volume(1);
        assert!(
            !mount_volume(&mut d, &Sha, UUID, 1, keys())
                .unwrap()
                .other_invalid
        );
        estragar(&mut d, SUPERBLOCKS[1]);
        assert!(
            mount_volume(&mut d, &Sha, UUID, 1, keys())
                .unwrap()
                .other_invalid
        );
    }

    #[test]
    fn chave_errada_ou_cabecalho_adulterado_nos_dois_nao_monta() {
        let mut d = volume(1);
        let mut k = keys();
        k.header = secret(8);
        assert_eq!(
            mount_volume(&mut d, &Sha, UUID, 1, k).err(),
            Some(VolumeError::Header)
        );
        estragar(&mut d, 0);
        estragar(&mut d, N - 1);
        assert_eq!(ler(&mut d), Err(VolumeError::Header));
    }

    #[test]
    fn copia_da_tabela_de_epocas_vale_quando_o_principal_falha() {
        let mut d = volume(1);
        estragar(&mut d, EPOCH_PRIMARY);
        assert_eq!(ler(&mut d).unwrap(), b"conteudo");
        estragar(&mut d, EPOCH_COPY);
        assert_eq!(ler(&mut d), Err(VolumeError::Epochs));
    }

    #[test]
    fn superbloco_com_hmac_errado_nao_vale() {
        let mut d = volume(1);
        // Adultera o HMAC do de maior txg: vale o anterior, ainda vazio.
        let mut b = [0; BLOCK_SIZE];
        d.read(SUPERBLOCKS[0], &mut b).unwrap();
        b[BLOCK_SIZE - 1] ^= 1;
        d.write(SUPERBLOCKS[0], &b).unwrap();
        let v = mount_volume(&mut d, &Sha, UUID, 1, keys()).unwrap();
        assert_eq!(v.sb.txg, 1);
        estragar(&mut d, SUPERBLOCKS[1]);
        assert_eq!(ler(&mut d), Err(VolumeError::Superblock));
    }

    #[test]
    fn superbloco_sem_cifra_ou_com_epocas_fora_do_limite_e_recusado() {
        for (integrity, epochs) in [
            (Integrity::Hash, 1),
            (Integrity::Aead, 0),
            (Integrity::Aead, 757),
        ] {
            let mut d = volume(1);
            let mut sb = superbloco(3, BlockPtr::null(), epochs);
            sb.integrity = integrity;
            gravar(&mut d, SUPERBLOCKS[1], sb.encode(&Sha));
            assert_eq!(ler(&mut d), Err(VolumeError::Superblock), "{epochs}");
        }
    }
}
