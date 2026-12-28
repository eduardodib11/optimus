//! Origem gravada no arquivo (ADR 0083, item 4; T-817): o conjunto de
//! etiquetas do SDD 12.3, num item `Xattr` de um byte por objeto.
//!
//! As etiquetas só crescem. A única que sai é `EXTERNAL`, pelo `files.trust`
//! (R3; [`crate::files::trust`]). Objeto sem o item é `EXTERNAL`.

use optfs_format::{KeyKind, Sha256};

use crate::fs::key;
use crate::{BlockIo, Fs, FsError, Tx};

/// Veio do usuário.
pub const USER: u8 = 1;
/// Veio do sistema.
pub const SYSTEM: u8 = 2;
/// Veio de arquivo local.
pub const LOCAL: u8 = 4;
/// Veio de fora.
pub const EXTERNAL: u8 = 8;
/// Passou por um modelo.
pub const AI: u8 = 16;
/// Todas as etiquetas.
const ALL: u8 = USER | SYSTEM | LOCAL | EXTERNAL | AI;
/// Deslocamento do item da origem entre os `Xattr` de um objeto.
pub(crate) const ORIGIN_XATTR: u64 = 0;

/// As etiquetas que uma escrita acrescenta: a origem fixada no manifesto do
/// serviço (`fixed`; 0 é nenhuma), no lugar do que ele declara; senão o que
/// ele declarou. Quem não declara nada escreve `EXTERNAL`.
#[must_use]
pub const fn stamp(fixed: u8, declared: u8) -> u8 {
    match (fixed & ALL, declared & ALL) {
        (0, 0) => EXTERNAL,
        (0, d) => d,
        (f, _) => f,
    }
}

/// As etiquetas do que uma ferramenta da IA lê de um objeto de origem
/// `stored`: o que está na máquina é dado do usuário (`LOCAL`), menos o que só
/// veio de fora, como uma página baixada (ADR 0100, item 4).
#[must_use]
pub const fn seen(stored: u8) -> u8 {
    if stored == EXTERNAL {
        stored
    } else {
        stored | LOCAL
    }
}

impl Fs {
    /// Etiquetas de `obj`. O que não se entende conta como `EXTERNAL`.
    ///
    /// # Errors
    /// [`FsError::NotFound`] ou erro de integridade.
    pub fn origin<IO: BlockIo, H: Sha256>(
        &self,
        tx: &mut Tx<'_, IO, H>,
        obj: u64,
    ) -> Result<u8, FsError> {
        self.stat(tx, obj)?;
        let item = tx.get(&self.root, &key(obj, KeyKind::Xattr, ORIGIN_XATTR))?;
        Ok(match item.as_deref() {
            Some([v]) if v & ALL == *v && *v != 0 => *v,
            Some([v]) => v & ALL | EXTERNAL,
            _ => EXTERNAL,
        })
    }

    /// Acrescenta `labels` às etiquetas de `obj`.
    ///
    /// # Errors
    /// Como [`Fs::origin`], e [`FsError::ReadOnly`].
    pub fn add_origin<IO: BlockIo, H: Sha256>(
        &mut self,
        tx: &mut Tx<'_, IO, H>,
        obj: u64,
        labels: u8,
    ) -> Result<(), FsError> {
        let old = self.origin(tx, obj)?;
        let new = old | (labels & ALL);
        if new == old {
            return Ok(());
        }
        self.put(tx, key(obj, KeyKind::Xattr, ORIGIN_XATTR), &[new])
    }

    /// Tira `EXTERNAL` de `obj`, que tinha `old`, e põe `USER`: o usuário
    /// confirmou na Faixa que confia nele. Só o [`crate::files::trust`] chama.
    pub(crate) fn trust_origin<IO: BlockIo, H: Sha256>(
        &mut self,
        tx: &mut Tx<'_, IO, H>,
        obj: u64,
        old: u8,
    ) -> Result<(), FsError> {
        let new = old & !EXTERNAL | USER;
        self.put(tx, key(obj, KeyKind::Xattr, ORIGIN_XATTR), &[new])
    }

    /// Grava as primeiras etiquetas de um objeto que acabou de ser criado;
    /// nenhuma deixa o objeto sem o item (`EXTERNAL`).
    pub(crate) fn label_new<IO: BlockIo, H: Sha256>(
        &mut self,
        tx: &mut Tx<'_, IO, H>,
        obj: u64,
        labels: u8,
    ) -> Result<(), FsError> {
        match labels & ALL {
            0 => Ok(()),
            v => self.put(tx, key(obj, KeyKind::Xattr, ORIGIN_XATTR), &[v]),
        }
    }

    /// [`Fs::write`] e a origem dos bytes, na mesma transação.
    ///
    /// # Errors
    /// Como [`Fs::write`].
    pub fn write_labeled<IO: BlockIo, H: Sha256>(
        &mut self,
        tx: &mut Tx<'_, IO, H>,
        obj: u64,
        off: u64,
        data: &[u8],
        labels: u8,
    ) -> Result<(), FsError> {
        self.write(tx, obj, off, data)?;
        self.add_origin(tx, obj, labels)
    }
}
