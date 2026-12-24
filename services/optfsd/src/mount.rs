//! A abertura do volume `data` (T-814): a partição pelo `storaged`, a chave
//! pelo `keyd` e o cache de blocos registrado no `memd`.

use core::time::Duration;

use memd::cache::LazySlots;
use obcache::BlockCache;
use optcrypt::keyring::{SLOT_LEN, to_hex};
use optcrypt::secret::{Secret, wipe};
use optfs::{Allocator, CachedIo, Fs, VolumeKeys, mount_volume, read_header};
use optfs_format::{BLOCK_SIZE, Sha256};
use ostd::kabi::{Error, Handle};
use ostd::svc::{Session, SvcError};

use crate::disk::Disk;
use crate::keyd_cliente::KeyringCliente;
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

/// SHA-256 do `optcrypt` para o `optfs`.
pub struct Sha;

impl Sha256 for Sha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

/// O disco com o cache.
pub type Io = CachedIo<Disk, LazySlots>;

/// Volume aberto para leitura.
pub struct Volume {
    pub io: Io,
    pub cipher: optfs::VolumeCipher,
    pub alloc: Allocator,
    pub fs: Fs,
    pub txg: u64,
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

/// As chaves do volume, pedidas ao `keyd` (que pede a senha ao usuário).
fn unlock(s: &mut Session, uuid: &[u8; 16], slots: &[u8]) -> Option<(VolumeKeys, [u8; 32])> {
    let keyring = KeyringCliente::new(connect(s, b"optimus.keyd.Keyring@1")?);
    let (mut uuid_hex, mut slots_hex) = ([0u8; 32], [0u8; 8 * SLOT_LEN * 2]);
    let uuid_hex = hex(uuid, &mut uuid_hex)?;
    let keys = keyring
        .unlock(&mut s.buffer, uuid_hex, hex(slots, &mut slots_hex)?)
        .ok()?
        .ok()?;
    let data = keyring
        .dataset_key(&mut s.buffer, uuid_hex, DATASET)
        .ok()?
        .ok()?;
    let part = |b: &[u8], at: usize| -> Option<[u8; 32]> { b.get(at..at + 32)?.try_into().ok() };
    let header = part(keys.as_slice(), 0)?;
    let mut meta = part(keys.as_slice(), 32)?;
    let name = part(keys.as_slice(), 64)?;
    let mut ds = part(data.as_slice(), 0)?;
    let k = VolumeKeys {
        header,
        meta: Secret::take(&mut meta),
        data: Secret::take(&mut ds),
    };
    wipe(&mut meta);
    wipe(&mut ds);
    Some((k, name))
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

/// Monta o volume. `None`: sem disco, sem cabeçalho (partição em branco), sem
/// a chave ou com o volume adulterado; o serviço segue trancado, e o motivo vai
/// para o log.
pub fn open(s: &mut Session, quota: Handle) -> Option<Volume> {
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
    let opened = volume(s, &mut disk);
    let Some((v, name)) = opened else {
        disk.release(&mut s.buffer);
        return None;
    };
    let alloc = Allocator::new(v.sb.volume_blocks);
    let Some(cache) = cache(s, quota) else {
        disk.release(&mut s.buffer);
        return refuse("sem o memd para o cache");
    };
    Some(Volume {
        io: CachedIo::with_cache(disk, cache),
        cipher: v.cipher,
        alloc,
        fs: Fs::from_root(v.sb.root, name),
        txg: v.sb.txg,
    })
}

/// O superbloco e a cifra do volume em `disk`, com a chave de nomes.
fn volume(s: &mut Session, disk: &mut Disk) -> Option<(optfs::Volume, [u8; 32])> {
    let header = match read_header(disk) {
        Ok(h) => h,
        Err(e) => return refuse_fmt(format_args!("sem volume na partição ({e:?})")),
    };
    let slots = header.keyslots.as_flattened();
    let Some((keys, name)) = unlock(
        s,
        &header.uuid,
        &slots[..usize::from(header.used) * SLOT_LEN],
    ) else {
        return refuse("sem a chave");
    };
    match mount_volume(disk, &Sha, header.uuid, u64::from(DATASET), keys) {
        Ok(v) => Some((v, name)),
        Err(e) => refuse_fmt(format_args!("o volume não monta ({e:?})")),
    }
}
