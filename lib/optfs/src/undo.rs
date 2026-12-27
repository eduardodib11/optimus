//! Desfazer um plano da IA (ADR 0083, item 5; T-845): antes do primeiro passo
//! com efeito o serviço tira um snapshot, e desfazer devolve a pasta do
//! usuário ao que ele guardou.
//!
//! O volume tem um dataset só, onde também moram o log do `auditd` e a memória
//! da IA: um rollback do volume apagaria o registro das ações. Por isso o
//! desfazer copia de volta, do snapshot, só os itens do que está na pasta.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use optcrypt::block::SALT_LEN;
use optfs_format::{BlockPtr, Key, KeyKind, Sha256};

use crate::fs::key;
use crate::{
    BlockIo, Fs, FsError, IoError, ObjKind, ROOT_DIR, Snap, Store, StoreError, Tx, resolve,
};

/// Snapshots da IA que ficam.
pub const SNAPSHOTS_KEPT: usize = 8;
/// Por quanto tempo um deles vale.
pub const SNAPSHOT_TTL_SECS: u64 = 7 * 86_400;
/// Começo do nome de um snapshot da IA: `ia-<segundos UTC>-<txg>`. Quem tem
/// de apagar o que a IA guardou apaga todos os que começam assim.
pub const AI_SNAPSHOT: &str = "ia-";

/// Segundos UTC em que o snapshot da IA foi tirado; 0 se não havia relógio.
fn made(s: &Snap) -> u64 {
    let secs = s.name.split('-').nth(1).and_then(|t| t.parse().ok());
    secs.unwrap_or(0)
}

/// Se o snapshot já passou do prazo em `now`. Sem hora, na criação ou agora,
/// não vence: fica o limite da contagem.
fn expired(s: &Snap, now: Option<u64>) -> bool {
    match (made(s), now) {
        (made @ 1.., Some(now)) => now.saturating_sub(made) > SNAPSHOT_TTL_SECS,
        _ => false,
    }
}

/// Uma entrada de pasta: onde está, com que nome e o que é.
type Name = (u64, String, u64, ObjKind);

impl Fs {
    /// Tudo o que está abaixo da pasta `dir`, cada pasta antes do que há nela.
    fn walk<IO: BlockIo, H: Sha256>(
        &self,
        tx: &mut Tx<'_, IO, H>,
        dir: u64,
    ) -> Result<Vec<Name>, FsError> {
        let mut out = Vec::new();
        let mut todo = alloc::vec![dir];
        let mut i = 0;
        while let Some(&dir) = todo.get(i) {
            i += 1;
            for (name, obj, kind) in self.readdir(tx, dir)? {
                if kind == ObjKind::Dir {
                    todo.push(obj);
                }
                out.push((dir, name, obj, kind));
            }
        }
        Ok(out)
    }

    /// Os itens do objeto `obj`, menos as entradas de pasta.
    fn items<IO: BlockIo, H: Sha256>(
        &self,
        tx: &mut Tx<'_, IO, H>,
        obj: u64,
    ) -> Result<BTreeMap<Key, Vec<u8>>, FsError> {
        let mut out = BTreeMap::new();
        for kind in [KeyKind::Inode, KeyKind::Extent, KeyKind::Xattr] {
            let mut at = key(obj, kind, 0);
            while let Some((k, v)) = tx.first_ge(&self.root, &at)? {
                if k.object != obj || k.kind != kind {
                    break;
                }
                out.insert(k, v);
                let Some(next) = k.offset.checked_add(1) else {
                    break;
                };
                at = key(obj, kind, next);
            }
        }
        Ok(out)
    }

    /// Faz os itens de `obj` serem os que tinha em `old`. Os blocos de dados
    /// vêm pelo ponteiro: o snapshot os segura, então não se copia nada.
    fn put_back<IO: BlockIo, H: Sha256>(
        &mut self,
        tx: &mut Tx<'_, IO, H>,
        old: Option<&Self>,
        obj: u64,
    ) -> Result<(), FsError> {
        let now = self.items(tx, obj)?;
        let before = match old {
            Some(old) => old.items(tx, obj)?,
            None => BTreeMap::new(),
        };
        for (k, v) in &now {
            if before.get(k) == Some(v) {
                continue;
            }
            if k.kind == KeyKind::Extent && v.first() == Some(&1) {
                let p = BlockPtr::decode(&v[1..]).map_err(|_| IoError::Integrity)?;
                tx.free_ptr(&p);
            }
            if !before.contains_key(k) {
                self.del(tx, k)?;
            }
        }
        for (k, v) in &before {
            if now.get(k) != Some(v) {
                self.put(tx, *k, v)?;
            }
        }
        Ok(())
    }

    /// Faz a pasta `folder` voltar a ser a de `old`, um snapshot deste volume.
    fn restore_folder<IO: BlockIo, H: Sha256>(
        &mut self,
        tx: &mut Tx<'_, IO, H>,
        old: &Self,
        folder: &str,
    ) -> Result<(), FsError> {
        let root = resolve(self, tx, ROOT_DIR, folder)?;
        if resolve(old, tx, ROOT_DIR, folder)? != root || root.1 != ObjKind::Dir {
            return Err(FsError::NotFound);
        }
        let now = self.walk(tx, root.0)?;
        let before = old.walk(tx, root.0)?;
        let entry = |n: &Name| (n.0, n.1.clone(), n.2);
        let wanted: BTreeSet<_> = before.iter().map(entry).collect();
        let had: BTreeSet<_> = now.iter().map(entry).collect();
        // Primeiro saem todos os nomes que não existiam: assim um objeto que
        // mudou de pasta nunca fica com dois.
        for n in now.iter().filter(|n| !wanted.contains(&entry(n))) {
            self.unlist(tx, n.0, &n.1)?;
        }
        self.put_back(tx, Some(old), root.0)?;
        for (dir, name, obj, kind) in &before {
            if !had.contains(&(*dir, name.clone(), *obj)) {
                self.list_entry(tx, *dir, name, *obj, *kind)?;
            }
            self.put_back(tx, Some(old), *obj)?;
        }
        let kept: BTreeSet<u64> = before.iter().map(|n| n.2).collect();
        for n in now.iter().filter(|n| !kept.contains(&n.2)) {
            self.put_back(tx, None, n.2)?;
        }
        Ok(())
    }
}

impl<IO: BlockIo, H: Sha256> Store<IO, H> {
    pub(crate) fn ai_snapshots(&mut self) -> Result<Vec<Snap>, StoreError> {
        let mut all = self.read(Fs::snapshots)?;
        all.retain(|s| s.name.starts_with(AI_SNAPSHOT));
        Ok(all)
    }

    /// Apaga os snapshots da IA vencidos e os mais velhos além de `keep`,
    /// poupando o de número `spare`.
    fn prune(
        &mut self,
        salt: &impl Fn() -> Option<[u8; SALT_LEN]>,
        now: Option<u64>,
        keep: usize,
        spare: Option<u64>,
    ) -> Result<(), StoreError> {
        let (old, live): (Vec<_>, Vec<_>) = self
            .ai_snapshots()?
            .into_iter()
            .partition(|s| expired(s, now));
        let excess = live.len().saturating_sub(keep);
        let oldest = live
            .into_iter()
            .filter(|s| Some(s.id) != spare)
            .take(excess);
        for s in old.into_iter().chain(oldest) {
            self.write(salt, |fs, tx| fs.delete_snapshot(tx, &s.name))?;
        }
        Ok(())
    }

    /// Guarda o estado atual, antes de um plano mexer em arquivos, e devolve o
    /// número dele. `now` são os segundos UTC, se há relógio.
    ///
    /// # Errors
    /// Ver [`StoreError`].
    pub fn ai_snapshot(
        &mut self,
        salt: impl Fn() -> Option<[u8; SALT_LEN]>,
        now: Option<u64>,
    ) -> Result<u64, StoreError> {
        self.prune(&salt, now, SNAPSHOTS_KEPT - 1, None)?;
        self.take_snapshot(&salt, now)
    }

    fn take_snapshot(
        &mut self,
        salt: &impl Fn() -> Option<[u8; SALT_LEN]>,
        now: Option<u64>,
    ) -> Result<u64, StoreError> {
        let name = format!("{AI_SNAPSHOT}{}-{}", now.unwrap_or(0), self.txg() + 1);
        self.write(salt, |fs, tx| fs.snapshot(tx, &name))
    }

    /// O snapshot `id` da IA, se ainda vale.
    fn ai_target(&mut self, now: Option<u64>, id: u64) -> Result<Snap, StoreError> {
        let mut all = self.ai_snapshots()?.into_iter();
        let found = all.find(|s| s.id == id && !expired(s, now));
        Ok(found.ok_or(FsError::NotFound)?)
    }

    /// Quando o snapshot `id` foi tirado, em segundos UTC; 0 se não havia
    /// relógio.
    ///
    /// # Errors
    /// [`FsError::NotFound`] se `id` não é um snapshot da IA que ainda vale.
    pub fn ai_snapshot_time(&mut self, now: Option<u64>, id: u64) -> Result<u64, StoreError> {
        self.ai_target(now, id).map(|s| made(&s))
    }

    /// Devolve a pasta `folder` ao que era no snapshot `id`, tirado em `at`: a
    /// hora é o que o usuário leu na pergunta (ADR 0100, item 2). Antes guarda
    /// o estado atual e devolve o número dele: desfazer também se desfaz.
    ///
    /// # Errors
    /// [`FsError::NotFound`] se `id` não é um snapshot da IA que ainda vale, ou
    /// é de outra hora.
    pub fn ai_undo(
        &mut self,
        salt: impl Fn() -> Option<[u8; SALT_LEN]>,
        now: Option<u64>,
        (id, at): (u64, u64),
        folder: &str,
    ) -> Result<u64, StoreError> {
        let target = self.ai_target(now, id)?;
        if made(&target) != at {
            return Err(FsError::NotFound.into());
        }
        self.prune(&salt, now, SNAPSHOTS_KEPT - 1, Some(id))?;
        let back = self.take_snapshot(&salt, now)?;
        self.write(&salt, |fs, tx| {
            let old = fs.view(tx, &target.name)?;
            fs.restore_folder(tx, &old, folder)
        })?;
        Ok(back)
    }
}
