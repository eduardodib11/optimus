//! `Files@1` sobre o volume em memória: o mesmo que o `optfsd` faz
//! (`services/optfsd/src/tools.rs`), com as funções de [`optfs::files`] e o fio
//! gerado do contrato.

use std::cell::OnceCell;

use optfs::files::{self, ToolError, USER_FOLDER};
use optfs::{Fs, FsError as Fail, IoError, StoreError, Tx, seen};

use crate::fio_arquivos::{
    Contexto, Files, FilesEntry, FilesError, FilesHit, FilesHits, FilesKind, FilesPage, FilesText,
    Origin,
};
use crate::volume::{Disco, Sha, Volume, sal};

/// Entradas de uma página de `list` e de `search`.
const PAGINA: usize = 8;
const ACHADOS: usize = 3;
/// Maior trecho de `read`.
const TEXTO: usize = 3072;

/// Os textos de uma resposta, fora de quem os aponta.
pub type Textos = [OnceCell<String>; PAGINA];

fn no_fio(e: Fail) -> FilesError {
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

fn do_volume(e: StoreError) -> FilesError {
    match e {
        StoreError::Fs(e) => no_fio(e),
        StoreError::ReadOnly => FilesError::Io,
    }
}

/// As ferramentas de um pedido.
pub struct Ferramentas<'a> {
    volume: &'a Volume,
    autorizado: bool,
    agora: u64,
    textos: &'a Textos,
    entradas: Vec<FilesEntry<'a>>,
    achados: Vec<FilesHit<'a>>,
}

impl<'a> Ferramentas<'a> {
    /// `autorizado`: o `policyd` aceitou o resgate deste pedido.
    pub fn novas(volume: &'a Volume, autorizado: bool, agora: u64, textos: &'a Textos) -> Self {
        Self {
            volume,
            autorizado,
            agora,
            textos,
            entradas: Vec::new(),
            achados: Vec::new(),
        }
    }

    fn le<R>(
        &self,
        f: impl FnOnce(&Fs, &mut Tx<'_, Disco, Sha>, u64) -> Result<R, ToolError>,
    ) -> Result<R, FilesError> {
        let mut saida = None;
        self.volume
            .le(|fs, tx, raiz| {
                saida = Some(f(fs, tx, raiz));
                Ok(())
            })
            .map_err(no_fio)?;
        match saida {
            Some(Ok(r)) => Ok(r),
            Some(Err(ToolError::NotText)) => Err(FilesError::NotText),
            Some(Err(ToolError::Fs(e))) => Err(no_fio(e)),
            None => Err(FilesError::Io),
        }
    }

    fn grava(
        &self,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, Disco, Sha>, u64) -> Result<(), Fail>,
    ) -> Result<(), FilesError> {
        let agora = self.agora;
        self.volume.com(|v| v.set_now(agora));
        self.volume.muda(f).map_err(do_volume)
    }

    /// Um passo R2 ou R3: sem o resgate aceito, nada.
    fn autorizada(
        &self,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, Disco, Sha>, u64) -> Result<(), Fail>,
    ) -> Result<(), FilesError> {
        if !self.autorizado {
            return Err(FilesError::Denied);
        }
        self.grava(f)
    }

    fn guarda(&self, i: usize, texto: String) -> Result<&'a str, FilesError> {
        let textos = self.textos;
        let cela = textos.get(i).ok_or(FilesError::Io)?;
        Ok(cela.get_or_init(|| texto))
    }
}

pub fn instante(segundos: u64) -> i64 {
    i64::try_from(segundos.saturating_mul(1_000_000_000)).unwrap_or(i64::MAX)
}

impl Files for Ferramentas<'_> {
    fn list(
        &mut self,
        _: &Contexto,
        folder: &str,
        cursor: u64,
    ) -> Result<FilesPage<'_>, FilesError> {
        let (pagina, next) =
            self.le(|fs, tx, r| Ok(files::list_page(fs, tx, r, folder, cursor, PAGINA)?))?;
        self.entradas.clear();
        for (i, e) in pagina.into_iter().enumerate() {
            let name = self.guarda(i, e.name)?;
            self.entradas.push(FilesEntry {
                name,
                kind: if e.is_dir {
                    FilesKind::Dir
                } else {
                    FilesKind::File
                },
                size: e.size,
                modified: instante(e.modified),
                origin: Origin(seen(e.origin)),
            });
        }
        Ok(FilesPage {
            entries: &self.entradas,
            next,
        })
    }

    fn search(
        &mut self,
        _: &Contexto,
        query: &str,
        cursor: u64,
    ) -> Result<FilesHits<'_>, FilesError> {
        let (vistos, next) =
            self.le(|fs, tx, r| Ok(files::search_page(fs, tx, r, query, cursor, ACHADOS)?))?;
        self.achados.clear();
        for (i, h) in vistos.into_iter().enumerate() {
            let path = self.guarda(i, h.path)?;
            self.achados.push(FilesHit {
                path,
                origin: Origin(seen(h.origin)),
            });
        }
        Ok(FilesHits {
            hits: &self.achados,
            next,
        })
    }

    fn read(&mut self, _: &Contexto, path: &str, offset: u64) -> Result<FilesText<'_>, FilesError> {
        let t = self.le(|fs, tx, r| files::read_text(fs, tx, r, path, offset, TEXTO))?;
        Ok(FilesText {
            text: self.guarda(0, t.text)?,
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
        self.grava(|fs, tx, r| files::create_text(fs, tx, r, path, text, labels.0))
    }

    fn restore(&mut self, _: &Contexto, path: &str) -> Result<(), FilesError> {
        self.grava(|fs, tx, r| optfs::restore(fs, tx, r, path))
    }

    fn write(
        &mut self,
        _: &Contexto,
        _auth: u64,
        labels: Origin,
        path: &str,
        text: &str,
    ) -> Result<(), FilesError> {
        self.autorizada(|fs, tx, r| files::write_text(fs, tx, r, path, text, labels.0))
    }

    fn rename(
        &mut self,
        _: &Contexto,
        _auth: u64,
        labels: Origin,
        from: &str,
        to: &str,
    ) -> Result<(), FilesError> {
        self.autorizada(|fs, tx, r| files::move_labeled(fs, tx, r, from, to, labels.0))
    }

    fn trash(&mut self, _: &Contexto, _auth: u64, path: &str) -> Result<(), FilesError> {
        self.autorizada(|fs, tx, r| optfs::trash(fs, tx, r, path))
    }

    fn delete_forever(&mut self, _: &Contexto, _auth: u64, path: &str) -> Result<(), FilesError> {
        self.autorizada(|fs, tx, r| optfs::remove(fs, tx, r, path))
    }

    fn trust(&mut self, _: &Contexto, _auth: u64, path: &str) -> Result<(), FilesError> {
        self.autorizada(|fs, tx, r| files::trust(fs, tx, r, path))
    }

    fn snapshot(&mut self, _: &Contexto) -> Result<u64, FilesError> {
        let agora = Some(self.agora);
        self.volume
            .com(|v| v.ai_snapshot(sal, agora))
            .map_err(do_volume)
    }

    /// Sem autorização não há desfazer (ADR 0100, item 2).
    fn undo(&mut self, _: &Contexto, _snapshot: u64) -> Result<u64, FilesError> {
        Err(FilesError::Denied)
    }

    fn undo_to(
        &mut self,
        _: &Contexto,
        _auth: u64,
        snapshot: u64,
        made: i64,
    ) -> Result<u64, FilesError> {
        if !self.autorizado {
            return Err(FilesError::Denied);
        }
        let agora = Some(self.agora);
        let segundos = u64::try_from(made).unwrap_or(u64::MAX) / 1_000_000_000;
        if instante(segundos) != made {
            return Err(FilesError::NotFound);
        }
        self.volume
            .com(|v| v.ai_undo(sal, agora, (snapshot, segundos), USER_FOLDER))
            .map_err(do_volume)
    }

    fn snapshot_time(&mut self, _: &Contexto, snapshot: u64) -> Result<i64, FilesError> {
        let agora = Some(self.agora);
        self.volume
            .com(|v| v.ai_snapshot_time(agora, snapshot))
            .map(instante)
            .map_err(do_volume)
    }
}
