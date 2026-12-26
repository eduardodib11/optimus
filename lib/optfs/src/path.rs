//! Caminhos e listagem do contrato `Directory` (`idl/optimus/fs.oidl`,
//! T-814): caminho sempre relativo a uma pasta, e a listagem empacotada em
//! bytes, porque o `oidlc` ainda não devolve `vec` de `struct`.

use optfs_format::Sha256;

use crate::{BlockIo, Fs, FsError, ObjKind, Tx};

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
