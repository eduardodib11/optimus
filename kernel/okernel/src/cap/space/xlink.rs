//! Elos remotos da árvore de derivação (ADR 0028).
//!
//! Uma cópia transferida por IPC é filha remota da original: o slot da
//! cópia guarda o pai ([`XRef`]: o `CapSpace` por referência fraca, o
//! índice e a geração do slot) e o da original, a lista dos filhos remotos.
//! Os elos ficam numa tabela à parte, ordenada por índice de slot, para não
//! aumentar todos os slots; cada entrada e cada filho remoto são cobrados
//! da cota do `CapSpace` que os guarda, pela capacidade dos vetores.
//!
//! A referência fraca de um elo mantém no heap o bloco da outra tabela
//! mesmo depois de ela morrer e devolver a própria cobrança. Por isso cada
//! elo paga também esse bloco ([`CapSpace::PINNED_BYTES`]), esteja a outra
//! tabela viva ou não: senão um serviço em laço (copiar para uma tabela nova
//! e apagar as duas) encheria o heap do kernel quase sem gastar cota (T-860).
//!
//! Como um par (índice, geração) nunca volta a valer num `CapSpace`, um elo
//! vencido (o slot do outro lado foi liberado, ou a tabela morreu) é
//! reconhecido na hora de usá-lo, sem varredura. Quem mantém os dois lados
//! coerentes é [`crate::cap::xcdt`], sob a trava global da árvore; aqui só
//! ficam as operações sobre uma tabela.
//!
//! Um slot com filhos remotos não pode ser liberado sem perder esses
//! filhos: `cap_delete` o transforma em marcador ([`CapSpace::entomb`]),
//! que fica na árvore até os descendentes sumirem.

use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use core::fmt;
use core::mem::size_of;

use kabi::{CAPSPACE_SLOTS_PER_LEVEL, Error, Handle};

use super::{Cap, CapObject, CapSpace, NIL};
use crate::cap::object::object_bytes;
use crate::cap::{Charge, Object};
use crate::sync::SpinLock;

/// Capacidade abaixo da qual um vetor de elos com itens não encolhe.
const MIN_SHRINK: usize = 8;

/// Um slot de outro `CapSpace`, como o elo o vê.
pub struct XRef<const N: usize = CAPSPACE_SLOTS_PER_LEVEL, O: CapObject = Object> {
    space: Weak<SpinLock<CapSpace<N, O>>>,
    index: u32,
    generation: u8,
}

impl<const N: usize, O: CapObject> Clone for XRef<N, O> {
    fn clone(&self) -> Self {
        Self {
            space: Weak::clone(&self.space),
            index: self.index,
            generation: self.generation,
        }
    }
}

impl<const N: usize, O: CapObject> fmt::Debug for XRef<N, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let space = self.space.as_ptr().addr();
        write!(f, "XRef({space:#x}, {}/{})", self.index, self.generation)
    }
}

impl<const N: usize, O: CapObject> XRef<N, O> {
    /// O slot `index`, na geração `generation`, de `space`.
    #[must_use]
    pub fn new(space: &Arc<SpinLock<CapSpace<N, O>>>, index: u32, generation: u8) -> Self {
        Self {
            space: Arc::downgrade(space),
            index,
            generation,
        }
    }

    /// O `CapSpace`, se ainda vivo.
    #[must_use]
    pub fn space(&self) -> Option<Arc<SpinLock<CapSpace<N, O>>>> {
        self.space.upgrade()
    }

    /// Índice do slot.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Geração do slot quando o elo foi feito.
    #[must_use]
    pub const fn generation(&self) -> u8 {
        self.generation
    }

    /// Verdadeiro se o elo aponta para esse slot de `space`.
    #[must_use]
    pub fn is(&self, space: &Arc<SpinLock<CapSpace<N, O>>>, index: u32, generation: u8) -> bool {
        core::ptr::eq(self.space.as_ptr(), Arc::as_ptr(space))
            && self.index == index
            && self.generation == generation
    }

    /// O `CapSpace` do outro lado morreu.
    fn dead(&self) -> bool {
        self.space.strong_count() == 0
    }
}

/// Elos remotos de um slot.
pub(super) struct XLinks<const N: usize, O: CapObject> {
    pub(super) index: u32,
    pub(super) parent: Option<XRef<N, O>>,
    pub(super) children: Vec<XRef<N, O>>,
}

impl<const N: usize, O: CapObject> fmt::Debug for XLinks<N, O> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {:?} -> {:?}",
            self.index, self.parent, self.children
        )
    }
}

impl<const N: usize, O: CapObject> XLinks<N, O> {
    /// Bytes cobrados pelos elos da entrada, fora a própria entrada: o vetor
    /// dos filhos e os blocos das tabelas que os elos seguram.
    fn bytes(&self) -> u64 {
        let refs = self.children.len() + usize::from(self.parent.is_some());
        (self.children.capacity() * size_of::<XRef<N, O>>()) as u64
            + refs as u64 * CapSpace::<N, O>::PINNED_BYTES
    }
}

/// Garante lugar para mais um item em `v`, cobrando o que a capacidade
/// crescer: o dobro ou, se a cota ou o heap não derem, só mais um. Falha sem
/// mudar nada.
fn reserve_one<T>(charge: &mut Charge, v: &mut Vec<T>) -> Result<(), Error> {
    if v.len() < v.capacity() {
        return Ok(());
    }
    for extra in [v.capacity().max(1), 1] {
        let bytes = (extra * size_of::<T>()) as u64;
        if charge.grow(bytes).is_ok() {
            if v.try_reserve_exact(extra).is_ok() {
                return Ok(());
            }
            charge.shrink(bytes);
        }
    }
    Err(Error::QuotaExceeded)
}

/// Depois de tirar itens de `v`: vazio, devolve a memória toda; com um
/// quarto ocupado ou menos, metade. Sem memória para o vetor menor, fica o
/// de antes, que segue pago.
fn release_spare<T>(charge: &mut Charge, v: &mut Vec<T>) {
    let before = v.capacity();
    let mut smaller = Vec::new();
    if !v.is_empty() {
        if before < MIN_SHRINK || v.len() > before / 4 {
            return;
        }
        if smaller.try_reserve_exact(before / 2).is_err() {
            return;
        }
        smaller.append(v);
    }
    // O vetor velho volta ao heap antes de os bytes voltarem à cota.
    *v = smaller;
    charge.shrink(((before - v.capacity()) * size_of::<T>()) as u64);
}

impl<const N: usize, O: CapObject> CapSpace<N, O> {
    /// Bytes cobrados por lugar na tabela de elos remotos.
    const XENTRY_BYTES: u64 = size_of::<XLinks<N, O>>() as u64;
    /// Bytes que um elo segura no heap depois de a outra tabela morrer: o
    /// bloco do `Arc` dela, que só volta com a última referência fraca. Vai
    /// arredondado como o slab o arredonda: são muitos blocos iguais, e a
    /// diferença, somada, passaria da reserva do kernel.
    const PINNED_BYTES: u64 = object_bytes::<SpinLock<Self>>().next_power_of_two();

    fn xfind(&self, index: u32) -> Result<usize, usize> {
        self.xlinks.binary_search_by_key(&index, |e| e.index)
    }

    fn xget(&self, index: u32) -> Option<&XLinks<N, O>> {
        self.xfind(index).ok().map(|i| &self.xlinks[i])
    }

    /// A entrada de `index`, criada (e cobrada) se faltar.
    fn xentry(&mut self, index: u32) -> Result<&mut XLinks<N, O>, Error> {
        let at = match self.xfind(index) {
            Ok(at) => at,
            Err(at) => {
                reserve_one(&mut self.charge, &mut self.xlinks)?;
                self.xlinks.insert(
                    at,
                    XLinks {
                        index,
                        parent: None,
                        children: Vec::new(),
                    },
                );
                at
            }
        };
        Ok(&mut self.xlinks[at])
    }

    /// Tira a entrada de `index` se ela ficou vazia.
    fn xprune(&mut self, index: u32) {
        if let Ok(at) = self.xfind(index)
            && self.xlinks[at].parent.is_none()
            && self.xlinks[at].children.is_empty()
        {
            self.xremove(at);
        }
    }

    /// Tira a entrada `at`, com os elos dela, e devolve o que custavam.
    fn xremove(&mut self, at: usize) {
        let entry = self.xlinks.remove(at);
        let bytes = entry.bytes();
        // A memória volta ao heap antes de os bytes voltarem à cota.
        drop(entry);
        self.charge.shrink(bytes);
        release_spare(&mut self.charge, &mut self.xlinks);
    }

    /// Índice do slot de `h` (só capabilities, não marcadores).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidHandle`] como em [`get`](Self::get).
    pub fn index(&self, h: Handle) -> Result<u32, Error> {
        self.index_of(h)
    }

    /// Geração atual do slot `index`.
    #[must_use]
    pub fn generation_of(&self, index: u32) -> u8 {
        self.slot(index).generation
    }

    /// Verdadeiro se o slot `index` está ocupado (capability ou marcador)
    /// na geração `generation`.
    #[must_use]
    pub fn holds(&self, index: u32, generation: u8) -> bool {
        index != 0
            && index < self.fresh
            && self.slot(index).generation == generation
            && (self.slot(index).cap.is_some() || self.slot(index).tomb)
    }

    /// Verdadeiro se `index` é o alvo da revogação em andamento.
    #[must_use]
    pub fn is_revoking(&self, index: u32) -> bool {
        self.revoking == Some(index)
    }

    /// Verdadeiro se o slot é um marcador.
    #[must_use]
    pub fn is_tomb(&self, index: u32) -> bool {
        self.slot(index).tomb
    }

    /// Pai local, se houver.
    #[must_use]
    pub fn local_parent(&self, index: u32) -> Option<u32> {
        let parent = self.slot(index).parent;
        (parent != NIL).then_some(parent)
    }

    /// Primeiro filho local, se houver.
    #[must_use]
    pub fn first_local_child(&self, index: u32) -> Option<u32> {
        let child = self.slot(index).first_child;
        (child != NIL).then_some(child)
    }

    /// O slot tem elos remotos (pai ou filhos).
    #[must_use]
    pub fn has_xlinks(&self, index: u32) -> bool {
        self.xfind(index).is_ok()
    }

    /// O slot tem filhos, locais ou remotos (vencidos inclusive).
    #[must_use]
    pub fn has_children(&self, index: u32) -> bool {
        self.slot(index).first_child != NIL
            || self.xget(index).is_some_and(|e| !e.children.is_empty())
    }

    /// Pai remoto, se houver.
    #[must_use]
    pub fn xparent(&self, index: u32) -> Option<XRef<N, O>> {
        self.xget(index).and_then(|e| e.parent.clone())
    }

    /// Primeiro filho remoto, se houver.
    #[must_use]
    pub fn first_xchild(&self, index: u32) -> Option<XRef<N, O>> {
        self.xget(index).and_then(|e| e.children.first().cloned())
    }

    /// Faz de `parent` o pai remoto de `index`, uma raiz local.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota ou memória para o elo;
    /// [`Error::InvalidArgument`] se `index` tiver pai local.
    pub fn set_xparent(&mut self, index: u32, parent: XRef<N, O>) -> Result<(), Error> {
        if self.slot(index).parent != NIL {
            return Err(Error::InvalidArgument);
        }
        self.charge.grow(Self::PINNED_BYTES)?;
        let entry = match self.xentry(index) {
            Ok(entry) => entry,
            Err(e) => {
                self.charge.shrink(Self::PINNED_BYTES);
                return Err(e);
            }
        };
        let old = entry.parent.replace(parent);
        if old.is_some() {
            drop(old);
            self.charge.shrink(Self::PINNED_BYTES);
        }
        Ok(())
    }

    /// Esquece o pai remoto de `index`.
    pub fn clear_xparent(&mut self, index: u32) {
        if let Ok(at) = self.xfind(index) {
            if self.xlinks[at].parent.take().is_some() {
                self.charge.shrink(Self::PINNED_BYTES);
            }
            self.xprune(index);
        }
    }

    /// Acrescenta `child` aos filhos remotos de `index`, descartando antes
    /// os filhos em tabelas que já morreram.
    ///
    /// # Errors
    ///
    /// [`Error::QuotaExceeded`] sem cota ou memória.
    pub fn add_xchild(&mut self, index: u32, child: XRef<N, O>) -> Result<(), Error> {
        if let Ok(at) = self.xfind(index) {
            let children = &mut self.xlinks[at].children;
            let before = children.len();
            children.retain(|c| !c.dead());
            let dead = (before - children.len()) as u64;
            self.charge.shrink(dead * Self::PINNED_BYTES);
            if dead > 0 {
                release_spare(&mut self.charge, children);
            }
        }
        self.charge.grow(Self::PINNED_BYTES)?;
        let added = self.push_xchild(index, child);
        if added.is_err() {
            self.charge.shrink(Self::PINNED_BYTES);
            self.xprune(index);
        }
        added
    }

    /// Põe `child`, com o bloco dele já pago, na entrada de `index`.
    fn push_xchild(&mut self, index: u32, child: XRef<N, O>) -> Result<(), Error> {
        self.xentry(index)?;
        let at = self.xfind(index).map_err(|_| Error::InvalidHandle)?;
        let children = &mut self.xlinks[at].children;
        reserve_one(&mut self.charge, children)?;
        children.push(child);
        Ok(())
    }

    /// Tira dos filhos remotos de `index` o elo para o slot `child` de
    /// `space` (na geração `generation`); falso se não estava lá.
    pub fn remove_xchild(
        &mut self,
        index: u32,
        space: &Arc<SpinLock<Self>>,
        child: u32,
        generation: u8,
    ) -> bool {
        let Ok(at) = self.xfind(index) else {
            return false;
        };
        let children = &mut self.xlinks[at].children;
        let Some(i) = children.iter().position(|c| c.is(space, child, generation)) else {
            return false;
        };
        children.swap_remove(i);
        self.charge.shrink(Self::PINNED_BYTES);
        release_spare(&mut self.charge, children);
        self.xprune(index);
        true
    }

    /// Tira dos filhos remotos de `index` o primeiro elo, se for `child`
    /// (elo vencido, achado ao percorrer a árvore).
    pub fn drop_first_xchild(&mut self, index: u32, child: &XRef<N, O>) {
        if let Ok(at) = self.xfind(index)
            && self.xlinks[at].children.first().is_some_and(|c| {
                core::ptr::eq(c.space.as_ptr(), child.space.as_ptr())
                    && c.index == child.index
                    && c.generation == child.generation
            })
        {
            let children = &mut self.xlinks[at].children;
            children.swap_remove(0);
            self.charge.shrink(Self::PINNED_BYTES);
            release_spare(&mut self.charge, children);
            self.xprune(index);
        }
    }

    /// `cap_delete` de um slot com descendentes remotos: tira a capability
    /// (para quem chama destruí-la sem a trava) e deixa um marcador no
    /// lugar, com os mesmos elos.
    pub fn entomb(&mut self, index: u32) -> Option<Cap<O>> {
        let slot = self.slot_mut(index);
        let cap = slot.cap.take()?;
        slot.tomb = true;
        self.live -= 1;
        Some(cap)
    }

    /// Libera o slot `index`, que não pode ter filhos (locais ou remotos):
    /// tira-o da lista de irmãos, esquece o pai remoto e encerra a
    /// revogação que o tinha como alvo. Devolve a capability (nenhuma num
    /// marcador).
    pub fn free_leaf(&mut self, index: u32) -> Option<Cap<O>> {
        debug_assert!(!self.has_children(index));
        if let Ok(at) = self.xfind(index) {
            self.xremove(at);
        }
        if self.revoking == Some(index) {
            self.revoking = None;
        }
        self.unlink_lifting_children(index);
        self.release(index)
    }

    /// Confere a tabela de elos remotos (parte de `check_invariants`).
    pub(super) fn check_xlinks(&self) -> Result<(), &'static str> {
        for pair in self.xlinks.windows(2) {
            if pair[0].index >= pair[1].index {
                return Err("elos remotos fora de ordem");
            }
        }
        for e in &self.xlinks {
            if !self.holds(e.index, self.slot(e.index).generation) {
                return Err("elos remotos de slot livre");
            }
            if e.parent.is_none() && e.children.is_empty() {
                return Err("entrada de elos remotos vazia");
            }
            if e.parent.is_some() && self.slot(e.index).parent != NIL {
                return Err("pai remoto em slot com pai local");
            }
        }
        let xlinks = self.xlinks.capacity() as u64 * Self::XENTRY_BYTES
            + self.xlinks.iter().map(XLinks::bytes).sum::<u64>();
        let leaves = self.leaves.len() as u64 * Self::LEAF_BYTES;
        if self.charge.bytes() != Self::OBJECT_BYTES + leaves + xlinks {
            return Err("cobrança diferente do que a tabela ocupa");
        }
        Ok(())
    }
}
