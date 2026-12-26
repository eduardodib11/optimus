//! `Directory` e `File` sobre o volume montado. Sem volume, toda chamada
//! devolve `Locked`.
//!
//! O endpoint é um só: o badge do `Directory` é o que o `svcmgr` cunhou de
//! uma necessidade `fs:dir:` (diz a pasta; ADR 0083, item 2), e o de um
//! arquivo aberto tem [`FILE_TAG`], a geração e a vaga. Um não vale pelo
//! outro, senão quem abriu um arquivo leria a pasta toda. Todo caminho parte
//! da pasta do badge; o `OptFS` não tem link simbólico, e o `resolve` recusa
//! `..` e caminho absoluto, então nada sai dela.

use ostd::string::String;
use ostd::vec::Vec;

use optfs::{Fs, FsError as Fail, ObjKind, Tx, list_packed, resolve};
use ostd::kabi::{Handle, Rights};
use ostd::vm::{Mapping, SELF};

use crate::fs_servidor::{Contexto, Directory, File, FsError, Stat};
use crate::mount::{Sha, Volume};

/// Pastas de badges lembradas; a mais velha sai.
const MAX_GRANTS: usize = 16;
/// Marca o badge de um arquivo aberto.
const FILE_TAG: u64 = 1 << 63;
/// Onde o `svcmgr` põe, no badge, a posição da necessidade `fs:`.
const FOLDER_SHIFT: u32 = 48;
/// Arquivos abertos ao mesmo tempo. Quem morre sem `close` segura a vaga até
/// o serviço reiniciar.
const MAX_FILES: usize = 8;
/// Maior região de `attach`.
const MAX_ATTACH: u32 = 128 * 1024;
const FILE_VA: u64 = 0x32_0000_0000;
const FILE_STRIDE: u64 = 0x10_0000;
/// Maior resposta de `list`.
const LIST_BYTES: usize = 3072;

/// A pasta de um badge, como o `svcmgr` respondeu.
struct Grant {
    badge: u64,
    path: String,
    write: bool,
}

/// O badge é de uma pasta (e não de um arquivo aberto nem sem pasta).
pub const fn is_folder_badge(badge: u64) -> bool {
    badge & FILE_TAG == 0 && badge >> FOLDER_SHIFT != 0
}

/// Um arquivo aberto.
struct Open {
    obj: u64,
    generation: u32,
    /// A nossa cópia do endpoint entregue.
    cap: Handle,
    /// A região do cliente e quantos bytes dela valem.
    region: Option<(Mapping, u32)>,
}

pub struct Server {
    pub volume: Option<Volume>,
    ep: Handle,
    files: [Option<Open>; MAX_FILES],
    generation: u32,
    grants: Vec<Grant>,
    list: [u8; LIST_BYTES],
}

fn wire(e: Fail) -> FsError {
    match e {
        Fail::NotFound => FsError::NotFound,
        Fail::NotDir => FsError::NotDir,
        Fail::IsDir => FsError::IsDir,
        Fail::BadName => FsError::BadPath,
        _ => FsError::Io,
    }
}

/// Roda `f` numa transação de leitura do volume.
fn read_tx<R>(
    v: &mut Volume,
    f: impl FnOnce(&Fs, &mut Tx<'_, crate::mount::Io, Sha>) -> Result<R, Fail>,
) -> Result<R, FsError> {
    let mut tx = Tx::new(&mut v.io, &Sha, &mut v.alloc, v.txg.saturating_add(1), 1)
        .with_cipher(&mut v.cipher);
    f(&v.fs, &mut tx).map_err(wire)
}

impl Server {
    pub fn new(ep: Handle, volume: Option<Volume>) -> Self {
        Self {
            volume,
            ep,
            files: [const { None }; MAX_FILES],
            generation: 0,
            grants: Vec::new(),
            list: [0; LIST_BYTES],
        }
    }

    /// Se a pasta de `badge` já é conhecida.
    pub fn knows(&self, badge: u64) -> bool {
        self.grants.iter().any(|g| g.badge == badge)
    }

    /// Guarda a pasta que o `svcmgr` disse ser a de `badge`.
    pub fn learn(&mut self, badge: u64, path: &str, write: bool) {
        if self.grants.len() == MAX_GRANTS {
            self.grants.remove(0);
        }
        self.grants.push(Grant {
            badge,
            path: String::from(path),
            write,
        });
    }

    /// O volume, o objeto da pasta do badge e se ela aceita escrita, para
    /// uma chamada do `Directory`. Os caminhos do pedido partem desse objeto.
    fn folder(&mut self, ctx: &Contexto) -> Result<(&mut Volume, u64, bool), FsError> {
        let v = self.volume.as_mut().ok_or(FsError::Locked)?;
        let grant = self
            .grants
            .iter()
            .find(|g| g.badge == ctx.badge && is_folder_badge(g.badge))
            .ok_or(FsError::NotFound)?;
        let root = read_tx(v, |fs, tx| {
            match resolve(fs, tx, optfs::ROOT_DIR, &grant.path)? {
                (obj, ObjKind::Dir) => Ok(obj),
                _ => Err(Fail::NotFound),
            }
        })?;
        Ok((v, root, grant.write))
    }

    /// Vaga do arquivo do badge, se ele ainda vale.
    fn slot(&self, ctx: &Contexto) -> Result<usize, FsError> {
        if self.volume.is_none() {
            return Err(FsError::Locked);
        }
        let slot = (ctx.badge & 0xFF) as usize;
        let generation = (ctx.badge >> 8) as u32;
        match self.files.get(slot) {
            Some(Some(f)) if ctx.badge & FILE_TAG != 0 && f.generation == generation => Ok(slot),
            _ => Err(FsError::NotFound),
        }
    }
}

impl Directory for Server {
    fn stat(&mut self, ctx: &Contexto, path: &str) -> Result<Stat, FsError> {
        let (v, root, _) = self.folder(ctx)?;
        read_tx(v, |fs, tx| {
            let (obj, kind) = resolve(fs, tx, root, path)?;
            Ok(Stat {
                is_dir: kind == ObjKind::Dir,
                size: fs.stat(tx, obj)?.size,
            })
        })
    }

    fn list(&mut self, ctx: &Contexto, path: &str, start: u32) -> Result<&[u8], FsError> {
        let (_, root, _) = self.folder(ctx)?;
        let (Some(v), out) = (self.volume.as_mut(), &mut self.list) else {
            return Err(FsError::Locked);
        };
        let n = read_tx(v, |fs, tx| {
            let (obj, _) = resolve(fs, tx, root, path)?;
            list_packed(fs, tx, obj, start, out)
        })?;
        Ok(&self.list[..n])
    }

    fn open(&mut self, ctx: &Contexto, path: &str) -> Result<u64, FsError> {
        let (v, root, _) = self.folder(ctx)?;
        let obj = read_tx(v, |fs, tx| match resolve(fs, tx, root, path)? {
            (obj, ObjKind::File) => Ok(obj),
            _ => Err(Fail::IsDir),
        })?;
        let slot = self
            .files
            .iter()
            .position(Option::is_none)
            .ok_or(FsError::TooMany)?;
        self.generation = self.generation.wrapping_add(1);
        let badge = FILE_TAG | u64::from(self.generation) << 8 | slot as u64;
        let cap = ostd::cap::mint(self.ep, Rights::SEND | Rights::GRANT, badge, None)
            .map_err(|_| FsError::Io)?;
        self.files[slot] = Some(Open {
            obj,
            generation: self.generation,
            cap,
            region: None,
        });
        Ok(u64::from(cap.raw()))
    }
}

impl File for Server {
    fn attach(&mut self, ctx: &Contexto, region: u64, len: u32) -> Result<(), FsError> {
        let slot = self.slot(ctx)?;
        if len == 0 || len > MAX_ATTACH {
            return Err(FsError::Io);
        }
        let file = self.files[slot].as_mut().ok_or(FsError::NotFound)?;
        // Solta a região anterior antes: o endereço é o mesmo.
        file.region = None;
        // Sem `LAZY`: o `vm_map` recusa um objeto que o cliente esvazie depois.
        let map = Mapping::new(
            SELF,
            Handle::from_raw(region as u32),
            FILE_VA + slot as u64 * FILE_STRIDE,
            u64::from(len).next_multiple_of(4096),
            ostd::kabi::vm::WRITE,
        )
        .map_err(|_| FsError::Io)?;
        file.region = Some((map, len));
        Ok(())
    }

    fn read(&mut self, ctx: &Contexto, offset: u64, len: u32) -> Result<u32, FsError> {
        let slot = self.slot(ctx)?;
        let (Some(v), Some(file)) = (self.volume.as_mut(), self.files[slot].as_mut()) else {
            return Err(FsError::NotFound);
        };
        let (map, max) = file.region.as_mut().ok_or(FsError::Io)?;
        let want = len.min(*max) as usize;
        let obj = file.obj;
        let data = read_tx(v, |fs, tx| fs.read(tx, obj, offset, want))?;
        let out = map.bytes_mut().ok_or(FsError::Io)?;
        out[..data.len()].copy_from_slice(&data);
        Ok(data.len() as u32)
    }

    fn close(&mut self, ctx: &Contexto) -> Result<(), FsError> {
        let slot = self.slot(ctx)?;
        if let Some(f) = self.files[slot].take() {
            let _ = ostd::cap::delete(f.cap);
        }
        Ok(())
    }
}
