//! `Files@1`, as ferramentas de arquivos da IA (T-845; ADR 0083 e 0085), sobre
//! a pasta do usuário. O que cada uma faz está em [`optfs::files`]; aqui fica
//! o fio e a regra de que um passo R2 ou R3 só acontece com o resgate aceito
//! pelo `policyd` (ADR 0086, item 3).
//!
//! `authorized` é o resultado do resgate do pedido em curso, feito pelo laço
//! antes do despacho. Falha fechada: sem ele, `Denied`.

use core::cell::OnceCell;

use ostd::string::String;
use ostd::vec::Vec;

use catalogo::{FERRAMENTAS, Risco};
use optfs::files::{self, ToolError, USER_FOLDER};
use optfs::{Fs, FsError as Fail, IoError, ObjKind, ROOT_DIR, StoreError, Tx, resolve, seen};

use crate::fs_servidor::{
    Contexto, Files, FilesEntry, FilesError, FilesHit, FilesHits, FilesKind, FilesPage, FilesText,
    Origin,
};
use crate::mount::{Io, Sha, Volume};
use crate::serve::{Server, make_folder, random_salt};

/// Entradas de uma página de `list` e de `search` (o que o contrato aceita).
const PAGE: usize = 8;
const HITS: usize = 3;
/// Maior trecho de `read`.
const TEXT: usize = 3072;

/// Onde ficam os textos de uma resposta, fora de quem os aponta.
pub type Texts = [OnceCell<String>; PAGE];

/// O nome no catálogo do pedido `label`, se ele é uma ferramenta que exige
/// autorização. Vale a interface e o número do método: a versão que o cliente
/// pede não muda o que se confere.
pub fn needs_auth(label: u64) -> Option<&'static str> {
    let method = |l: u64| (l >> 32, l & 0xFFFF);
    FERRAMENTAS
        .iter()
        .find(|f| {
            f.interface == "optimus.fs.Files@1"
                && matches!(f.risco, Risco::R2 | Risco::R3)
                && method(f.rotulo) == method(label)
        })
        .map(|f| f.nome)
}

fn wire(e: Fail) -> FilesError {
    match e {
        Fail::NotFound => FilesError::NotFound,
        Fail::NotDir => FilesError::NotDirectory,
        Fail::IsDir => FilesError::IsDirectory,
        Fail::BadName => FilesError::BadPath,
        Fail::Exists => FilesError::AlreadyExists,
        Fail::NotEmpty => FilesError::NotEmpty,
        Fail::Io(IoError::Full) => FilesError::NoSpace,
        Fail::Io(IoError::BadRequest) => FilesError::TooLarge,
        Fail::ReadOnly | Fail::Io(_) => FilesError::Io,
    }
}

fn store(e: StoreError) -> FilesError {
    match e {
        StoreError::Fs(e) => wire(e),
        StoreError::ReadOnly => FilesError::Io,
    }
}

/// As ferramentas de um pedido.
pub struct Tools<'a> {
    pub server: &'a mut Server,
    pub authorized: bool,
    /// Segundos UTC de agora, se há relógio.
    pub now: Option<u64>,
    texts: &'a Texts,
    entries: Vec<FilesEntry<'a>>,
    hits: Vec<FilesHit<'a>>,
}

impl<'a> Tools<'a> {
    pub fn new(
        server: &'a mut Server,
        authorized: bool,
        now: Option<u64>,
        texts: &'a Texts,
    ) -> Self {
        Self {
            server,
            authorized,
            now,
            texts,
            entries: Vec::new(),
            hits: Vec::new(),
        }
    }

    /// O volume e a pasta do usuário, criada no primeiro uso.
    fn home(&mut self) -> Result<(&mut Volume, u64), FilesError> {
        let v = self.server.volume.as_mut().ok_or(FilesError::Locked)?;
        v.set_now(self.now.unwrap_or(0));
        let found = v
            .read(|fs, tx| match resolve(fs, tx, ROOT_DIR, USER_FOLDER) {
                Ok((obj, ObjKind::Dir)) => Ok(Some(obj)),
                Err(Fail::NotFound) => Ok(None),
                Ok(_) => Err(Fail::NotDir),
                Err(e) => Err(e),
            })
            .map_err(wire)?;
        let root = match found {
            Some(root) => root,
            None => v
                .write(random_salt, |fs, tx| make_folder(fs, tx, USER_FOLDER))
                .map_err(store)?,
        };
        Ok((v, root))
    }

    fn read_tx<R>(
        &mut self,
        f: impl FnOnce(&Fs, &mut Tx<'_, Io, Sha>, u64) -> Result<R, ToolError>,
    ) -> Result<R, FilesError> {
        let (v, root) = self.home()?;
        let mut out = None;
        v.read(|fs, tx| {
            out = Some(f(fs, tx, root));
            Ok(())
        })
        .map_err(wire)?;
        match out {
            Some(Ok(r)) => Ok(r),
            Some(Err(ToolError::NotText)) => Err(FilesError::NotText),
            Some(Err(ToolError::Fs(e))) => Err(wire(e)),
            None => Err(FilesError::Io),
        }
    }

    fn write_tx(
        &mut self,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, Io, Sha>, u64) -> Result<(), Fail>,
    ) -> Result<(), FilesError> {
        let (v, root) = self.home()?;
        v.write(random_salt, |fs, tx| f(fs, tx, root))
            .map_err(store)
    }

    /// Um passo R2 ou R3: sem o resgate aceito, nada.
    fn authorized_tx(
        &mut self,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, Io, Sha>, u64) -> Result<(), Fail>,
    ) -> Result<(), FilesError> {
        if self.server.volume.is_none() {
            return Err(FilesError::Locked);
        }
        if !self.authorized {
            return Err(FilesError::Denied);
        }
        self.write_tx(f)
    }

    /// Guarda `text` na posição `i` e devolve a referência que dura o pedido.
    fn keep(&self, i: usize, text: String) -> Result<&'a str, FilesError> {
        let texts = self.texts;
        let cell = texts.get(i).ok_or(FilesError::Io)?;
        Ok(cell.get_or_init(|| text))
    }
}

/// Nanossegundos no fio.
fn timestamp(secs: u64) -> i64 {
    i64::try_from(secs.saturating_mul(1_000_000_000)).unwrap_or(i64::MAX)
}

impl Files for Tools<'_> {
    fn list(
        &mut self,
        _: &Contexto,
        folder: &str,
        cursor: u64,
    ) -> Result<FilesPage<'_>, FilesError> {
        let (page, next) =
            self.read_tx(|fs, tx, root| Ok(files::list_page(fs, tx, root, folder, cursor, PAGE)?))?;
        self.entries.clear();
        for (i, e) in page.into_iter().enumerate() {
            let name = self.keep(i, e.name)?;
            self.entries.push(FilesEntry {
                name,
                kind: if e.is_dir {
                    FilesKind::Dir
                } else {
                    FilesKind::File
                },
                size: e.size,
                modified: timestamp(e.modified),
                origin: Origin(seen(e.origin)),
            });
        }
        Ok(FilesPage {
            entries: &self.entries,
            next,
        })
    }

    fn search(
        &mut self,
        _: &Contexto,
        query: &str,
        cursor: u64,
    ) -> Result<FilesHits<'_>, FilesError> {
        let (found, next) = self
            .read_tx(|fs, tx, root| Ok(files::search_page(fs, tx, root, query, cursor, HITS)?))?;
        self.hits.clear();
        for (i, h) in found.into_iter().enumerate() {
            let path = self.keep(i, h.path)?;
            self.hits.push(FilesHit {
                path,
                origin: Origin(seen(h.origin)),
            });
        }
        Ok(FilesHits {
            hits: &self.hits,
            next,
        })
    }

    fn read(&mut self, _: &Contexto, path: &str, offset: u64) -> Result<FilesText<'_>, FilesError> {
        let t = self.read_tx(|fs, tx, root| files::read_text(fs, tx, root, path, offset, TEXT))?;
        Ok(FilesText {
            text: self.keep(0, t.text)?,
            next: t.next,
            origin: Origin(seen(t.origin)),
        })
    }

    fn create(
        &mut self,
        _: &Contexto,
        labels: Origin,
        path: &str,
        text: &str,
    ) -> Result<(), FilesError> {
        self.write_tx(|fs, tx, root| files::create_text(fs, tx, root, path, text, labels.0))
    }

    fn restore(&mut self, _: &Contexto, path: &str) -> Result<(), FilesError> {
        self.write_tx(|fs, tx, root| optfs::restore(fs, tx, root, path))
    }

    fn write(
        &mut self,
        _: &Contexto,
        _auth: u64,
        labels: Origin,
        path: &str,
        text: &str,
    ) -> Result<(), FilesError> {
        self.authorized_tx(|fs, tx, root| files::write_text(fs, tx, root, path, text, labels.0))
    }

    fn rename(
        &mut self,
        _: &Contexto,
        _auth: u64,
        labels: Origin,
        from: &str,
        to: &str,
    ) -> Result<(), FilesError> {
        self.authorized_tx(|fs, tx, root| files::move_labeled(fs, tx, root, from, to, labels.0))
    }

    fn trash(&mut self, _: &Contexto, _auth: u64, path: &str) -> Result<(), FilesError> {
        self.authorized_tx(|fs, tx, root| optfs::trash(fs, tx, root, path))
    }

    fn delete_forever(&mut self, _: &Contexto, _auth: u64, path: &str) -> Result<(), FilesError> {
        self.authorized_tx(|fs, tx, root| optfs::remove(fs, tx, root, path))
    }

    fn trust(&mut self, _: &Contexto, _auth: u64, path: &str) -> Result<(), FilesError> {
        self.authorized_tx(|fs, tx, root| files::trust(fs, tx, root, path))
    }

    fn snapshot(&mut self, _: &Contexto) -> Result<u64, FilesError> {
        let now = self.now;
        let (v, _) = self.home()?;
        v.ai_snapshot(random_salt, now).map_err(store)
    }

    /// O desfazer sem autorização de antes da ADR 0100.
    fn undo(&mut self, _: &Contexto, _snapshot: u64) -> Result<u64, FilesError> {
        Err(match self.server.volume {
            None => FilesError::Locked,
            Some(_) => FilesError::Denied,
        })
    }

    fn undo_to(
        &mut self,
        _: &Contexto,
        _auth: u64,
        snapshot: u64,
        made: i64,
    ) -> Result<u64, FilesError> {
        let (now, authorized) = (self.now, self.authorized);
        let (v, _) = self.home()?;
        if !authorized {
            return Err(FilesError::Denied);
        }
        // Só a hora que `snapshot_time` deu, sem arredondar.
        let secs = u64::try_from(made).unwrap_or(u64::MAX) / 1_000_000_000;
        if timestamp(secs) != made {
            return Err(FilesError::NotFound);
        }
        v.ai_undo(random_salt, now, (snapshot, secs), USER_FOLDER)
            .map_err(store)
    }

    fn snapshot_time(&mut self, _: &Contexto, snapshot: u64) -> Result<i64, FilesError> {
        let now = self.now;
        let (v, _) = self.home()?;
        let secs = v.ai_snapshot_time(now, snapshot).map_err(store)?;
        Ok(timestamp(secs))
    }
}
