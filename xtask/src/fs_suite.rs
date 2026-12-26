//! Cenários de arquivos (T-814): o `fscli` conversa com o `optfs`, primeiro
//! com a `data` em branco (volume trancado) e depois com um volume cifrado que
//! o próprio `xtask` grava nela.

#![allow(clippy::cast_possible_truncation)]

use std::sync::atomic::Ordering;

use optcrypt::block::Algo;
use optcrypt::keyring::{self, Slot, VolumeKeys};
use optcrypt::secret::Secret;
use optfs::{Allocator, BlockIo, Fs, IoError, Tx, VolumeCipher, sign};
use optfs_format::{
    BlockPtr, EPOCH_COPY, EPOCH_PRIMARY, EpochBlock, HeaderAead, Integrity, KEYSLOT_LEN,
    MAX_KEYSLOTS, SALTS_PER_BLOCK, SUPERBLOCKS, Superblock, VolumeHeader,
};

use crate::{
    Bootfs, CONSOLE_MODE, DISK_FS, DISK_MODE, DISK_PARTS, HostSha, Options, Result, SCENARIOS,
    Scenario, TEST_PASSWORD, boot_scenario, build_test,
};

const BLOCK: usize = 4096;
const UUID: [u8; 16] = [0x5A; 16];
const EPOCH_SALT: [u8; 32] = [0x21; 32];
/// Custo mínimo do Argon2id, o que a imagem de teste do `keyd` também usa.
const M_KIB: u32 = 32;

/// Partição na memória, gravável.
struct Image<'a>(&'a mut [u8]);

impl BlockIo for Image<'_> {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK) as u64
    }

    fn read(&mut self, block: u64, buf: &mut [u8; BLOCK]) -> std::result::Result<(), IoError> {
        let at = usize::try_from(block).map_err(|_| IoError::Io)? * BLOCK;
        buf.copy_from_slice(self.0.get(at..at + BLOCK).ok_or(IoError::Io)?);
        Ok(())
    }

    fn write(&mut self, block: u64, buf: &[u8; BLOCK]) -> std::result::Result<(), IoError> {
        let at = usize::try_from(block).map_err(|_| IoError::Io)? * BLOCK;
        self.0
            .get_mut(at..at + BLOCK)
            .ok_or(IoError::Io)?
            .copy_from_slice(buf);
        Ok(())
    }

    fn flush(&mut self) -> std::result::Result<(), IoError> {
        Ok(())
    }
}

/// O byte `i` de `grande.bin` (o `fscli` confere o mesmo).
fn pattern(i: usize) -> u8 {
    (i % 251) as u8
}

fn erro<E: std::fmt::Debug>(e: E) -> String {
    format!("gravando o volume de teste: {e:?}")
}

/// O keyslot da senha de teste para a `master`.
fn password_slot(master: &Secret<32>) -> Result<Slot> {
    let shell = Slot {
        kind: keyring::KIND_PASSWORD,
        algo: Algo::ChaCha20Poly1305,
        m_kib: M_KIB,
        t: 1,
        salt: [0x31; 32],
        nonce: [0x32; 12],
        wrapped: [0; 32],
        tag: [0; 16],
    };
    let mut work = vec![[0u64; 128]; shell.work_blocks()];
    let kek = keyring::kek_password(TEST_PASSWORD.as_bytes(), &shell, &mut work).map_err(erro)?;
    keyring::wrap(
        shell.algo,
        master,
        &kek,
        &UUID,
        0,
        shell.kind,
        shell.m_kib,
        shell.t,
        shell.salt,
        shell.nonce,
    )
    .map_err(erro)
}

/// Grava o volume de teste na `data` do disco `image`.
pub fn seed_disk(image: &mut [u8]) -> Result {
    let (_, first, last) = DISK_PARTS[2];
    let from = first as usize * 512;
    let blocks = (last + 1 - first) as usize / (BLOCK / 512);
    seed(&mut image[from..from + blocks * BLOCK])
}

/// Grava na partição um volume com `casa/docs/nota.txt` e `casa/grande.bin`,
/// a pasta do `fscli`, e `segredo/outro.txt` fora dela.
fn seed(part: &mut [u8]) -> Result {
    let mut io = Image(part);
    let blocks = io.blocks();
    let master = Secret::take(&mut [0x11; 32]);
    let keys = VolumeKeys::derive(&master, &UUID);
    let cab = *keys.cab.expose();

    let mut keyslots = [[0; KEYSLOT_LEN]; MAX_KEYSLOTS];
    keyslots[0] = password_slot(&master)?.to_bytes();
    let header = VolumeHeader {
        aead: HeaderAead::ChaCha20Poly1305,
        uuid: UUID,
        keyslots,
        used: 1,
    };
    let mut salts = [[0; 32]; SALTS_PER_BLOCK];
    salts[0] = EPOCH_SALT;
    let table = EpochBlock {
        uuid: UUID,
        index: 0,
        count: 1,
        salts,
    };
    let put = |io: &mut Image<'_>, at: u64, mut b: [u8; BLOCK]| {
        sign(&mut b, &cab);
        io.write(at, &b).map_err(erro)
    };
    put(&mut io, 0, header.encode())?;
    put(&mut io, blocks - 1, header.encode())?;
    put(&mut io, EPOCH_PRIMARY, table.encode())?;
    put(&mut io, EPOCH_COPY, table.encode())?;

    let first = Superblock {
        uuid: UUID,
        txg: 1,
        integrity: Integrity::Aead,
        root: BlockPtr::null(),
        volume_blocks: blocks,
        epochs: 1,
        free_blocks: blocks,
    };
    put(&mut io, SUPERBLOCKS[1], first.encode(&HostSha))?;
    let data = keyring::dataset_key(&master, &UUID, 0);
    let mut cipher = VolumeCipher::new(
        Algo::ChaCha20Poly1305,
        UUID,
        0,
        keys.meta,
        data,
        1,
        &EPOCH_SALT,
    )
    .map_err(erro)?;
    let mut al = Allocator::new(blocks);
    let sb = {
        let mut tx = Tx::new(&mut io, &HostSha, &mut al, 2, 1).with_cipher(&mut cipher);
        let mut fs = Fs::create(&mut tx, *keys.nome.expose()).map_err(erro)?;
        let home = fs.mkdir(&mut tx, 1, "casa").map_err(erro)?;
        let secret = fs.mkdir(&mut tx, 1, "segredo").map_err(erro)?;
        let other = fs.create_file(&mut tx, secret, "outro.txt").map_err(erro)?;
        fs.write(&mut tx, other, 0, b"de fora da pasta\n")
            .map_err(erro)?;
        let docs = fs.mkdir(&mut tx, home, "docs").map_err(erro)?;
        let note = fs.create_file(&mut tx, docs, "nota.txt").map_err(erro)?;
        fs.write(&mut tx, note, 0, b"ola do volume\n")
            .map_err(erro)?;
        let large = fs.create_file(&mut tx, home, "grande.bin").map_err(erro)?;
        let body: Vec<u8> = (0..300_000).map(pattern).collect();
        fs.write(&mut tx, large, 0, &body).map_err(erro)?;
        let mut new = first;
        new.txg = 2;
        new.root = fs.root;
        new.free_blocks = tx.free_blocks();
        tx.commit(&first, new).map_err(erro)?
    };
    put(&mut io, SUPERBLOCKS[0], sb.encode(&HostSha))
}

/// Sem volume, toda chamada devolve `Locked`; com volume, o `fscli` lista e
/// lê o que foi gravado; com pouca memória, o cache cede e o dado continua
/// certo.
pub fn run(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Files,
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
        ],
        window: Some(30_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let locked = Scenario {
        name: "optfs: volume trancado",
        markers: &[
            "optfs: volume trancado",
            "fscli: trancado: Locked",
            "optfs: encerrado",
            "okernel: root terminou",
        ],
        forbidden: &["okernel: FALTA", "PÂNICO", "fscli: falhou"],
        rounds: None,
        hello: false,
        key: None,
        ..SCENARIOS[0]
    };
    boot_scenario(&plain, &locked)?;
    let mounted = Scenario {
        name: "optfs: monta, lista e lê",
        markers: &[
            "optfs: volume montado (txg 2)",
            "fscli: lido: ok",
            "optfs: encerrado",
            "okernel: root terminou",
        ],
        ..locked
    };
    // Com volume e sem senha digitada, o `optfs` atende e diz `Locked`.
    let pending = Scenario {
        name: "optfs: senha pendente responde Locked",
        markers: &[
            "optfs: esperando a senha",
            "fscli: trancado: Locked",
            "optfs: encerrado",
            "okernel: root terminou",
        ],
        ..locked
    };
    DISK_MODE.store(DISK_FS, Ordering::SeqCst);
    CONSOLE_MODE.store(4, Ordering::SeqCst);
    let r = boot_scenario(&plain, &pending).and_then(|_| {
        CONSOLE_MODE.store(3, Ordering::SeqCst);
        boot_scenario(&plain, &mounted)
    });
    let r = r.and_then(|_| {
        let small = Options {
            bootfs: Bootfs::FilesPressure,
            mem: "80M".into(),
            ..plain.clone()
        };
        build_test(&small)?;
        let squeezed = Scenario {
            name: "optfs: o cache cede sob pressão",
            markers: &[
                "memd: pressão Low: soltando páginas de cache",
                "fscli: cache cedeu e o dado está certo",
                "okernel: root terminou",
            ],
            ..mounted
        };
        boot_scenario(&small, &squeezed)
    });
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r.map(drop)
}
