//! Cenários de arquivos (T-814, T-815): o `fscli` conversa com o `optfs`,
//! primeiro com a `data` ocupada por algo que não é um volume (trancado) e
//! depois com um volume cifrado que o próprio `xtask` grava nela. A suíte
//! `persist` parte da `data` em branco: o `optfs` cria o volume.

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
    Bootfs, CONSOLE_MODE, DISK_FS, DISK_JUNK, DISK_KEEP, DISK_MODE, DISK_PARTS, HostSha, Options,
    Result, SCENARIOS, Scenario, TEST_PASSWORD, boot_scenario, build_test, root,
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

/// Os bytes da partição `data` no disco.
fn data_part(image: &mut [u8]) -> &mut [u8] {
    let (_, first, last) = DISK_PARTS[2];
    let from = first as usize * 512;
    let blocks = (last + 1 - first) as usize / (BLOCK / 512);
    &mut image[from..from + blocks * BLOCK]
}

/// Grava o volume de teste na `data` do disco `image`.
pub fn seed_disk(image: &mut [u8]) -> Result {
    seed(data_part(image))
}

/// Põe na `data` algo que não é um volume: o `optfs` não pode apagá-lo.
pub fn junk_disk(image: &mut [u8]) {
    data_part(image)[..BLOCK].fill(0xA5);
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
    DISK_MODE.store(DISK_JUNK, Ordering::SeqCst);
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
            "fscli: escrito: ok",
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

/// Texto que o `fscli` grava: não pode aparecer em claro no disco.
const PERSIST_SECRET: &[u8] = b"segredo-do-usuario-optfs-cifrado-T815";

/// Troca um byte do HMAC das duas cópias do cabeçalho: os keyslots abrem, e a
/// montagem tem de recusar.
fn tamper_header(image: &mut [u8]) {
    let part = data_part(image);
    let last = part.len() - BLOCK;
    for at in [0, last] {
        part[at + BLOCK - 1] ^= 0xFF;
    }
}

/// Aceite da T-815 (e da T-540): o volume cifrado atravessa reinícios, com o
/// `optfs` servindo o `fscli`. O primeiro boot cria o volume numa partição em
/// branco e grava; o segundo relê e grava numa época nova; o terceiro lê as
/// duas; o quarto, com o cabeçalho adulterado, recusa montar. Depois de cada
/// boot o `xtask` confere que o texto do usuário não está em claro no disco.
pub fn persist(opts: &Options) -> Result {
    cold(opts)?;
    crash(opts)
}

/// Aceite da T-879: o `storaged` morre com o `fscli` gravando; o `optfs`
/// religa ao novo, as escritas seguem e um segundo boot lê a última.
fn crash(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::FilesChaos,
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
        ],
        window: Some(30_000),
        ..opts.clone()
    };
    // 1,5 s depois da primeira escrita do `fscli`, que grava por 10 s.
    let killed = Options {
        kill: Some("storaged 1500 escrita".into()),
        ..plain.clone()
    };
    build_test(&plain)?;
    let boot = |opts: &Options, name, markers: &'static [&'static str]| {
        let sc = Scenario {
            name,
            markers,
            forbidden: &[
                "okernel: FALTA",
                "PÂNICO",
                "fscli: falhou",
                "optfs: o storaged não voltou",
                "svcmgr: mata: storaged não voltou",
                "svcmgr: mata: sem aviso de escrita",
            ],
            rounds: None,
            hello: false,
            key: None,
            ..SCENARIOS[0]
        };
        boot_scenario(opts, &sc).map(drop)
    };
    let run = || -> Result {
        DISK_MODE.store(0, Ordering::SeqCst);
        CONSOLE_MODE.store(5, Ordering::SeqCst);
        boot(
            &killed,
            "optfs: queda do storaged durante a escrita",
            &[
                "svcmgr: mata: storaged voltou",
                "optfs: religado ao storaged",
                "fscli: caos: gravado",
                "okernel: root terminou",
            ],
        )?;
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        CONSOLE_MODE.store(3, Ordering::SeqCst);
        boot(
            &plain,
            "optfs: relê depois da queda",
            &["fscli: caos: relido igual", "okernel: root terminou"],
        )?;
        println!("xtask: persist: o optfs religou ao storaged e o volume remontou inteiro");
        Ok(())
    };
    let r = run();
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r
}

fn cold(opts: &Options) -> Result {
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
    let disk = root().join("target/disk.img");
    let no_plaintext = |when: &str| -> Result {
        let bytes = std::fs::read(&disk).map_err(|e| format!("lendo {}: {e}", disk.display()))?;
        if bytes
            .windows(PERSIST_SECRET.len())
            .any(|w| w == PERSIST_SECRET)
        {
            return Err(format!(
                "o texto do usuário está em claro no disco ({when})"
            ));
        }
        Ok(())
    };
    let boot = |name, markers: &'static [&'static str]| {
        let sc = Scenario {
            name,
            markers,
            forbidden: &["okernel: FALTA", "PÂNICO", "fscli: falhou"],
            rounds: None,
            hello: false,
            key: None,
            ..SCENARIOS[0]
        };
        boot_scenario(&plain, &sc).map(drop)
    };
    let run = || -> Result {
        // T-734: a CPU do QEMU tem AES-NI, então o volume nasce AES.
        DISK_MODE.store(0, Ordering::SeqCst);
        CONSOLE_MODE.store(5, Ordering::SeqCst);
        boot(
            "persist: cria o volume e grava",
            &[
                "optfs: partição em branco: criando o volume",
                "optfs: volume criado (AES-256-GCM)",
                "fscli: gravado",
                "okernel: root terminou",
            ],
        )?;
        no_plaintext("depois do primeiro boot")?;
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        CONSOLE_MODE.store(3, Ordering::SeqCst);
        boot(
            "persist: reinicia, relê e grava em outra época",
            &[
                "optfs: volume montado",
                "fscli: relido igual",
                "okernel: root terminou",
            ],
        )?;
        no_plaintext("depois do segundo boot")?;
        boot(
            "persist: lê as duas épocas",
            &["fscli: duas épocas lidas", "okernel: root terminou"],
        )?;
        let mut bytes = std::fs::read(&disk).map_err(|e| e.to_string())?;
        tamper_header(&mut bytes);
        std::fs::write(&disk, bytes).map_err(|e| e.to_string())?;
        boot(
            "persist: cabeçalho adulterado não monta",
            &[
                "optfs: o volume não monta (Header)",
                "fscli: trancado: Locked",
                "okernel: root terminou",
            ],
        )?;
        println!("xtask: persist: criou, remontou em outra época e recusou o cabeçalho adulterado");
        Ok(())
    };
    let r = run();
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r
}

/// Aceite da T-836 no sistema de verdade: o `auditd` grava no volume cifrado,
/// o `keyd` assina as épocas (de 4 registros na imagem de teste) e, no boot
/// seguinte, o `auditd` confere a cadeia e as assinaturas e continua. O que a
/// conferência pega (bit trocado, registro removido, queda no meio) está nos
/// testes da biblioteca, no host.
pub fn audit(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Audit,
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
    let boot = |name, markers: &'static [&'static str]| {
        let sc = Scenario {
            name,
            markers,
            forbidden: &[
                "okernel: FALTA",
                "PÂNICO",
                "audcli: falhou",
                "auditd: falhou",
                "auditd: ALERTA",
            ],
            rounds: None,
            hello: false,
            key: None,
            ..SCENARIOS[0]
        };
        boot_scenario(&plain, &sc).map(drop)
    };
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(5, Ordering::SeqCst);
    let r = boot(
        "audit: grava e fecha uma época",
        &[
            "auditd: aberto: 0 registros, 0 selos",
            "auditd: época 1 fechada",
            "audcli: gravado",
            "okernel: root terminou",
        ],
    )
    .and_then(|()| {
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        CONSOLE_MODE.store(3, Ordering::SeqCst);
        boot(
            "audit: reinicia, confere e continua",
            &[
                "auditd: aberto: 6 registros, 1 selos",
                "auditd: época 2 fechada",
                "audcli: gravado",
                "okernel: root terminou",
            ],
        )
    });
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r
}
