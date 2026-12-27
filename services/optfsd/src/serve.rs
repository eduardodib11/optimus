//! `Directory` e `File` sobre o volume montado. Sem volume, toda chamada
//! devolve `Locked`.
//!
//! O endpoint é um só: o badge do `Directory` é o que o `svcmgr` cunhou de
//! uma necessidade `fs:dir:` (diz a pasta; ADR 0083, item 2), e o de um
//! arquivo aberto tem [`FILE_TAG`], a geração e a vaga. Um não vale pelo
//! outro, senão quem abriu um arquivo leria a pasta toda. Todo caminho parte
//! da pasta do badge; o `OptFS` não tem link simbólico, e o `resolve` recusa
//! `..` e caminho absoluto, então nada sai dela.
//!
//! A origem do que se grava (ADR 0083, item 4) sai na mesma transação: a que
//! o manifesto fixou para a pasta (vem no badge), senão a declarada pelo
//! cliente; sem nenhuma, `External`. Ela só cresce ([`optfs::stamp`]).
//!
//! Cada mudança é um commit do [`optfs::Store`]: quando a resposta sai, ela já
//! está no disco.

use ostd::string::String;
use ostd::vec::Vec;

use optfs::{
    AI_SNAPSHOT, Fs, FsError as Fail, IoError, ObjKind, ROOT_DIR, SYSTEM, StoreError, Tx, create,
    list_packed, mkdir, remove, rename, resolve, stamp,
};
use ostd::kabi::{Handle, Rights};
use ostd::vm::{Mapping, SELF};

use crate::fs_servidor::{Contexto, Directory, File, FsError, Origin, Stat};
use crate::mount::{Io, Sha, Volume};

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
/// A pasta da memória da IA (`/data/ai`), a partir da raiz do volume.
const MEMORY_FOLDER: &str = "ai";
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

/// A origem que o manifesto fixou para o badge de uma pasta; 0 se nenhuma.
const fn fixed_origin(badge: u64) -> u8 {
    (badge >> oman::ORIGIN_SHIFT) as u8 & 0x1F
}

/// Um arquivo aberto.
struct Open {
    obj: u64,
    /// A pasta por onde foi aberto aceita escrita.
    write: bool,
    /// A origem fixada da pasta por onde foi aberto.
    fixed: u8,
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
    /// A vaga do `open` do pedido em atendimento.
    opened: Option<usize>,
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
        Fail::Exists => FsError::Exists,
        Fail::NotEmpty => FsError::NotEmpty,
        Fail::ReadOnly => FsError::ReadOnly,
        Fail::Io(IoError::Full) => FsError::NoSpace,
        Fail::Io(_) => FsError::Io,
    }
}

/// Roda `f` numa transação de leitura do volume.
fn read_tx<R>(
    v: &mut Volume,
    f: impl FnOnce(&Fs, &mut Tx<'_, Io, Sha>) -> Result<R, Fail>,
) -> Result<R, FsError> {
    v.read(f).map_err(wire)
}

/// O sal da época nova, na primeira escrita da montagem.
pub(crate) fn random_salt() -> Option<[u8; 32]> {
    let mut salt = [0; 32];
    ostd::rand::secure_fill(&mut salt).ok().map(|()| salt)
}

/// Roda `f` e confirma a mudança.
fn write_tx<R>(
    v: &mut Volume,
    f: impl FnOnce(&mut Fs, &mut Tx<'_, Io, Sha>) -> Result<R, Fail>,
) -> Result<R, FsError> {
    v.write(random_salt, f).map_err(|e| match e {
        StoreError::Fs(e) => wire(e),
        StoreError::ReadOnly => FsError::ReadOnly,
    })
}

/// Cria a pasta de um badge `rw` que ainda não existe, nome a nome, num
/// commit só. Um arquivo no caminho fica como está. Os nomes vêm do
/// manifesto, da imagem: a origem deles é o sistema.
pub(crate) fn make_folder(fs: &mut Fs, tx: &mut Tx<'_, Io, Sha>, path: &str) -> Result<u64, Fail> {
    path.split('/')
        .filter(|n| !n.is_empty())
        .try_fold(ROOT_DIR, |dir, name| match fs.lookup(tx, dir, name)? {
            Some((obj, ObjKind::Dir)) => Ok(obj),
            Some(_) => Err(Fail::NotFound),
            None => mkdir(fs, tx, dir, name, SYSTEM),
        })
}

impl Server {
    pub fn new(ep: Handle, volume: Option<Volume>) -> Self {
        Self {
            volume,
            ep,
            files: [const { None }; MAX_FILES],
            opened: None,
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
        // O endpoint de um arquivo não é de pasta nenhuma.
        if !is_folder_badge(ctx.badge) {
            return Err(FsError::NotFound);
        }
        // Sem a pasta aqui, o `svcmgr` não respondeu de qual ela é. Não é
        // `NotFound`: o `policyd` leria "não há regras" (ADR 0099).
        let grant = self
            .grants
            .iter()
            .find(|g| g.badge == ctx.badge)
            .ok_or(FsError::Io)?;
        let found = read_tx(v, |fs, tx| match resolve(fs, tx, ROOT_DIR, &grant.path) {
            Ok((obj, ObjKind::Dir)) => Ok(Some(obj)),
            Err(Fail::NotFound) => Ok(None),
            // Um arquivo no lugar da pasta não é uma pasta que falta.
            Ok(_) => Err(Fail::NotDir),
            Err(e) => Err(e),
        })?;
        let root = match found {
            Some(obj) => obj,
            None if grant.write => write_tx(v, |fs, tx| make_folder(fs, tx, &grant.path))?,
            None => return Err(FsError::NotFound),
        };
        Ok((v, root, grant.write))
    }

    /// Como [`Server::folder`], para o que muda a pasta.
    fn writable(&mut self, ctx: &Contexto) -> Result<(&mut Volume, u64), FsError> {
        match self.folder(ctx)? {
            (v, root, true) => Ok((v, root)),
            _ => Err(FsError::ReadOnly),
        }
    }

    /// A resposta do pedido atendido foi entregue? Um `open` que não chegou a
    /// quem pediu deixa a vaga: ele desistiu (ou morreu) sem o endpoint, e
    /// não tem como fechar o arquivo.
    pub fn settle(&mut self, delivered: bool) {
        if let Some(slot) = self.opened.take()
            && !delivered
            && let Some(f) = self.files[slot].take()
        {
            let _ = ostd::cap::delete(f.cap);
        }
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
        let fixed = fixed_origin(ctx.badge);
        let (v, root, write) = self.folder(ctx)?;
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
            write,
            fixed,
            generation: self.generation,
            cap,
            region: None,
        });
        self.opened = Some(slot);
        Ok(u64::from(cap.raw()))
    }

    fn create(&mut self, ctx: &Contexto, path: &str) -> Result<(), FsError> {
        self.create_labeled(ctx, path, Origin(0))
    }

    fn mkdir(&mut self, ctx: &Contexto, path: &str) -> Result<(), FsError> {
        self.mkdir_labeled(ctx, path, Origin(0))
    }

    fn rename(&mut self, ctx: &Contexto, from: &str, to: &str) -> Result<(), FsError> {
        let fixed = fixed_origin(ctx.badge);
        let (v, root) = self.writable(ctx)?;
        write_tx(v, |fs, tx| {
            rename(fs, tx, root, from, to)?;
            // O nome novo é do serviço de origem fixada: soma a dele.
            let (obj, _) = resolve(fs, tx, root, to)?;
            fs.add_origin(tx, obj, fixed)
        })
    }

    fn remove(&mut self, ctx: &Contexto, path: &str) -> Result<(), FsError> {
        let (v, root) = self.writable(ctx)?;
        write_tx(v, |fs, tx| remove(fs, tx, root, path))
    }

    /// Snapshot é do volume todo: só o dono da memória, que precisa apagar de
    /// vez, os descarta.
    fn drop_ai_snapshots(&mut self, ctx: &Contexto) -> Result<(), FsError> {
        let memoria = self
            .grants
            .iter()
            .any(|g| g.badge == ctx.badge && g.write && g.path == MEMORY_FOLDER);
        let (v, _) = self.writable(ctx)?;
        if !memoria {
            return Err(FsError::ReadOnly);
        }
        write_tx(v, |fs, tx| {
            for s in fs.snapshots(tx)? {
                if s.name.starts_with(AI_SNAPSHOT) {
                    fs.delete_snapshot(tx, &s.name)?;
                }
            }
            Ok(())
        })
    }

    fn origin(&mut self, ctx: &Contexto, path: &str) -> Result<Origin, FsError> {
        let (v, root, _) = self.folder(ctx)?;
        read_tx(v, |fs, tx| {
            let (obj, _) = resolve(fs, tx, root, path)?;
            fs.origin(tx, obj).map(Origin)
        })
    }

    fn create_labeled(
        &mut self,
        ctx: &Contexto,
        path: &str,
        labels: Origin,
    ) -> Result<(), FsError> {
        let labels = stamp(fixed_origin(ctx.badge), labels.0);
        let (v, root) = self.writable(ctx)?;
        write_tx(v, |fs, tx| create(fs, tx, root, path, labels).map(drop))
    }

    fn mkdir_labeled(&mut self, ctx: &Contexto, path: &str, labels: Origin) -> Result<(), FsError> {
        let labels = stamp(fixed_origin(ctx.badge), labels.0);
        let (v, root) = self.writable(ctx)?;
        write_tx(v, |fs, tx| mkdir(fs, tx, root, path, labels).map(drop))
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

    fn write(&mut self, ctx: &Contexto, offset: u64, len: u32) -> Result<(), FsError> {
        self.write_labeled(ctx, offset, len, Origin(0))
    }

    fn write_labeled(
        &mut self,
        ctx: &Contexto,
        offset: u64,
        len: u32,
        labels: Origin,
    ) -> Result<(), FsError> {
        let slot = self.slot(ctx)?;
        let (Some(v), Some(file)) = (self.volume.as_mut(), self.files[slot].as_mut()) else {
            return Err(FsError::NotFound);
        };
        if !file.write {
            return Err(FsError::ReadOnly);
        }
        let (map, max) = file.region.as_ref().ok_or(FsError::Io)?;
        if len > *max {
            return Err(FsError::Io);
        }
        let (obj, labels) = (file.obj, stamp(file.fixed, labels.0));
        let data = &map.bytes()[..len as usize];
        write_tx(v, |fs, tx| fs.write_labeled(tx, obj, offset, data, labels))
    }

    fn truncate(&mut self, ctx: &Contexto, size: u64) -> Result<(), FsError> {
        let slot = self.slot(ctx)?;
        let (Some(v), Some(file)) = (self.volume.as_mut(), self.files[slot].as_ref()) else {
            return Err(FsError::NotFound);
        };
        if !file.write {
            return Err(FsError::ReadOnly);
        }
        let (obj, fixed) = (file.obj, file.fixed);
        write_tx(v, |fs, tx| {
            fs.truncate(tx, obj, size)?;
            fs.add_origin(tx, obj, fixed)
        })
    }

    /// Cada escrita já saiu confirmada.
    fn sync(&mut self, ctx: &Contexto) -> Result<(), FsError> {
        self.slot(ctx).map(drop)
    }
}
