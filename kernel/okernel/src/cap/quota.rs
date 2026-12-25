//! `MemoryQuota`: orçamento de bytes para criar objetos (T-202; ADR 0006).
//!
//! Toda memória que um objeto do kernel ocupa é cobrada de uma cota por um
//! [`Charge`], que devolve os bytes quando é destruído (junto com o objeto).
//! Uma cota filha, criada por `obj_create` com o direito `SPLIT`, cobra da
//! mãe o próprio tamanho mais o orçamento inteiro: os bytes saem da mãe na
//! criação e voltam quando a filha morre. A cota raiz é do kernel e não tem
//! mãe.
//!
//! Uma cota mantém a mãe viva, e soltar a última de uma cadeia solta todas.
//! É um trecho sem ponto de preempção, por isso a cadeia tem teto
//! ([`MAX_SPLITS`], ADR 0094). E é um laço, com pilha constante, nunca a
//! destruição de um campo dentro do outro (T-857).
//!
//! Há três classes de cota: a comum; a de dispositivo (ADR 0043), que só o
//! kernel cria; e a de páginas grandes (ADR 0082; T-811), que conta blocos
//! de 2 MiB da reserva do boot e só cria `MemoryObject` deles. Nenhuma paga
//! pela outra: [`MemoryQuota::charge`] recusa a de páginas grandes, e
//! [`MemoryQuota::charge_pages`], as demais.
//!
//! A contabilidade é uma palavra atômica com compare-and-swap, então cobrar e
//! devolver não tomam trava e servem a qualquer núcleo.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use kabi::Error;

use crate::mm::reserve::BLOCK_BYTES;

/// Níveis de `SPLIT` abaixo da cota raiz. Limita quantas cotas a última
/// capability de uma cadeia solta ao ser apagada: sem teto, um serviço
/// pararia a CPU por um tempo que cresce com a cota dele (ADR 0094).
pub const MAX_SPLITS: u8 = 8;
/// Níveis de `SPLIT` abaixo da cota de páginas grandes do kernel. A filha
/// gasta blocos da mãe e nada pelo próprio objeto, então sem este teto um
/// bloco só pagaria uma cadeia sem fim de cotas no heap do kernel (ADR 0082,
/// item 3).
pub const MAX_PAGES_SPLITS: u8 = 4;

/// O que a cota conta e pode criar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Bytes de objetos do kernel e de páginas de 4 KiB.
    Common,
    /// Cota de dispositivo (ADR 0043, item 3; T-402): só ela cria
    /// `MemoryObject` de MMIO. Só o kernel a cria; as filhas são comuns.
    Device,
    /// Blocos de 2 MiB da reserva (ADR 0082, item 1); as filhas também.
    Pages,
}

/// Orçamento de bytes e quanto dele está em uso.
#[derive(Debug)]
pub struct MemoryQuota {
    limit: u64,
    used: AtomicU64,
    /// A mãe e o que esta cota custa a ela (nada na raiz); devolvido ao
    /// morrer.
    parent: Option<Parent>,
    class: Class,
    /// Mães acima desta cota, até a do kernel.
    depth: u8,
}

/// Ligação de uma cota com a mãe. Não é um [`Charge`] para que só o `Drop`
/// de [`MemoryQuota`] a desfaça: o de `Charge` recairia nele, um nível de
/// pilha por mãe.
#[derive(Debug)]
struct Parent {
    quota: Arc<MemoryQuota>,
    bytes: u64,
}

impl MemoryQuota {
    /// Cota raiz do kernel com `limit` bytes.
    #[must_use]
    pub fn root(limit: u64) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: AtomicU64::new(0),
            parent: None,
            class: Class::Common,
            depth: 0,
        })
    }

    /// Cota de páginas grandes do kernel, com `limit` bytes de blocos de
    /// 2 MiB: o tamanho da reserva. Não tem mãe: a cota comum não paga por
    /// ela.
    #[must_use]
    pub fn pages(limit: u64) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: AtomicU64::new(0),
            parent: None,
            class: Class::Pages,
            depth: 0,
        })
    }

    /// Cota de dispositivo com orçamento `limit`, filha de `parent` (que
    /// paga `limit`). Só o kernel chama: a capability vai ao `root` na
    /// tabela de partida (`KIND_DEVICE_QUOTA`).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] além de [`MAX_SPLITS`];
    /// [`Error::QuotaExceeded`] se `parent` não tiver `limit` livres.
    pub fn device(parent: &Arc<Self>, limit: u64) -> Result<Arc<Self>, Error> {
        let depth = parent.child_depth()?;
        Ok(Arc::new(Self {
            limit,
            used: AtomicU64::new(0),
            parent: Some(parent.charge(limit)?.into_parent()),
            class: Class::Device,
            depth,
        }))
    }

    /// Verdadeiro para a cota de dispositivo.
    #[must_use]
    pub const fn is_device(&self) -> bool {
        matches!(self.class, Class::Device)
    }

    /// Verdadeiro para a cota de páginas grandes.
    #[must_use]
    pub const fn is_pages(&self) -> bool {
        matches!(self.class, Class::Pages)
    }

    /// Confere que esta é a cota de dispositivo.
    ///
    /// # Errors
    ///
    /// [`Error::WrongType`] na de páginas grandes, que só cria objetos
    /// deles; [`Error::AccessDenied`] na comum.
    pub const fn require_device(&self) -> Result<(), Error> {
        match self.class {
            Class::Device => Ok(()),
            Class::Common => Err(Error::AccessDenied),
            Class::Pages => Err(Error::WrongType),
        }
    }

    /// Cota filha com orçamento `limit`, pagando à mãe com `charge`. A de
    /// uma cota de páginas grandes é da mesma classe; as outras, comuns.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`] além de [`MAX_SPLITS`] ou, nas de páginas
    /// grandes, de [`MAX_PAGES_SPLITS`].
    pub(super) fn child(limit: u64, charge: Charge) -> Result<Self, Error> {
        let depth = charge.quota.child_depth()?;
        let class = match charge.quota.class {
            Class::Pages => Class::Pages,
            Class::Common | Class::Device => Class::Common,
        };
        Ok(Self {
            limit,
            used: AtomicU64::new(0),
            parent: Some(charge.into_parent()),
            class,
            depth,
        })
    }

    /// Cota filha comum que não conta o nível: só para os testes montarem
    /// cadeias além de [`MAX_SPLITS`], porque a pilha gasta ao soltar não
    /// pode depender do teto (ADR 0094, item 3).
    #[cfg(test)]
    pub(super) fn child_uncounted(limit: u64, charge: Charge) -> Arc<Self> {
        Arc::new(Self {
            limit,
            used: AtomicU64::new(0),
            parent: Some(charge.into_parent()),
            class: Class::Common,
            depth: 0,
        })
    }

    /// Nível de uma filha desta cota, se ainda couber um.
    const fn child_depth(&self) -> Result<u8, Error> {
        let max = match self.class {
            Class::Pages => MAX_PAGES_SPLITS,
            Class::Common | Class::Device => MAX_SPLITS,
        };
        if self.depth >= max {
            return Err(Error::InvalidArgument);
        }
        Ok(self.depth + 1)
    }

    /// Orçamento total, em bytes.
    #[must_use]
    pub const fn limit(&self) -> u64 {
        self.limit
    }

    /// Bytes cobrados e ainda não devolvidos.
    #[must_use]
    pub fn used(&self) -> u64 {
        self.used.load(Ordering::Acquire)
    }

    /// Bytes ainda disponíveis.
    #[must_use]
    pub fn available(&self) -> u64 {
        self.limit - self.used()
    }

    /// Bytes que esta cota custa à mãe (zero na raiz).
    #[must_use]
    pub fn parent_charge(&self) -> u64 {
        self.parent.as_ref().map_or(0, |p| p.bytes)
    }

    /// Reserva `bytes` sem passar do limite.
    fn take(&self, bytes: u64) -> Result<(), Error> {
        self.used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes).filter(|&n| n <= self.limit)
            })
            .map(drop)
            .map_err(|_| Error::QuotaExceeded)
    }

    /// Devolve `bytes` reservados antes.
    fn give_back(&self, bytes: u64) {
        let before = self.used.fetch_sub(bytes, Ordering::AcqRel);
        debug_assert!(before >= bytes, "cota devolveu mais do que cobrou");
    }

    /// Cobra `bytes` desta cota.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] se a cota não tiver `bytes` livres;
    /// [`Error::WrongType`] na de páginas grandes. Nada é cobrado nesses
    /// casos.
    pub fn charge(self: &Arc<Self>, bytes: u64) -> Result<Charge, Error> {
        if self.is_pages() {
            return Err(Error::WrongType);
        }
        self.charge_any(bytes)
    }

    /// Cobra `bytes` de blocos de 2 MiB desta cota de páginas grandes.
    ///
    /// # Errors
    ///
    /// [`Error::WrongType`] em outra classe de cota;
    /// [`Error::InvalidArgument`] se `bytes` for zero ou não múltiplo de
    /// 2 MiB; [`Error::QuotaExceeded`] sem blocos livres na cota. Nada é
    /// cobrado nesses casos.
    pub fn charge_pages(self: &Arc<Self>, bytes: u64) -> Result<Charge, Error> {
        if !self.is_pages() {
            return Err(Error::WrongType);
        }
        if bytes == 0 || !bytes.is_multiple_of(BLOCK_BYTES) {
            return Err(Error::InvalidArgument);
        }
        self.charge_any(bytes)
    }

    fn charge_any(self: &Arc<Self>, bytes: u64) -> Result<Charge, Error> {
        self.take(bytes)?;
        Ok(Charge {
            quota: Arc::clone(self),
            bytes,
        })
    }
}

impl Drop for MemoryQuota {
    /// Devolve à mãe o que esta cota custou e, se era a última referência a
    /// ela, segue para a avó: um laço, com a mesma pilha para qualquer
    /// comprimento de cadeia.
    fn drop(&mut self) {
        let mut parent = self.parent.take();
        while let Some(Parent { quota, bytes }) = parent {
            quota.give_back(bytes);
            // `into_inner` só entrega a cota a quem solta a última
            // referência. A mãe sai daqui já sem a dela, então o `Drop` dela
            // não tem o que percorrer.
            parent = Arc::into_inner(quota).and_then(|mut q| q.parent.take());
        }
    }
}

/// Bytes cobrados de uma cota, devolvidos quando o `Charge` é destruído.
///
/// Mantém a cota viva enquanto houver cobrança pendente, mesmo sem
/// capabilities para ela.
#[derive(Debug)]
pub struct Charge {
    quota: Arc<MemoryQuota>,
    bytes: u64,
}

impl Charge {
    /// Bytes cobrados.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    /// A cota cobrada.
    #[must_use]
    pub const fn quota(&self) -> &Arc<MemoryQuota> {
        &self.quota
    }

    /// Passa a cobrança inteira a quem chama; esta fica com zero bytes.
    pub(super) fn take(&mut self) -> Self {
        Self {
            quota: Arc::clone(&self.quota),
            bytes: core::mem::take(&mut self.bytes),
        }
    }

    /// Vira a ligação de uma cota filha com a cobrada; nada é devolvido.
    fn into_parent(mut self) -> Parent {
        Parent {
            quota: Arc::clone(&self.quota),
            // O `Drop` desta cobrança devolve zero.
            bytes: core::mem::take(&mut self.bytes),
        }
    }

    /// Cobra mais `extra` bytes da mesma cota (objeto que cresce).
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem bytes livres; a cobrança não muda.
    pub fn grow(&mut self, extra: u64) -> Result<(), Error> {
        let total = self.bytes.checked_add(extra).ok_or(Error::QuotaExceeded)?;
        self.quota.take(extra)?;
        self.bytes = total;
        Ok(())
    }

    /// Devolve `less` bytes à cota antes da destruição (objeto que encolhe).
    pub fn shrink(&mut self, less: u64) {
        let less = less.min(self.bytes);
        self.quota.give_back(less);
        self.bytes -= less;
    }

    /// Garante lugar para mais `extra` itens em `v`, um vetor cobrado pela
    /// capacidade a `item` bytes por lugar: o dobro do que há ou, se a cota
    /// ou o heap não derem, só o que falta.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota ou memória; nada muda.
    pub(crate) fn reserve<T>(
        &mut self,
        v: &mut Vec<T>,
        extra: usize,
        item: u64,
    ) -> Result<(), Error> {
        let missing = extra.saturating_sub(v.capacity() - v.len());
        if missing == 0 {
            return Ok(());
        }
        for more in [v.capacity().max(missing), missing] {
            let bytes = (more as u64)
                .checked_mul(item)
                .ok_or(Error::QuotaExceeded)?;
            if self.grow(bytes).is_ok() {
                // A capacidade nova é a cobrada: `more` além da de antes.
                let room = v.capacity() - v.len() + more;
                if v.try_reserve_exact(room).is_ok() {
                    return Ok(());
                }
                self.shrink(bytes);
            }
        }
        Err(Error::QuotaExceeded)
    }

    /// Depois de tirar itens de `v`, cobrado como em
    /// [`reserve`](Self::reserve): devolve a memória que sobra ([`compact`])
    /// e o que ela custava.
    pub(crate) fn release_spare<T>(&mut self, v: &mut Vec<T>, item: u64) {
        let before = v.capacity();
        compact(v);
        self.shrink((before - v.capacity()) as u64 * item);
    }

    /// Desfaz um [`reserve`](Self::reserve) que não foi usado: `v` volta à
    /// capacidade `capacity`, de antes dele.
    pub(crate) fn unreserve<T>(&mut self, v: &mut Vec<T>, capacity: usize, item: u64) {
        let before = v.capacity();
        shrink_to(v, capacity);
        self.shrink((before - v.capacity()) as u64 * item);
    }
}

/// Capacidade abaixo da qual [`compact`] não encolhe um vetor com itens.
const MIN_COMPACT: usize = 8;

/// Devolve ao heap a memória que sobra em `v` depois de tirar itens: vazio,
/// toda; com um quarto ocupado ou menos, deixa de duas a quatro vezes o
/// ocupado. A folga fica sempre abaixo de quatro lugares por item.
pub(crate) fn compact<T>(v: &mut Vec<T>) {
    let (len, before) = (v.len(), v.capacity());
    if len == 0 {
        shrink_to(v, 0);
    } else if before >= MIN_COMPACT && len <= before / 4 {
        shrink_to(v, (2 * len).max(MIN_COMPACT / 2).next_power_of_two());
    }
}

/// Troca o vetor por um de `capacity` lugares, se couber e for menor. Sem
/// memória para ele, fica o de antes.
fn shrink_to<T>(v: &mut Vec<T>, capacity: usize) {
    if capacity >= v.capacity() || capacity < v.len() {
        return;
    }
    let mut smaller = Vec::new();
    if smaller.try_reserve_exact(capacity).is_ok() {
        smaller.append(v);
        *v = smaller;
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.quota.give_back(self.bytes);
    }
}
