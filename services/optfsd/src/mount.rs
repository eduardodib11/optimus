//! A abertura do volume `data` (T-814): a partição pelo `storaged`, a chave
//! pelo `keyd` e o cache de blocos registrado no `memd`.
//!
//! A chave espera o usuário digitar a senha, sem prazo. Essa chamada vai numa
//! thread própria, para o laço continuar respondendo `Locked` (ADR 0083,
//! item 1); quando ela termina, avisa o laço com [`WAKE_BADGE`].

use core::time::Duration;

use ostd::boxed::Box;
use ostd::vec::Vec;

use memd::cache::LazySlots;
use obcache::BlockCache;
use optcrypt::block::Algo;
use optcrypt::keyring::{SLOT_LEN, Slot, to_hex};
use optcrypt::secret::Secret;
use optfs::{
    BlockIo, CachedIo, MAX_WRITE_BLOCKS, Store, VolumeError, VolumeKeys, format_volume, is_blank,
    mount_volume, read_headers,
};
use optfs_format::{BLOCK_SIZE, HeaderAead, KEYSLOT_LEN, MAX_KEYSLOTS, Sha256, VolumeHeader};
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, Rights};
use ostd::svc::{Session, SvcError};
use ostd::thread::{self, JoinHandle};
use ostd::vm::SELF;

use crate::disk::Disk;
use crate::keyd_cliente::{KeydError, KeyringCliente};
use crate::mem_cliente::{MemCliente, RegionKind};
use crate::storage_cliente::StorageCliente;

/// Partição que este `optfs` serve.
const PARTITION: &str = "data";
/// Dataset do volume (a `K_ds` dele vem do `keyd`).
const DATASET: u32 = 0;
/// Blocos do cache (256 KiB).
const CACHE_BLOCKS: usize = 64;
const CACHE_VA: u64 = 0x31_0000_0000;
/// Quanto esperar um provedor subir.
const WAIT_NS: u64 = 8_000_000_000;
const CALL_NS: u64 = 200_000_000;
/// Buffer de IPC da thread da senha.
const ASK_VA: u64 = 0x30_0030_0000;
/// Badge do aviso da thread da senha; o `svcmgr` e os arquivos não o usam.
pub const WAKE_BADGE: u64 = 1 << 62;

/// SHA-256 do `optcrypt` para o `optfs`.
pub struct Sha;

impl Sha256 for Sha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

/// O disco com o cache.
pub type Io = CachedIo<Disk, LazySlots>;

/// Volume aberto.
pub type Volume = Store<Io, Sha>;

/// As chaves de um volume, a chave de nomes e o UUID do cabeçalho que abriu.
/// Vai numa caixa: o `join` copia o resultado da thread sem apagar a origem, e
/// assim só o ponteiro é copiado. A caixa é alocada pelo laço, porque uma
/// alocação na thread nova pede outro segmento de heap, que não cabe na cota.
struct Unlocked {
    keys: VolumeKeys,
    name: Secret<32>,
    /// O cabeçalho que abriu; num volume novo, o que falta gravar.
    header: VolumeHeader,
}

/// Volume à espera da senha.
pub struct Pending {
    disk: Disk,
    asking: JoinHandle<Option<Box<Unlocked>>>,
    /// A partição está em branco: criar o volume antes de montar.
    create: bool,
}

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Dorme entre as tentativas: o `storaged` e o `keyd` têm prioridade menor, e
/// um laço só de `yield` não os deixaria rodar.
fn pause() {
    ostd::time::sleep(Duration::from_millis(10));
}

/// O endpoint de `interface` (`nome@1`), esperando o provedor partir.
fn connect(s: &mut Session, interface: &[u8]) -> Option<Handle> {
    let iid = hash(interface);
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    while ostd::time::now_ns() < until {
        let call_until = ostd::time::now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(iid, 0, call_until) {
            Ok(Ok(h)) => return Some(h),
            Ok(Err(SvcError::NotInManifest)) => return None,
            Err(Error::TimedOut) | Ok(Err(_)) => {}
            Err(_) => return None,
        }
        pause();
    }
    None
}

fn hex<'a>(bytes: &[u8], out: &'a mut [u8]) -> Option<&'a str> {
    let n = to_hex(bytes, out);
    core::str::from_utf8(&out[..n]).ok()
}

/// As chaves do volume de `header`, pedidas ao `keyd` (que pede a senha ao
/// usuário). `Err(true)`: os keyslots deste cabeçalho não abriram, e a cópia
/// pode abrir. `Err(false)`: cancelado ou falha, e perguntar de novo não vale.
/// As chaves vão direto para `into`.
fn unlock(
    buf: &mut ipc::Buffer,
    keyring: &KeyringCliente,
    header: &VolumeHeader,
    into: &mut Unlocked,
) -> Result<(), bool> {
    let (mut uuid_hex, mut slots_hex) = ([0u8; 32], [0u8; 8 * SLOT_LEN * 2]);
    let uuid_hex = hex(&header.uuid, &mut uuid_hex).ok_or(false)?;
    let slots = &header.keyslots.as_flattened()[..usize::from(header.used) * SLOT_LEN];
    let slots_hex = hex(slots, &mut slots_hex).ok_or(false)?;
    let keys = match keyring.unlock(buf, uuid_hex, slots_hex) {
        Ok(Ok(k)) => k,
        Ok(Err(KeydError::WrongPassword | KeydError::BadSlot)) => return Err(true),
        _ => return Err(false),
    };
    let Ok(Ok(data)) = keyring.dataset_key(buf, uuid_hex, DATASET) else {
        return Err(false);
    };
    let part = |b: &[u8], at: usize| -> Option<[u8; 32]> { b.get(at..at + 32)?.try_into().ok() };
    let mut cab = part(keys.as_slice(), 0).ok_or(false)?;
    let mut meta = part(keys.as_slice(), 32).ok_or(false)?;
    let mut name = part(keys.as_slice(), 64).ok_or(false)?;
    let mut ds = part(data.as_slice(), 0).ok_or(false)?;
    into.keys = VolumeKeys {
        header: Secret::take(&mut cab),
        meta: Secret::take(&mut meta),
        data: Secret::take(&mut ds),
    };
    into.name = Secret::take(&mut name);
    into.header = *header;
    Ok(())
}

/// Pede a senha nova ao `keyd` e devolve o cabeçalho do volume a criar, com os
/// keyslots de senha e de recuperação. `None`: sem console para a chave de
/// recuperação, cancelado ou sem entropia.
fn new_header(
    buf: &mut ipc::Buffer,
    keyring: &KeyringCliente,
    uuid: [u8; 16],
) -> Option<VolumeHeader> {
    let mut uuid_hex = [0u8; 32];
    let uuid_hex = hex(&uuid, &mut uuid_hex)?;
    let Ok(Ok(slots)) = keyring.create_volume(buf, uuid_hex) else {
        return None;
    };
    let mut keyslots = [[0; KEYSLOT_LEN]; MAX_KEYSLOTS];
    for (to, from) in keyslots
        .iter_mut()
        .zip(slots.as_slice().chunks_exact(SLOT_LEN))
    {
        to.copy_from_slice(from);
    }
    let used = u8::try_from(slots.as_slice().len() / SLOT_LEN).ok()?;
    let aead = match Slot::from_bytes(&keyslots[0]).ok()?.algo {
        Algo::ChaCha20Poly1305 => HeaderAead::ChaCha20Poly1305,
        Algo::Aes256Gcm => HeaderAead::Aes256Gcm,
    };
    Some(VolumeHeader {
        aead,
        uuid,
        keyslots,
        used,
    })
}

/// O corpo da thread da senha: tenta os cabeçalhos em ordem. As respostas do
/// `keyd` ficam na pilha desta thread, que some no `join`, e no buffer de
/// IPC, que é zerado aqui (ADR 0053).
fn ask(
    quota: Handle,
    keyd: Handle,
    headers: &[VolumeHeader],
    create: Option<[u8; 16]>,
    mut into: Box<Unlocked>,
) -> Option<Box<Unlocked>> {
    let mut buf = ipc::Buffer::new(quota, SELF, thread::SELF, ASK_VA).ok()?;
    let keyring = KeyringCliente::new(keyd);
    let mut opened = false;
    let new = create.and_then(|uuid| new_header(&mut buf, &keyring, uuid));
    for header in headers.iter().chain(&new) {
        match unlock(&mut buf, &keyring, header, &mut into) {
            Ok(()) => opened = true,
            Err(true) => continue,
            Err(false) => {}
        }
        break;
    }
    buf.get().words.fill(0);
    core::hint::black_box(&buf.get().words);
    opened.then_some(into)
}

/// Registra o cache no `memd`, que passa a tratar as faltas deste processo e a
/// tirar as páginas frias sob pressão. Sem `memd`, não há cache.
fn cache(s: &mut Session, quota: Handle) -> Option<BlockCache<LazySlots>> {
    let ep = connect(s, b"optimus.mem.Mem@1")?;
    let slots = LazySlots::new(quota, CACHE_VA, CACHE_BLOCKS).ok()?;
    let object = slots.object();
    ostd::thread::set_exception_handler(ostd::thread::SELF, Some(ep)).ok()?;
    let len = (CACHE_BLOCKS * BLOCK_SIZE) as u64;
    MemCliente::new(ep)
        .manage(&mut s.buffer, object, CACHE_VA, len, RegionKind::Cache, 0)
        .ok()?
        .ok()?;
    Some(BlockCache::with_slots(slots, CACHE_BLOCKS))
}

/// Registra por que o volume fica trancado.
fn refuse_fmt<T>(why: core::fmt::Arguments<'_>) -> Option<T> {
    ostd::debug::print_fmt(format_args!("optfs: {why}"));
    None
}

fn refuse<T>(why: &str) -> Option<T> {
    refuse_fmt(format_args!("{why}"))
}

/// Abre a partição, lê o cabeçalho e parte a thread que pede a chave; numa
/// partição em branco, a que pede a senha nova. `None`: sem disco, com outra
/// coisa na partição ou sem o `keyd`; o serviço segue trancado, e o motivo vai
/// para o log.
pub fn start(s: &mut Session, quota: Handle, ep: Handle, priority: u8) -> Option<Pending> {
    let Some(storage) = connect(s, b"optimus.storage.Storage@1") else {
        return refuse("sem o storaged");
    };
    let part = match StorageCliente::new(storage).open(&mut s.buffer, PARTITION) {
        Ok(Ok(p)) => p,
        r => return refuse_fmt(format_args!("sem a partição {PARTITION} ({r:?})")),
    };
    let Some(mut disk) = Disk::open(&mut s.buffer, quota, part) else {
        return refuse("a fila da partição não abriu");
    };
    if let Some((asking, create)) = asking(s, quota, ep, priority, &mut disk) {
        return Some(Pending {
            disk,
            asking,
            create,
        });
    }
    disk.release(&mut s.buffer);
    None
}

fn asking(
    s: &mut Session,
    quota: Handle,
    ep: Handle,
    priority: u8,
    disk: &mut Disk,
) -> Option<(JoinHandle<Option<Box<Unlocked>>>, bool)> {
    let (headers, create): (Vec<VolumeHeader>, _) = match read_headers(disk) {
        Ok(h) => (h, None),
        Err(e) => {
            if !matches!(is_blank(disk, &Sha), Ok(true)) {
                return refuse_fmt(format_args!("sem volume na partição ({e:?})"));
            }
            // Antes de pedir a senha: a criação recusaria depois.
            if disk.blocks() > MAX_WRITE_BLOCKS {
                return refuse("partição em branco maior que 16 GiB: sem volume");
            }
            let mut uuid = [0; 16];
            if ostd::rand::secure_fill(&mut uuid).is_err() {
                return refuse("sem entropia para criar o volume");
            }
            ostd::debug::print("optfs: partição em branco: criando o volume");
            (Vec::new(), Some(uuid))
        }
    };
    let Some(keyd) = connect(s, b"optimus.keyd.Keyring@1") else {
        return refuse("sem o keyd");
    };
    let Ok(wake) = ostd::cap::mint(ep, Rights::SEND, WAKE_BADGE, None) else {
        return refuse("sem o aviso da senha");
    };
    let into = Box::new(Unlocked {
        keys: VolumeKeys {
            header: Secret::zeroed(),
            meta: Secret::zeroed(),
            data: Secret::zeroed(),
        },
        name: Secret::zeroed(),
        header: VolumeHeader {
            aead: HeaderAead::ChaCha20Poly1305,
            uuid: [0; 16],
            keyslots: [[0; KEYSLOT_LEN]; MAX_KEYSLOTS],
            used: 0,
        },
    });
    let spawned = thread::Builder::new().priority(priority).spawn(move || {
        let found = ask(quota, keyd, &headers, create, into);
        // O laço recebe, junta esta thread e monta.
        let _ = ipc::send(wake, &Message::new(0, &[]), 0);
        found
    });
    match spawned {
        Ok(h) => Some((h, create.is_some())),
        Err(e) => refuse_fmt(format_args!("a thread da senha não partiu ({e:?})")),
    }
}

/// Cria o volume na partição em branco.
fn make(
    disk: &mut Disk,
    header: &VolumeHeader,
    keys: VolumeKeys,
    name: [u8; 32],
) -> Result<(), &'static str> {
    let mut salt = [0; 32];
    ostd::rand::secure_fill(&mut salt).map_err(|_| "sem entropia")?;
    format_volume(disk, &Sha, header, keys, name, u64::from(DATASET), &salt).map_err(
        |e| match e {
            VolumeError::Io(_) => "o disco falhou",
            _ => "volume sem suporte",
        },
    )?;
    let aead = match header.aead {
        HeaderAead::ChaCha20Poly1305 => "ChaCha20-Poly1305",
        HeaderAead::Aes256Gcm => "AES-256-GCM",
    };
    ostd::debug::print_fmt(format_args!("optfs: volume criado ({aead})"));
    Ok(())
}

impl Pending {
    /// Fecha a fila da partição.
    pub fn release(mut self, buf: &mut ipc::Buffer) {
        self.disk.release(buf);
    }

    /// Monta o volume com o que a thread da senha trouxe. `None`: sem a chave
    /// ou com o volume adulterado; o serviço segue trancado.
    pub fn finish(self, s: &mut Session, quota: Handle) -> Option<Volume> {
        let Pending {
            mut disk,
            asking,
            create,
        } = self;
        let Some(mut found) = asking.join().ok().flatten() else {
            disk.release(&mut s.buffer);
            return refuse("sem a chave");
        };
        // Cópias das chaves da caixa, que é zerada quando cai, no fim daqui.
        let k = &mut found.keys;
        let keys = || VolumeKeys {
            header: Secret::take(&mut k.header.expose().clone()),
            meta: Secret::take(&mut k.meta.expose().clone()),
            data: Secret::take(&mut k.data.expose().clone()),
        };
        if create && let Err(e) = make(&mut disk, &found.header, keys(), *found.name.expose()) {
            disk.release(&mut s.buffer);
            return refuse_fmt(format_args!("o volume não foi criado ({e})"));
        }
        let v = match mount_volume(
            &mut disk,
            &Sha,
            found.header.uuid,
            u64::from(DATASET),
            keys(),
        ) {
            Ok(v) => v,
            Err(e) => {
                disk.release(&mut s.buffer);
                return refuse_fmt(format_args!("o volume não monta ({e:?})"));
            }
        };
        let Some(cache) = cache(s, quota) else {
            disk.release(&mut s.buffer);
            return refuse("sem o memd para o cache");
        };
        if v.other_invalid {
            ostd::debug::print_fmt(format_args!(
                "optfs: o outro superbloco é inválido (txg {})",
                v.sb.txg
            ));
        }
        Some(Store::new(
            CachedIo::with_cache(disk, cache),
            Sha,
            v,
            *found.name.expose(),
        ))
    }
}
