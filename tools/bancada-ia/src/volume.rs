//! A pasta do usuário num volume `OptFS` de verdade, cifrado, num disco em
//! memória: os mesmos caminhos, origens, lixeira e snapshots do sistema.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use optcrypt::secret::Secret;
use optfs::files::USER_FOLDER;
use optfs::{
    AI_SNAPSHOT, BlockIo, Fs, FsError, IoError, ObjKind, ROOT_DIR, SYSTEM, Store, StoreError, Tx,
    VolumeKeys, create, format_volume, mkdir, mount_volume, resolve, trash,
};
use optfs_format::{BLOCK_SIZE, HeaderAead, KEYSLOT_LEN, MAX_KEYSLOTS, Sha256, VolumeHeader};

/// Blocos do disco: 32 MiB, muito mais do que as tarefas gravam.
const BLOCOS: usize = 8192;
const UUID: [u8; 16] = *b"optimus.bancada\0";
const NOMES: [u8; 32] = [4; 32];

/// Disco em memória.
pub struct Disco(Vec<u8>);

impl BlockIo for Disco {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK_SIZE) as u64
    }

    fn read(&mut self, block: u64, buf: &mut [u8; BLOCK_SIZE]) -> Result<(), IoError> {
        let at = usize::try_from(block).map_err(|_| IoError::Io)? * BLOCK_SIZE;
        buf.copy_from_slice(self.0.get(at..at + BLOCK_SIZE).ok_or(IoError::Io)?);
        Ok(())
    }

    fn write(&mut self, block: u64, buf: &[u8; BLOCK_SIZE]) -> Result<(), IoError> {
        let at = usize::try_from(block).map_err(|_| IoError::Io)? * BLOCK_SIZE;
        self.0
            .get_mut(at..at + BLOCK_SIZE)
            .ok_or(IoError::Io)?
            .copy_from_slice(buf);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), IoError> {
        Ok(())
    }
}

/// SHA-256 do `optcrypt`.
pub struct Sha;

impl Sha256 for Sha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

/// O sal de uma época nova: diferente a cada vez, sem sorteio (é de teste).
#[allow(
    clippy::unnecessary_wraps,
    reason = "é a assinatura que o `optfs` pede"
)]
pub(crate) fn sal() -> Option<[u8; 32]> {
    thread_local!(static N: Cell<u32> = const { Cell::new(0) });
    let n = N.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    let mut s = [9; 32];
    s[..4].copy_from_slice(&n.to_le_bytes());
    Some(s)
}

fn chaves() -> VolumeKeys {
    VolumeKeys {
        header: Secret::take(&mut [1; 32]),
        meta: Secret::take(&mut [2; 32]),
        data: Secret::take(&mut [3; 32]),
    }
}

/// Um arquivo ou pasta no fim de um pedido.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arquivo {
    /// O texto; vazio numa pasta.
    pub conteudo: String,
    /// As etiquetas de origem.
    pub etiquetas: u8,
    /// É pasta.
    pub pasta: bool,
}

/// O volume, partilhado entre as ferramentas e a memória.
#[derive(Clone)]
pub struct Volume(Rc<RefCell<Store<Disco, Sha>>>);

/// O que falhou ao montar o cenário.
fn defeito(e: impl std::fmt::Debug) -> String {
    format!("volume da bancada: {e:?}")
}

impl Volume {
    /// Um volume com a pasta do usuário vazia.
    ///
    /// # Errors
    /// Se o `optfs` recusar a formatação.
    pub fn novo() -> Result<Self, String> {
        let header = VolumeHeader {
            aead: HeaderAead::ChaCha20Poly1305,
            uuid: UUID,
            keyslots: [[0; KEYSLOT_LEN]; MAX_KEYSLOTS],
            used: 1,
        };
        let mut disco = Disco(vec![0; BLOCOS * BLOCK_SIZE]);
        let salt = sal().ok_or("sem sal")?;
        format_volume(&mut disco, &Sha, &header, chaves(), NOMES, 0, &salt).map_err(defeito)?;
        let montado = mount_volume(&mut disco, &Sha, UUID, 0, chaves()).map_err(defeito)?;
        let v = Self(Rc::new(RefCell::new(Store::new(
            disco, Sha, montado, NOMES,
        ))));
        v.0.borrow_mut()
            .write(sal, |fs, tx| {
                mkdir(fs, tx, ROOT_DIR, USER_FOLDER, SYSTEM).map(drop)
            })
            .map_err(defeito)?;
        Ok(v)
    }

    pub(crate) fn com<R>(&self, f: impl FnOnce(&mut Store<Disco, Sha>) -> R) -> R {
        f(&mut self.0.borrow_mut())
    }

    /// Roda `f` sobre a pasta do usuário, sem mudar nada.
    pub(crate) fn le<R>(
        &self,
        f: impl FnOnce(&Fs, &mut Tx<'_, Disco, Sha>, u64) -> Result<R, FsError>,
    ) -> Result<R, FsError> {
        self.com(|v| {
            v.read(|fs, tx| {
                let (raiz, _) = resolve(fs, tx, ROOT_DIR, USER_FOLDER)?;
                f(fs, tx, raiz)
            })
        })
    }

    /// Muda a pasta do usuário e confirma.
    pub(crate) fn muda<R>(
        &self,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, Disco, Sha>, u64) -> Result<R, FsError>,
    ) -> Result<R, StoreError> {
        self.com(|v| {
            v.write(sal, |fs, tx| {
                let (raiz, _) = resolve(fs, tx, ROOT_DIR, USER_FOLDER)?;
                f(fs, tx, raiz)
            })
        })
    }

    /// Cria `caminho` e as pastas que faltam. Um caminho que termina em `/` é
    /// uma pasta.
    ///
    /// # Errors
    /// Se o caminho não presta.
    pub fn poe(&self, caminho: &str, conteudo: &str, etiquetas: u8) -> Result<(), String> {
        let limpo = caminho.trim_end_matches('/');
        let pasta = limpo.len() < caminho.len();
        self.muda(|fs, tx, raiz| {
            for (i, _) in limpo.match_indices('/') {
                match mkdir(fs, tx, raiz, &limpo[..i], etiquetas) {
                    Ok(_) | Err(FsError::Exists) => {}
                    Err(e) => return Err(e),
                }
            }
            if pasta {
                mkdir(fs, tx, raiz, limpo, etiquetas).map(drop)
            } else {
                let obj = create(fs, tx, raiz, limpo, etiquetas)?;
                fs.write(tx, obj, 0, conteudo.as_bytes())
            }
        })
        .map_err(|e| format!("{caminho}: {e:?}"))
    }

    /// Põe `caminho` na lixeira.
    ///
    /// # Errors
    /// Se não existe.
    pub fn joga_fora(&self, caminho: &str) -> Result<(), String> {
        self.muda(|fs, tx, raiz| trash(fs, tx, raiz, caminho))
            .map_err(|e| format!("{caminho}: {e:?}"))
    }

    /// Tudo o que há na pasta do usuário, a lixeira junto, pelo caminho.
    ///
    /// # Errors
    /// Se o volume não presta.
    pub fn arquivos(&self) -> Result<Vec<(String, Arquivo)>, String> {
        self.le(|fs, tx, raiz| {
            let mut saida = Vec::new();
            let mut a_ver = vec![(raiz, String::new())];
            while let Some((dir, onde)) = a_ver.pop() {
                for (nome, obj, tipo) in fs.readdir(tx, dir)? {
                    let caminho = format!("{onde}{nome}");
                    let etiquetas = fs.origin(tx, obj)?;
                    let pasta = tipo == ObjKind::Dir;
                    let conteudo = if pasta {
                        a_ver.push((obj, format!("{caminho}/")));
                        String::new()
                    } else {
                        let n = fs.stat(tx, obj)?.size;
                        let n = usize::try_from(n).unwrap_or(0);
                        String::from_utf8_lossy(&fs.read(tx, obj, 0, n)?).into_owned()
                    };
                    let a = Arquivo {
                        conteudo,
                        etiquetas,
                        pasta,
                    };
                    saida.push((caminho, a));
                }
            }
            saida.sort_by(|a, b| a.0.cmp(&b.0));
            Ok(saida)
        })
        .map_err(defeito)
    }

    /// O que o `memory.forget` faz no sistema: os snapshots da IA saem.
    pub(crate) fn larga_retratos(&self) -> Result<(), StoreError> {
        self.com(|v| {
            v.write(sal, |fs, tx| {
                for s in fs.snapshots(tx)? {
                    if s.name.starts_with(AI_SNAPSHOT) {
                        fs.delete_snapshot(tx, &s.name)?;
                    }
                }
                Ok(())
            })
        })
    }
}
