//! Caminhos, listagem e lixeira do contrato `Directory`
//! (`idl/optimus/fs.oidl`, T-814 e T-815): caminho sempre relativo a uma pasta, e a listagem empacotada em
//! bytes, porque o `oidlc` ainda não devolve `vec` de `struct`.

use alloc::format;
use alloc::string::String;
use optfs_format::Sha256;

use crate::fs::MAX_NAME;
use crate::{BlockIo, Fs, FsError, ObjKind, SYSTEM, Tx};

/// Pasta da lixeira, na raiz da pasta do usuário (ADR 0083, item 5).
pub const TRASH: &str = ".lixeira";

/// Bytes de uma entrada antes do nome: tipo, tamanho e tamanho do nome.
const CABECA: usize = 10;

/// Objeto em `path`, a partir da pasta `dir`. `""` é a própria pasta.
///
/// # Errors
/// [`FsError::BadName`] para caminho absoluto, `.`, `..` ou nome vazio, antes
/// de ler o disco; [`FsError::NotFound`]; [`FsError::NotDir`] quando um nome
/// do meio é arquivo.
pub fn resolve<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    dir: u64,
    path: &str,
) -> Result<(u64, ObjKind), FsError> {
    let nomes = || path.split('/').filter(|_| !path.is_empty());
    if nomes().any(|n| matches!(n, "" | "." | "..") || n.contains('\0')) {
        return Err(FsError::BadName);
    }
    nomes().try_fold((dir, ObjKind::Dir), |(obj, _), nome| {
        fs.lookup(tx, obj, nome)?.ok_or(FsError::NotFound)
    })
}

/// Separa `path` na pasta que o contém (resolvida a partir de `root`) e no
/// nome. `""`, a própria pasta, não tem nome: [`FsError::BadName`].
fn parent<'p, IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &'p str,
) -> Result<(u64, &'p str), FsError> {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    // Um caminho começado por `/` deixaria `dir` vazio.
    if matches!(name, "" | "." | "..") || path.starts_with('/') {
        return Err(FsError::BadName);
    }
    match resolve(fs, tx, root, dir)? {
        (obj, ObjKind::Dir) => Ok((obj, name)),
        _ => Err(FsError::NotDir),
    }
}

/// Cria o arquivo vazio `path`, com as etiquetas `labels` (0: nenhuma, e ele
/// vale `EXTERNAL`).
///
/// # Errors
/// [`FsError::Exists`], [`FsError::BadName`], [`FsError::NotFound`] (falta a
/// pasta), [`FsError::NotDir`].
pub fn create<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
    labels: u8,
) -> Result<u64, FsError> {
    let (dir, name) = parent(fs, tx, root, path)?;
    let obj = fs.create_file(tx, dir, name)?;
    fs.label_new(tx, obj, labels)?;
    Ok(obj)
}

/// Cria a pasta `path`, com as etiquetas `labels` do nome dela.
///
/// # Errors
/// Como [`create`].
pub fn mkdir<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
    labels: u8,
) -> Result<u64, FsError> {
    let (dir, name) = parent(fs, tx, root, path)?;
    let obj = fs.mkdir(tx, dir, name)?;
    fs.label_new(tx, obj, labels)?;
    Ok(obj)
}

/// Apaga de vez o arquivo ou a pasta vazia `path`.
///
/// # Errors
/// [`FsError::NotFound`], [`FsError::NotEmpty`], [`FsError::BadName`].
pub fn remove<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
) -> Result<(), FsError> {
    let (dir, name) = parent(fs, tx, root, path)?;
    fs.unlink(tx, dir, name)
}

/// Move `from` para `to`, sem sobrescrever. Uma pasta não vai para dentro de
/// si mesma ([`FsError::BadName`]).
///
/// # Errors
/// [`FsError::NotFound`], [`FsError::Exists`], [`FsError::BadName`],
/// [`FsError::NotDir`].
pub fn rename<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    from: &str,
    to: &str,
) -> Result<(), FsError> {
    // Sem link e sem `..`, estar dentro é ter `from/` no começo.
    if to.strip_prefix(from).is_some_and(|r| r.starts_with('/')) {
        return Err(FsError::BadName);
    }
    let (dir, name) = parent(fs, tx, root, from)?;
    let (to_dir, to_name) = parent(fs, tx, root, to)?;
    fs.rename_entry(tx, dir, name, to_dir, to_name)
}

/// Primeiro `nome~N` que não existe em `dir`, encurtando `nome` para caber.
fn free_name<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    dir: u64,
    name: &str,
) -> Result<String, FsError> {
    let mut n = 1u32;
    loop {
        let suffix = format!("~{n}");
        let mut end = name.len().min(MAX_NAME - suffix.len());
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        let candidate = format!("{}{suffix}", &name[..end]);
        if fs.lookup(tx, dir, &candidate)?.is_none() {
            return Ok(candidate);
        }
        n = n.checked_add(1).ok_or(FsError::Exists)?;
    }
}

/// Garante as pastas de `dirs` (um caminho) a partir de `from`. Um arquivo no
/// meio do caminho é posto de lado com outro nome. Cada uma fica com as
/// etiquetas da de mesmo caminho a partir de `like`, para o nome não perder a
/// origem; sem `like`, são do sistema.
fn ensure_dirs<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    from: u64,
    dirs: &str,
    mut like: Option<u64>,
) -> Result<u64, FsError> {
    let mut at = from;
    for name in dirs.split('/').filter(|n| !n.is_empty()) {
        let mut labels = None;
        if let Some(dir) = like {
            let (obj, _) = fs.lookup(tx, dir, name)?.ok_or(FsError::NotFound)?;
            like = Some(obj);
            labels = Some(fs.origin(tx, obj)?);
        }
        at = match fs.lookup(tx, at, name)? {
            Some((obj, ObjKind::Dir)) => {
                fs.add_origin(tx, obj, labels.unwrap_or(0))?;
                obj
            }
            other => {
                if other.is_some() {
                    let aside = free_name(fs, tx, at, name)?;
                    fs.rename_entry(tx, at, name, at, &aside)?;
                }
                let obj = fs.mkdir(tx, at, name)?;
                fs.label_new(tx, obj, labels.unwrap_or(SYSTEM))?;
                obj
            }
        };
    }
    Ok(at)
}

/// Se `path` é a própria lixeira ou está nela.
pub(crate) fn in_trash(path: &str) -> bool {
    path.split('/').next() == Some(TRASH)
}

/// Move `path` para `.lixeira/path`, dentro de `root`. Se já houver um lá com
/// o mesmo caminho, o antigo vira `nome~N` e o novo fica com o nome.
///
/// # Errors
/// [`FsError::NotFound`]; [`FsError::BadName`] para a lixeira e o que está nela.
pub fn trash<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
) -> Result<(), FsError> {
    if in_trash(path) {
        return Err(FsError::BadName);
    }
    let (dir, name) = parent(fs, tx, root, path)?;
    fs.lookup(tx, dir, name)?.ok_or(FsError::NotFound)?;
    let bin = ensure_dirs(fs, tx, root, TRASH, None)?;
    let old_dirs = path.rsplit_once('/').map_or("", |(d, _)| d);
    let to_dir = ensure_dirs(fs, tx, bin, old_dirs, Some(root))?;
    if fs.lookup(tx, to_dir, name)?.is_some() {
        let aside = free_name(fs, tx, to_dir, name)?;
        fs.rename_entry(tx, to_dir, name, to_dir, &aside)?;
    }
    fs.rename_entry(tx, dir, name, to_dir, name)
}

/// Tira de `.lixeira/path` e devolve a `path`, recriando as pastas do caminho.
///
/// # Errors
/// [`FsError::NotFound`] se não está na lixeira; [`FsError::Exists`] se o
/// lugar antigo já está ocupado.
pub fn restore<IO: BlockIo, H: Sha256>(
    fs: &mut Fs,
    tx: &mut Tx<'_, IO, H>,
    root: u64,
    path: &str,
) -> Result<(), FsError> {
    if in_trash(path) {
        return Err(FsError::BadName);
    }
    let Some((bin, ObjKind::Dir)) = fs.lookup(tx, root, TRASH)? else {
        return Err(FsError::NotFound);
    };
    let (dir, name) = parent(fs, tx, bin, path)?;
    fs.lookup(tx, dir, name)?.ok_or(FsError::NotFound)?;
    let old_dirs = path.rsplit_once('/').map_or("", |(d, _)| d);
    // Sem `ensure_dirs`: aqui um arquivo no caminho é do usuário e fica.
    let (mut to_dir, mut like) = (root, bin);
    for part in old_dirs.split('/').filter(|n| !n.is_empty()) {
        like = fs.lookup(tx, like, part)?.ok_or(FsError::NotFound)?.0;
        to_dir = match fs.lookup(tx, to_dir, part)? {
            Some((obj, ObjKind::Dir)) => obj,
            Some(_) => return Err(FsError::Exists),
            None => {
                let obj = fs.mkdir(tx, to_dir, part)?;
                let labels = fs.origin(tx, like)?;
                fs.label_new(tx, obj, labels)?;
                obj
            }
        };
    }
    fs.rename_entry(tx, dir, name, to_dir, name)
}

/// Empacota em `out` as entradas de `dir` a partir da posição `start`, só as
/// que couberem inteiras, e devolve os bytes usados (0: a pasta acabou). Cada
/// entrada: tipo (0 arquivo, 1 pasta), tamanho (`u64` little-endian), tamanho
/// do nome e o nome. `out` precisa caber a maior entrada (265 bytes).
///
/// # Errors
/// [`FsError::NotDir`] se `dir` não é pasta.
pub fn list_packed<IO: BlockIo, H: Sha256>(
    fs: &Fs,
    tx: &mut Tx<'_, IO, H>,
    dir: u64,
    start: u32,
    out: &mut [u8],
) -> Result<usize, FsError> {
    let mut usado = 0;
    let entradas = fs.readdir(tx, dir)?;
    for (nome, obj, kind) in entradas.iter().skip(start as usize) {
        let n = u8::try_from(nome.len()).map_err(|_| FsError::BadName)?;
        let fim = usado + CABECA + nome.len();
        let Some(e) = out.get_mut(usado..fim) else {
            break;
        };
        e[0] = u8::from(*kind == ObjKind::Dir);
        e[1..9].copy_from_slice(&fs.stat(tx, *obj)?.size.to_le_bytes());
        e[9] = n;
        e[CABECA..].copy_from_slice(nome.as_bytes());
        usado = fim;
    }
    Ok(usado)
}

#[cfg(test)]
mod tests {
    use crate::sim::Sim;
    use crate::{Allocator, Fs, FsError, ObjKind, Tx};
    use alloc::string::String;
    use alloc::vec::Vec;
    use optfs_format::Sha256;

    use super::{list_packed, resolve};

    struct Fake;
    impl Sha256 for Fake {
        fn sha256(&self, data: &[u8]) -> [u8; 32] {
            let mut out = [0u8; 32];
            for (i, b) in data.iter().enumerate() {
                let s = &mut out[i % 32];
                *s = s.wrapping_mul(31).wrapping_add(*b);
            }
            out
        }
    }

    /// `docs/` (com `nota.txt`, 3 bytes, e `sub/`) e `a.bin` (vazio) na raiz.
    fn com_volume(f: impl FnOnce(&Fs, &mut Tx<'_, Sim, Fake>, u64)) {
        let mut d = Sim::new(4096);
        let mut al = Allocator::new(4096);
        let mut tx = Tx::new(&mut d, &Fake, &mut al, 2, 1);
        let mut fs = Fs::create(&mut tx, [5; 32]).unwrap();
        let docs = fs.mkdir(&mut tx, 1, "docs").unwrap();
        let nota = fs.create_file(&mut tx, docs, "nota.txt").unwrap();
        fs.write(&mut tx, nota, 0, b"ola").unwrap();
        fs.mkdir(&mut tx, docs, "sub").unwrap();
        fs.create_file(&mut tx, 1, "a.bin").unwrap();
        f(&fs, &mut tx, docs);
    }

    /// (tipo, tamanho, nome) de cada entrada empacotada.
    fn entradas(mut b: &[u8]) -> Vec<(u8, u64, String)> {
        let mut v = Vec::new();
        while !b.is_empty() {
            let size = u64::from_le_bytes(b[1..9].try_into().unwrap());
            let n = usize::from(b[9]);
            let nome = String::from_utf8(b[10..10 + n].to_vec()).unwrap();
            v.push((b[0], size, nome));
            b = &b[10 + n..];
        }
        v.sort_by(|a, b| a.2.cmp(&b.2));
        v
    }

    #[test]
    fn caminho_relativo_chega_ao_objeto() {
        com_volume(|fs, tx, docs| {
            assert_eq!(resolve(fs, tx, 1, ""), Ok((1, ObjKind::Dir)));
            assert_eq!(resolve(fs, tx, 1, "docs"), Ok((docs, ObjKind::Dir)));
            let nota = resolve(fs, tx, 1, "docs/nota.txt").unwrap();
            assert_eq!(nota.1, ObjKind::File);
            assert_eq!(resolve(fs, tx, docs, "nota.txt"), Ok(nota));
        });
    }

    #[test]
    fn caminho_que_nao_existe_ou_atravessa_arquivo() {
        com_volume(|fs, tx, _| {
            assert_eq!(resolve(fs, tx, 1, "nada"), Err(FsError::NotFound));
            assert_eq!(resolve(fs, tx, 1, "docs/nada/x"), Err(FsError::NotFound));
            assert_eq!(resolve(fs, tx, 1, "a.bin/x"), Err(FsError::NotDir));
        });
    }

    #[test]
    fn caminho_que_sai_da_pasta_ou_tem_nome_vazio_e_recusado() {
        com_volume(|fs, tx, docs| {
            let ruins = [
                "..", "../a.bin", "sub/..", ".", "/", "/a.bin", "sub/", "sub//x", "a\0b",
            ];
            for p in ruins {
                assert_eq!(resolve(fs, tx, docs, p), Err(FsError::BadName), "{p:?}");
            }
            // O nome ruim vale mesmo depois de um que não existe.
            assert_eq!(resolve(fs, tx, docs, "nada/.."), Err(FsError::BadName));
        });
    }

    #[test]
    fn listagem_traz_tipo_tamanho_e_nome() {
        com_volume(|fs, tx, docs| {
            let mut out = [0u8; 3072];
            let n = list_packed(fs, tx, docs, 0, &mut out).unwrap();
            assert_eq!(
                entradas(&out[..n]),
                [(0, 3, "nota.txt".into()), (1, 0, "sub".into())]
            );
            assert_eq!(list_packed(fs, tx, docs, 2, &mut out), Ok(0));
        });
    }

    #[test]
    fn listagem_que_nao_cabe_continua_da_posicao_pedida() {
        com_volume(|fs, tx, docs| {
            // Cabe uma entrada por vez.
            let mut out = [0u8; 20];
            let mut tudo = Vec::new();
            for start in 0.. {
                let n = list_packed(fs, tx, docs, start, &mut out).unwrap();
                if n == 0 {
                    break;
                }
                let e = entradas(&out[..n]);
                assert_eq!(e.len(), 1);
                tudo.extend(e);
            }
            assert_eq!(tudo.len(), 2);
        });
    }

    #[test]
    fn listar_arquivo_da_erro() {
        com_volume(|fs, tx, docs| {
            let (nota, _) = resolve(fs, tx, docs, "nota.txt").unwrap();
            let mut out = [0u8; 64];
            assert_eq!(list_packed(fs, tx, nota, 0, &mut out), Err(FsError::NotDir));
        });
    }
}
