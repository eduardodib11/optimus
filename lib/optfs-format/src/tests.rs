#![allow(clippy::many_single_char_names)]

use super::*;

/// Resumo de teste (não é SHA-256): só precisa mudar quando a entrada muda.
struct Fake;
impl Sha256 for Fake {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        let mut out = [0u8; 32];
        for (i, b) in data.iter().enumerate() {
            let s = &mut out[i % 32];
            *s = s
                .wrapping_mul(31)
                .wrapping_add(*b)
                .wrapping_add(i.to_le_bytes()[0]);
        }
        out
    }
}

fn ptr() -> BlockPtr {
    BlockPtr {
        addr: 77,
        birth: 9,
        logical: 5000,
        physical: 8192,
        level: 2,
        kind: PtrKind::Data,
        compression: Compression::Lz4,
        integrity: Integrity::Aead,
        nonce: [7; 12],
        auth: {
            let mut a = [0u8; 32];
            a[..16].fill(0xab);
            a
        },
    }
}

fn sb() -> Superblock {
    Superblock {
        uuid: [3; 16],
        txg: 41,
        integrity: Integrity::Hash,
        root: BlockPtr {
            integrity: Integrity::Hash,
            nonce: [0; 12],
            ..ptr()
        },
        volume_blocks: 1 << 20,
        epochs: 2,
        free_blocks: 1000,
    }
}

#[test]
fn ponteiro_ida_e_volta() {
    let p = ptr();
    assert_eq!(BlockPtr::decode(&p.encode()), Ok(p));
    assert!(BlockPtr::null().is_null());
    assert_eq!(
        BlockPtr::decode(&BlockPtr::null().encode()),
        Ok(BlockPtr::null())
    );
    assert!(!p.is_null());
}

#[test]
fn ponteiro_recusa_lixo() {
    let mut b = ptr().encode();
    assert_eq!(BlockPtr::decode(&b[..71]), Err(Error::BadLen));
    b[21] = 1; // físico não múltiplo de 4 KiB
    assert_eq!(BlockPtr::decode(&b), Err(Error::BadField));
    let mut b = ptr().encode();
    b[18] = 0xff; // lógico acima de 128 KiB
    assert_eq!(BlockPtr::decode(&b), Err(Error::BadField));
    let mut b = ptr().encode();
    b[25] = 9; // tipo de bloco desconhecido
    assert_eq!(BlockPtr::decode(&b), Err(Error::BadField));
    let mut b = ptr().encode();
    b[60] = 1; // tag AEAD com bytes finais sujos
    assert_eq!(BlockPtr::decode(&b), Err(Error::Reserved));
    let mut p = ptr();
    p.integrity = Integrity::Hash;
    assert_eq!(BlockPtr::decode(&p.encode()), Err(Error::Reserved)); // nonce no modo hash
}

#[test]
fn superbloco_ida_e_volta() {
    let s = sb();
    let b = s.encode(&Fake);
    assert_eq!(Superblock::decode(&b, &Fake), Ok(s));
}

#[test]
fn superbloco_rasgado_e_recusado() {
    let b = sb().encode(&Fake);
    // Qualquer byte alterado antes do SHA-256 falha na conferência.
    for at in [0usize, 9, 33, 60, 130, 500, SB_SHA_OFFSET - 1] {
        let mut c = b;
        c[at] ^= 1;
        assert!(Superblock::decode(&c, &Fake).is_err(), "byte {at}");
    }
    let mut c = b;
    c[SB_SHA_OFFSET] ^= 1;
    assert_eq!(Superblock::decode(&c, &Fake), Err(Error::BadChecksum));
    assert_eq!(Superblock::decode(&b[..100], &Fake), Err(Error::BadLen));
    // Bloco de zeros (nunca gravado).
    assert_eq!(
        Superblock::decode(&[0; BLOCK_SIZE], &Fake),
        Err(Error::BadMagic)
    );
}

#[test]
fn superbloco_recusa_campos_fora_do_dominio() {
    let mut s = sb();
    s.free_blocks = s.volume_blocks + 1;
    assert_eq!(
        Superblock::decode(&s.encode(&Fake), &Fake),
        Err(Error::BadField)
    );
    let mut s = sb();
    s.volume_blocks = 4;
    assert_eq!(
        Superblock::decode(&s.encode(&Fake), &Fake),
        Err(Error::BadField)
    );
}

#[test]
fn no_e_chave() {
    let h = NodeHeader {
        level: 1,
        count: 40,
        tree: 5,
        txg: 8,
        addr: 99,
    };
    assert_eq!(NodeHeader::decode(&h.encode()), Ok(h));
    let mut b = h.encode();
    b[0] = 0;
    assert_eq!(NodeHeader::decode(&b), Err(Error::BadMagic));
    let mut b = h.encode();
    b[40] = 1;
    assert_eq!(NodeHeader::decode(&b), Err(Error::Reserved));
    assert_eq!(NodeHeader::decode(&b[..10]), Err(Error::BadLen));

    let k = Key {
        object: 4,
        kind: KeyKind::Extent,
        offset: 4096,
    };
    assert_eq!(Key::decode(&k.encode()), Ok(k));
    let mut b = k.encode();
    b[8] = 7;
    assert_eq!(Key::decode(&b), Err(Error::BadField));
    // Ordem lexicográfica: objeto, tipo, deslocamento.
    let a = Key {
        object: 4,
        kind: KeyKind::Inode,
        offset: 99,
    };
    let c = Key {
        object: 4,
        kind: KeyKind::Dirent,
        offset: 0,
    };
    let d = Key {
        object: 5,
        kind: KeyKind::Inode,
        offset: 0,
    };
    assert!(a < c && c < k && k < d);
}

fn vh() -> VolumeHeader {
    let mut slots = [[0u8; KEYSLOT_LEN]; MAX_KEYSLOTS];
    slots[0] = [1; KEYSLOT_LEN];
    slots[1] = [2; KEYSLOT_LEN];
    VolumeHeader {
        aead: HeaderAead::Aes256Gcm,
        uuid: [9; 16],
        keyslots: slots,
        used: 2,
    }
}

#[test]
fn cabecalho_do_volume_segue_a_tabela_da_adr_0093() {
    let b = vh().encode();
    assert_eq!(&b[0..8], b"OPTFSVH1");
    assert_eq!(b[8..12], 1u32.to_le_bytes());
    assert_eq!(b[12..16], [1, 1, 2, 0]);
    assert_eq!(b[16..32], [9; 16]);
    assert_eq!(b[32..133], [1; 101]);
    assert_eq!(b[133..234], [2; 101]);
    assert!(b[234..].iter().all(|x| *x == 0));
    assert_eq!(VH_MAC_OFFSET, 4064);
    assert_eq!(VolumeHeader::decode(&b), Ok(vh()));
}

#[test]
fn cabecalho_do_volume_recusa_o_que_nao_conhece() {
    let ruim = |at: usize, v: u8| {
        let mut b = vh().encode();
        b[at] = v;
        VolumeHeader::decode(&b).unwrap_err()
    };
    assert_eq!(ruim(0, b'X'), Error::BadMagic);
    assert_eq!(ruim(8, 2), Error::BadVersion);
    assert_eq!(ruim(12, 2), Error::BadField);
    assert_eq!(ruim(13, 0), Error::BadField);
    assert_eq!(ruim(14, 0), Error::BadField);
    assert_eq!(ruim(14, 9), Error::BadField);
    assert_eq!(ruim(15, 1), Error::Reserved);
    // Keyslot além dos usados e a área depois dos 8.
    assert_eq!(ruim(32 + 2 * 101, 1), Error::Reserved);
    assert_eq!(ruim(840, 1), Error::Reserved);
    assert_eq!(ruim(4063, 1), Error::Reserved);
    assert_eq!(VolumeHeader::decode(&[0; 100]), Err(Error::BadLen));
}

fn epochs() -> EpochBlock {
    let mut e = EpochBlock {
        uuid: [9; 16],
        index: 2,
        count: 2,
        salts: [[0; SALT_LEN]; SALTS_PER_BLOCK],
    };
    e.salts[0] = [3; 32];
    e.salts[1] = [4; 32];
    e
}

#[test]
fn bloco_de_epocas_segue_a_tabela_da_adr_0093() {
    let b = epochs().encode();
    assert_eq!(&b[0..8], b"OPTFSEP1");
    assert_eq!(b[8..24], [9; 16]);
    assert_eq!(b[24..28], 2u32.to_le_bytes());
    assert_eq!(b[28..32], 2u32.to_le_bytes());
    assert_eq!(b[32..64], [3; 32]);
    assert_eq!(b[64..96], [4; 32]);
    assert!(b[96..].iter().all(|x| *x == 0));
    assert_eq!(EpochBlock::decode(&b), Ok(epochs()));
    assert_eq!((SALTS_PER_BLOCK, EPOCH_BLOCKS, MAX_EPOCHS), (126, 6, 756));
    assert_eq!((EPOCH_PRIMARY, EPOCH_COPY), (4, 10));
}

#[test]
fn bloco_de_epocas_recusa_contagem_ou_indice_fora_do_limite() {
    let ruim = |at: usize, v: u8| {
        let mut b = epochs().encode();
        b[at] = v;
        EpochBlock::decode(&b).unwrap_err()
    };
    assert_eq!(ruim(0, b'X'), Error::BadMagic);
    assert_eq!(ruim(24, 6), Error::BadField);
    assert_eq!(ruim(28, 127), Error::BadField);
    // Sal além da contagem.
    assert_eq!(ruim(96, 1), Error::Reserved);
    assert_eq!(EpochBlock::decode(&[0; 100]), Err(Error::BadLen));
}
