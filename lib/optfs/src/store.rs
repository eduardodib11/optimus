//! Criar um volume cifrado e gravar nele (T-815; ADRs 0052 e 0093).
//!
//! Cada mudança é uma transação com o próprio commit: ou vale inteira, ou não
//! aparece. É o que faz um `rename` interrompido deixar o nome velho ou o
//! novo, nunca os dois nem nenhum.

use alloc::boxed::Box;

use optcrypt::block::SALT_LEN;
use optcrypt::secret::Secret;
use optfs_format::{
    BLOCK_SIZE, BlockPtr, EPOCH_BLOCKS, EPOCH_COPY, EPOCH_PRIMARY, EpochBlock, FIRST_ALLOC,
    Integrity, MAX_EPOCHS, SALTS_PER_BLOCK, SUPERBLOCKS, Sha256, Superblock, VolumeHeader,
};

use crate::volume::{algo_of, block, epoch_block, signed};
use crate::{
    Allocator, BlockIo, Fs, FsError, IoError, Tx, Volume, VolumeCipher, VolumeError, VolumeKeys,
    sign,
};

/// O único dataset de um volume, na árvore 1.
const TREE: u64 = 1;
/// Maior volume em que se grava (16 GiB): o mapa de livres é um bit por bloco
/// na memória.
pub const MAX_WRITE_BLOCKS: u64 = 1 << 22;
/// Blocos guardados para o que libera espaço (no máximo 1/16 do volume): sem
/// eles, um volume cheio não deixaria nem apagar, porque apagar também grava
/// nós novos antes de soltar os velhos.
const RESERVE: u64 = 64;
const PER_BLOCK: u32 = MAX_EPOCHS / EPOCH_BLOCKS;

/// Por que uma mudança não foi feita. Em todos os casos o volume fica como
/// estava.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// O erro da operação ou do disco.
    Fs(FsError),
    /// Não se grava mais nesta montagem: tabela de épocas cheia, volume grande
    /// demais ou um commit que falhou no meio.
    ReadOnly,
}

impl From<FsError> for StoreError {
    fn from(e: FsError) -> Self {
        Self::Fs(e)
    }
}

impl From<IoError> for StoreError {
    fn from(e: IoError) -> Self {
        Self::Fs(FsError::Io(e))
    }
}

/// O que a primeira escrita prepara.
struct Writer {
    alloc: Allocator,
    /// Época desta montagem.
    epoch: u32,
}

/// Um volume montado, para ler e gravar.
pub struct Store<IO: BlockIo, H: Sha256> {
    io: IO,
    h: H,
    cipher: VolumeCipher,
    k_cab: Secret<32>,
    name_key: [u8; 32],
    sb: Superblock,
    writer: Option<Writer>,
    broken: bool,
    /// Segundos UTC anotados no que muda; 0 sem relógio.
    now: u64,
    /// Alocador vazio das leituras, que não alocam.
    none: Allocator,
}

/// Grava o bloco `table` da tabela de épocas: o principal, depois a cópia.
fn write_epochs(
    io: &mut impl BlockIo,
    k_cab: &[u8; 32],
    table: &EpochBlock,
) -> Result<(), IoError> {
    let mut b = Box::new(table.encode());
    sign(&mut b, k_cab);
    for base in [EPOCH_PRIMARY, EPOCH_COPY] {
        io.write(base + u64::from(table.index), &b)?;
        io.flush()?;
    }
    Ok(())
}

/// Se a partição, sem cabeçalho que decodifique, pode receber um volume novo:
/// está vazia, ou a criação de um foi interrompida. A tabela de épocas é a
/// primeira coisa que a criação grava e só a primeira escrita lhe soma uma
/// época; um volume em uso que perdeu os dois cabeçalhos não passa.
///
/// # Errors
/// [`IoError::Io`].
pub fn is_blank(io: &mut impl BlockIo, h: &impl Sha256) -> Result<bool, IoError> {
    if io.blocks() <= FIRST_ALLOC + 1 {
        return Ok(false);
    }
    let end = io.blocks() - 1;
    for at in [0, end] {
        if VolumeHeader::decode(&block(io, at)?[..]).is_ok() {
            return Ok(false);
        }
    }
    for at in SUPERBLOCKS {
        if Superblock::decode(&block(io, at)?[..], h).is_ok_and(|s| s.txg > 2) {
            return Ok(false);
        }
    }
    let mut begun = false;
    for at in [EPOCH_PRIMARY, EPOCH_COPY] {
        if let Ok(table) = EpochBlock::decode(&block(io, at)?[..]) {
            if table.count > 1 {
                return Ok(false);
            }
            begun = true;
        }
    }
    if begun {
        return Ok(true);
    }
    // Onde os sistemas de arquivos comuns põem o superbloco: os primeiros
    // blocos, 64 KiB (btrfs), 128 KiB (ZFS) e o fim.
    for at in [0, 1, 2, 3, 16, 32, end] {
        if at <= end && block(io, at)?.iter().any(|&x| x != 0) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Cria um volume vazio na partição, com a época 1. O cabeçalho vai por
/// último: até ele chegar ao disco, a partição continua [`is_blank`].
///
/// # Errors
/// [`VolumeError::Io`] ou [`VolumeError::Unsupported`].
pub fn format_volume(
    io: &mut impl BlockIo,
    h: &impl Sha256,
    header: &VolumeHeader,
    keys: VolumeKeys,
    name_key: [u8; 32],
    dataset: u64,
    salt: &[u8; SALT_LEN],
) -> Result<(), VolumeError> {
    let k_cab = keys.header.expose();
    let blocks = io.blocks();
    // Um volume que nunca poderia ser gravado não serve.
    if blocks > MAX_WRITE_BLOCKS {
        return Err(VolumeError::Unsupported);
    }
    let mut cipher = VolumeCipher::new(
        algo_of(header.aead),
        header.uuid,
        dataset,
        keys.meta,
        keys.data,
        1,
        salt,
    )
    .map_err(|_| VolumeError::Unsupported)?;
    let mut table = Box::new(EpochBlock {
        uuid: header.uuid,
        index: 0,
        count: 1,
        salts: [[0; 32]; SALTS_PER_BLOCK],
    });
    table.salts[0] = *salt;
    write_epochs(io, k_cab, &table).map_err(VolumeError::Io)?;
    let first = Superblock {
        uuid: header.uuid,
        txg: 1,
        integrity: Integrity::Aead,
        root: BlockPtr::null(),
        volume_blocks: blocks,
        epochs: 1,
        free_blocks: blocks,
    };
    let mut b = Box::new(first.encode(h));
    sign(&mut b, k_cab);
    io.write(SUPERBLOCKS[1], &b).map_err(VolumeError::Io)?;
    io.flush().map_err(VolumeError::Io)?;
    let mut alloc = Allocator::new(blocks);
    let mut tx = Tx::new(io, h, &mut alloc, 2, TREE).with_cipher(&mut cipher);
    let fs = Fs::create(&mut tx, name_key).map_err(|e| match e {
        FsError::Io(e) => VolumeError::Io(e),
        _ => VolumeError::Superblock,
    })?;
    let new = Superblock {
        root: fs.root,
        free_blocks: tx.free_blocks(),
        ..first
    };
    tx.commit_with(&first, new, |b| sign(b, k_cab))
        .map_err(VolumeError::Io)?;
    let mut b = Box::new(header.encode());
    sign(&mut b, k_cab);
    for at in [0, blocks - 1] {
        io.write(at, &b).map_err(VolumeError::Io)?;
    }
    io.flush().map_err(VolumeError::Io)
}

impl<IO: BlockIo, H: Sha256> Store<IO, H> {
    /// Sobre o que [`crate::mount_volume`] devolveu, com a chave de nomes.
    #[must_use]
    pub fn new(io: IO, h: H, volume: Volume, name_key: [u8; 32]) -> Self {
        Self {
            io,
            h,
            cipher: volume.cipher,
            k_cab: volume.header,
            name_key,
            sb: volume.sb,
            writer: None,
            broken: false,
            now: 0,
            none: Allocator::new(0),
        }
    }

    /// A hora, em segundos UTC, das escritas daqui em diante.
    pub fn set_now(&mut self, secs: u64) {
        self.now = secs;
    }

    /// Txg em vigor.
    #[must_use]
    pub fn txg(&self) -> u64 {
        self.sb.txg
    }

    /// O dispositivo, para quem precisa preparar algo nele entre operações.
    pub fn io_mut(&mut self) -> &mut IO {
        &mut self.io
    }

    /// O dispositivo, na desmontagem.
    pub fn into_io(self) -> IO {
        self.io
    }

    /// Roda `f`, que só lê.
    ///
    /// # Errors
    /// Os de `f`.
    pub fn read<R>(
        &mut self,
        f: impl FnOnce(&Fs, &mut Tx<'_, IO, H>) -> Result<R, FsError>,
    ) -> Result<R, FsError> {
        let next = self.sb.txg.saturating_add(1);
        let mut tx = Tx::new(&mut self.io, &self.h, &mut self.none, next, TREE)
            .with_cipher(&mut self.cipher);
        f(&Fs::from_root(self.sb.root, self.name_key), &mut tx)
    }

    /// Roda `f` e confirma o que ela mudou. `salt` só é chamado na primeira
    /// escrita da montagem, para a época nova (ADR 0093).
    ///
    /// # Errors
    /// Ver [`StoreError`].
    pub fn write<R>(
        &mut self,
        salt: impl FnOnce() -> Option<[u8; SALT_LEN]>,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, IO, H>) -> Result<R, FsError>,
    ) -> Result<R, StoreError> {
        if self.broken {
            return Err(StoreError::ReadOnly);
        }
        let mut w = match self.writer.take() {
            Some(w) => w,
            None => self.prepare(salt)?,
        };
        let done = self.transact(&mut w, f);
        self.writer = Some(w);
        done
    }

    fn transact<R>(
        &mut self,
        w: &mut Writer,
        f: impl FnOnce(&mut Fs, &mut Tx<'_, IO, H>) -> Result<R, FsError>,
    ) -> Result<R, StoreError> {
        let next = self.sb.txg.checked_add(1).ok_or(StoreError::ReadOnly)?;
        w.alloc.begin();
        let mut tx =
            Tx::new(&mut self.io, &self.h, &mut w.alloc, next, TREE).with_cipher(&mut self.cipher);
        // `open` reaprende o piso dos snapshots: o `f` de antes pode ter
        // criado um.
        let opened = Fs::open(&mut tx, self.sb.root, self.name_key);
        let now = self.now;
        let done = opened.and_then(|mut fs| {
            fs.now = now;
            f(&mut fs, &mut tx).map(|r| (fs.root, r))
        });
        let (root, done) = match done {
            Ok((root, r)) if root != self.sb.root => (root, r),
            // Nada muda: nenhum superbloco alcança o que se gravou.
            other => {
                drop(tx);
                w.alloc.rollback();
                return Ok(other?.1);
            }
        };
        // Na reserva só entra quem não toma mais do que solta e ainda deixa
        // com que repetir.
        let (taken, freed) = tx.balance();
        let free = tx.free_blocks();
        let reserve = RESERVE.min(self.sb.volume_blocks / 16);
        if free < reserve && (freed < taken || free < taken as u64) {
            drop(tx);
            w.alloc.rollback();
            return Err(IoError::Full.into());
        }
        let new = Superblock {
            root,
            epochs: w.epoch,
            free_blocks: tx.free_blocks(),
            ..self.sb
        };
        let k_cab = self.k_cab.expose();
        match tx.commit_with(&self.sb, new, |b| sign(b, k_cab)) {
            Ok(sb) => {
                self.sb = sb;
                Ok(done)
            }
            // Não se sabe o que chegou ao disco: gravar por cima poderia
            // estragar o superbloco que a próxima montagem vai escolher.
            Err(e) => {
                self.broken = true;
                Err(e.into())
            }
        }
    }

    /// Marca o que está em uso e cria a época desta montagem. Fora do quadro
    /// de `write`, que fica embaixo de toda mudança (pilha de 64 KiB).
    #[inline(never)]
    fn prepare(
        &mut self,
        salt: impl FnOnce() -> Option<[u8; SALT_LEN]>,
    ) -> Result<Writer, StoreError> {
        let blocks = self.io.blocks();
        let epoch = self.sb.epochs + 1;
        if blocks > MAX_WRITE_BLOCKS || epoch > MAX_EPOCHS {
            return Err(StoreError::ReadOnly);
        }
        let backup = self.backup_root();
        let mut alloc = Allocator::new(blocks);
        {
            let mut tx = Tx::new(&mut self.io, &self.h, &mut alloc, self.sb.txg + 1, TREE)
                .with_cipher(&mut self.cipher);
            let snaps = Fs::from_root(self.sb.root, self.name_key).snapshots(&mut tx)?;
            tx.mark(&self.sb.root, None)?;
            for s in &snaps {
                tx.mark(&s.root, None)?;
            }
            // O que só o superbloco de reserva alcança foi liberado no txg
            // atual: volta depois do próximo commit (ADR 0052, item 5). Se a
            // árvore dele já não abre, não há reserva a proteger.
            if let Some(root) = backup {
                let _ = tx.mark(&root, Some(self.sb.txg));
            }
        }
        let k_cab = self.k_cab.expose();
        let slot = (epoch - 1) % PER_BLOCK;
        let index = (epoch - 1) / PER_BLOCK;
        let mut table = Box::new(if slot == 0 {
            EpochBlock {
                uuid: self.sb.uuid,
                index,
                count: 0,
                salts: [[0; 32]; SALTS_PER_BLOCK],
            }
        } else {
            epoch_block(&mut self.io, k_cab, self.sb.uuid, index, slot)
                .map_err(|_| StoreError::ReadOnly)?
        });
        let salt = salt().ok_or(StoreError::ReadOnly)?;
        table.salts[slot as usize] = salt;
        table.count = slot + 1;
        write_epochs(&mut self.io, k_cab, &table)?;
        self.cipher
            .new_epoch(epoch, &salt)
            .map_err(|_| StoreError::ReadOnly)?;
        Ok(Writer { alloc, epoch })
    }

    /// Raiz do superbloco anterior, se ele ainda vale.
    fn backup_root(&mut self) -> Option<BlockPtr> {
        let at = SUPERBLOCKS[usize::from(self.sb.txg.is_multiple_of(2))];
        let b: Box<[u8; BLOCK_SIZE]> = block(&mut self.io, at).ok()?;
        if !signed(&b, self.k_cab.expose()) {
            return None;
        }
        let other = Superblock::decode(&b[..], &self.h).ok()?;
        (other.uuid == self.sb.uuid && other.txg < self.sb.txg).then_some(other.root)
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "origin_tests.rs"]
mod origin_tests;

#[cfg(test)]
#[path = "files_tests.rs"]
mod files_tests;
