//! O que as ferramentas de arquivos da IA (`Files@1`, ADR 0083 e 0085; T-845)
//! fazem na pasta do usuário. Todo caminho parte dela ([`crate::resolve`]).
//!
//! Aqui não há autorização: quem confere o resgate no `policyd` é o serviço,
//! antes de chamar.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use optfs_format::Sha256;

use crate::path::in_trash;
use crate::{
    BlockIo, EXTERNAL, Fs, FsError, ObjKind, TRASH, Tx, create, rename, resolve, stamp, trash,
};

/// Pasta do usuário, na raiz do volume: a das ferramentas da IA.
pub const USER_FOLDER: &str = "user";
/// Maior caminho do contrato.
const MAX_PATH: usize = 1024;

/// Uma entrada de `files.list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Nome.
    pub name: String,
    /// É pasta.
    pub is_dir: bool,
    /// Bytes (0 numa pasta).
    pub size: u64,
    /// Segundos UTC da última escrita; 0 se não se sabe.
    pub modified: u64,
    /// Etiquetas.
    pub origin: u8,
}

/// Um achado de `files.search`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// Caminho a partir da pasta do usuário.
    pub path: String,
    /// Etiquetas.
    pub origin: u8,
}

/// Um trecho de `files.read`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    /// O trecho.
    pub text: String,
    /// Onde começa o próximo; 0 se o arquivo acabou.
    pub next: u64,
    /// Etiquetas do arquivo.
    pub origin: u8,
}

/// Por que um arquivo não se lê como texto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolError {
    /// O erro do volume.
    Fs(FsError),
    /// Não é texto em UTF-8.
    NotText,
}

impl From<FsError> for ToolError {
    fn from(e: FsError) -> Self {
        Self::Fs(e)
    }
}

/// As entradas de `dir`, em ordem de nome, sem a lixeira quando `dir` é a
/// própria pasta do usuário (`top`).
fn entries<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    dir: u64,
    top: bool,
) -> Result<Vec<(String, u64, ObjKind)>, FsError> {
    let mut all = fs.readdir(tx, dir)?;
    all.retain(|e| !(top && e.0 == TRASH));
    all.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    Ok(all)
}

/// Até `max` entradas da pasta `folder` a partir da posição `cursor`, e o
/// cursor da próxima página (0: acabou).
///
/// # Errors
/// [`FsError::NotDir`], [`FsError::NotFound`], [`FsError::BadName`].
pub fn list_page<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    folder: &str,
    cursor: u64,
    max: usize,
) -> Result<(Vec<Entry>, u64), FsError> {
    let (dir, kind) = resolve(fs, tx, root, folder)?;
    if kind != ObjKind::Dir {
        return Err(FsError::NotDir);
    }
    let all = entries(fs, tx, dir, dir == root)?;
    let from = usize::try_from(cursor).unwrap_or(usize::MAX).min(all.len());
    let mut page = Vec::new();
    for (name, obj, kind) in all.iter().skip(from).take(max) {
        page.push(Entry {
            name: name.clone(),
            is_dir: *kind == ObjKind::Dir,
            size: fs.stat(tx, *obj)?.size,
            modified: fs.modified(tx, *obj)?,
            origin: fs.origin(tx, *obj)?,
        });
    }
    let end = from + page.len();
    let next = if end < all.len() { end as u64 } else { 0 };
    Ok((page, next))
}

/// Até `max` arquivos e pastas cujo nome contém `query`, sem distinguir
/// maiúsculas, a partir do achado `cursor`; a lixeira fica de fora.
///
/// # Errors
/// Erros da árvore.
pub fn search_page<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    query: &str,
    cursor: u64,
    max: usize,
) -> Result<(Vec<Hit>, u64), FsError> {
    let query = query.to_lowercase();
    let (mut hits, mut skip) = (Vec::new(), cursor);
    // Sem recursão: a pilha do serviço é pequena e a pasta, funda o quanto
    // quiserem. O topo da pilha é o próximo em ordem de nome.
    let mut todo: Vec<(u64, String, String, ObjKind)> = Vec::new();
    let push = |todo: &mut Vec<_>, at: &str, list: Vec<(String, u64, ObjKind)>| {
        for (name, obj, kind) in list.into_iter().rev() {
            let path = format!("{at}{name}");
            todo.push((obj, path, name, kind));
        }
    };
    push(&mut todo, "", entries(fs, tx, root, true)?);
    while let Some((obj, path, name, kind)) = todo.pop() {
        if path.len() > MAX_PATH {
            continue;
        }
        if name.to_lowercase().contains(&query) {
            if skip > 0 {
                skip -= 1;
            } else if hits.len() == max {
                return Ok((hits, cursor + max as u64));
            } else {
                let origin = fs.origin(tx, obj)?;
                hits.push(Hit {
                    path: path.clone(),
                    origin,
                });
            }
        }
        if kind == ObjKind::Dir {
            let at = format!("{path}/");
            push(&mut todo, &at, entries(fs, tx, obj, false)?);
        }
    }
    Ok((hits, 0))
}

/// O arquivo em `path`.
fn file<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
) -> Result<u64, FsError> {
    match resolve(fs, tx, root, path)? {
        (obj, ObjKind::File) => Ok(obj),
        _ => Err(FsError::IsDir),
    }
}

/// Até `max` bytes de texto a partir de `offset`, sem partir um caractere.
/// `max` de 4 ou mais sempre avança.
///
/// # Errors
/// [`ToolError::NotText`] fora de UTF-8 (ou `offset` no meio de um caractere);
/// [`FsError::IsDir`], [`FsError::NotFound`].
pub fn read_text<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
    offset: u64,
    max: usize,
) -> Result<Text, ToolError> {
    let obj = file(fs, tx, root, path)?;
    let size = fs.stat(tx, obj)?.size;
    let mut data = fs.read(tx, obj, offset, max)?;
    let more = offset.saturating_add(data.len() as u64) < size;
    if let Err(e) = core::str::from_utf8(&data) {
        // Um caractere cortado no fim do pedaço fica para o próximo.
        if e.error_len().is_some() || !more || e.valid_up_to() == 0 {
            return Err(ToolError::NotText);
        }
        data.truncate(e.valid_up_to());
    }
    let end = offset.saturating_add(data.len() as u64);
    Ok(Text {
        text: String::from_utf8(data).map_err(|_| ToolError::NotText)?,
        next: if end < size { end } else { 0 },
        origin: fs.origin(tx, obj)?,
    })
}

/// Recusa um caminho da lixeira: o que está lá só sai por `restore` ou por
/// `files.delete_forever`, que pergunta (ADR 0100, item 1).
fn outside_trash(path: &str) -> Result<(), FsError> {
    if in_trash(path) {
        return Err(FsError::BadName);
    }
    Ok(())
}

/// Cria `path` com `text`; não sobrescreve.
///
/// # Errors
/// Como [`create`], e [`FsError::BadName`] na lixeira.
pub fn create_text<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
    text: &str,
    labels: u8,
) -> Result<(), FsError> {
    outside_trash(path)?;
    let labels = stamp(0, labels);
    let obj = create(fs, tx, root, path, labels)?;
    fs.write(tx, obj, 0, text.as_bytes())
}

/// Troca o conteúdo do arquivo `path` por `text`. A origem só cresce: a do
/// conteúdo velho fica junto da nova. O arquivo antigo vai inteiro para a
/// lixeira, se tinha conteúdo (ADR 0100, item 1): snapshots expiram, e trocar
/// texto não pergunta nada.
///
/// # Errors
/// [`FsError::NotFound`], [`FsError::IsDir`], [`FsError::BadName`] na lixeira.
pub fn write_text<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
    text: &str,
    labels: u8,
) -> Result<(), FsError> {
    outside_trash(path)?;
    let old = file(fs, tx, root, path)?;
    let labels = stamp(0, labels);
    if fs.stat(tx, old)?.size == 0 {
        return fs.write_labeled(tx, old, 0, text.as_bytes(), labels);
    }
    let labels = fs.origin(tx, old)? | labels;
    trash(fs, tx, root, path)?;
    create_text(fs, tx, root, path, text, labels)
}

/// Move `from` para `to`, somando a `labels` de quem escolheu o nome novo:
/// um nome tirado de texto de fora não volta a valer como do usuário.
///
/// # Errors
/// Como [`rename`], e [`FsError::BadName`] de ou para a lixeira.
pub fn move_labeled<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    from: &str,
    to: &str,
    labels: u8,
) -> Result<(), FsError> {
    outside_trash(from)?;
    outside_trash(to)?;
    rename(fs, tx, root, from, to)?;
    let (obj, _) = resolve(fs, tx, root, to)?;
    fs.add_origin(tx, obj, stamp(0, labels))
}

/// `files.trust` (R3): o usuário passa a confiar no arquivo `path`. Sai
/// `EXTERNAL` e entra `USER`. É o único lugar que tira uma etiqueta.
///
/// # Errors
/// [`FsError::NotFound`], [`FsError::IsDir`].
pub fn trust<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
) -> Result<(), FsError> {
    let obj = file(fs, tx, root, path)?;
    let old = fs.origin(tx, obj)?;
    if old & EXTERNAL == 0 {
        return Ok(());
    }
    fs.trust_origin(tx, obj, old)
}
