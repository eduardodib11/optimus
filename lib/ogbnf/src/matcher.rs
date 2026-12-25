//! O autômato em movimento. Uma configuração é um estado mais uma pilha de
//! retornos; as pilhas iguais têm o mesmo número, então configurações
//! repetidas somem e a ambiguidade da gramática não multiplica o trabalho.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;

use crate::compile::{Grammar, RETURN, State};
use crate::vocab::{Mask, Vocabulary};

/// Configurações visitadas entre dois bytes.
const MAX_CONFIGS: usize = 8192;
/// Pilhas distintas numa geração.
const MAX_STACKS: usize = 1 << 17;
/// Configurações visitadas numa máscara ou num token: o teto de CPU de um
/// passo, para uma gramática hostil não prender o `oie`.
const MAX_WORK: usize = 1 << 23;

/// A gramática pede mais memória ou tempo que o teto. A geração falha.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Overflow;

/// Por que a geração para.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// A frase fechou e nada mais cabe nela.
    End,
    /// O limite de tokens acabou com a frase fechada.
    Limit,
    /// O limite acabou antes de a frase fechar: `Incompleto`.
    Incomplete,
}

/// Onde o autômato pode estar depois dos bytes lidos.
#[derive(Default)]
struct Set {
    /// `(estado que consome, pilha)`.
    configs: Vec<(u32, u32)>,
    /// A frase pode acabar aqui.
    complete: bool,
}

impl Set {
    fn is_dead(&self) -> bool {
        self.configs.is_empty() && !self.complete
    }
}

/// Acompanha uma geração sobre uma [`Grammar`].
pub struct Matcher<'g> {
    grammar: &'g Grammar,
    /// `(retorno, pilha de baixo)`; a pilha 0 é a vazia.
    stacks: Vec<(u32, u32)>,
    known: BTreeMap<(u32, u32), u32>,
    current: Set,
    todo: Vec<(u32, u32)>,
    work: usize,
}

impl<'g> Matcher<'g> {
    /// No começo de uma frase de `root`.
    ///
    /// # Errors
    /// O começo da gramática já passa dos tetos.
    pub fn new(grammar: &'g Grammar) -> Result<Self, Overflow> {
        let mut matcher = Self {
            grammar,
            stacks: Vec::from([(RETURN, 0)]),
            known: BTreeMap::new(),
            current: Set::default(),
            todo: Vec::new(),
            work: 0,
        };
        let mut start = Set::default();
        let root = grammar.starts[grammar.root as usize];
        matcher.todo.push((root, 0));
        matcher.closure(&mut start)?;
        matcher.current = start;
        Ok(matcher)
    }

    /// Se o texto até aqui é uma frase inteira; só então o token de fim vale.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.current.complete
    }

    /// Se a geração deve parar, com `generated` tokens já emitidos.
    #[must_use]
    pub fn stop(&self, generated: u32, limit: u32) -> Option<Stop> {
        if self.current.configs.is_empty() {
            Some(Stop::End)
        } else if generated < limit {
            None
        } else if self.current.complete {
            Some(Stop::Limit)
        } else {
            Some(Stop::Incomplete)
        }
    }

    /// Lê os bytes do token escolhido. `false`: eles não continuam a frase, e
    /// nada muda.
    ///
    /// # Errors
    /// Teto estourado.
    pub fn accept(&mut self, bytes: &[u8]) -> Result<bool, Overflow> {
        self.work = 0;
        let mut set = Set::default();
        let mut next = Set::default();
        for (i, &byte) in bytes.iter().enumerate() {
            let from = if i == 0 { &self.current } else { &set };
            let seeds = core::mem::take(&mut self.todo);
            self.todo = step(self.grammar, from, byte, seeds);
            self.closure(&mut next)?;
            if next.is_dead() {
                return Ok(false);
            }
            core::mem::swap(&mut set, &mut next);
        }
        if !bytes.is_empty() {
            self.current = set;
        }
        Ok(true)
    }

    /// Marca em `mask` os tokens que continuam uma frase válida.
    ///
    /// # Errors
    /// Teto estourado.
    pub fn mask(&mut self, vocabulary: &Vocabulary, mask: &mut Mask) -> Result<(), Overflow> {
        mask.reset(vocabulary.size);
        self.work = 0;
        // Um conjunto por profundidade da árvore, reaproveitado.
        let mut sets: Vec<Set> = Vec::new();
        let mut i = 0;
        while let Some(node) = vocabulary.nodes.get(i) {
            let depth = usize::from(node.depth) - 1;
            if sets.len() == depth {
                sets.push(Set::default());
            }
            let mut set = core::mem::take(&mut sets[depth]);
            let from = match depth.checked_sub(1) {
                Some(parent) => &sets[parent],
                None => &self.current,
            };
            let seeds = core::mem::take(&mut self.todo);
            self.todo = step(self.grammar, from, node.byte, seeds);
            self.closure(&mut set)?;
            let dead = set.is_dead();
            sets[depth] = set;
            if dead {
                i = node.skip as usize;
                continue;
            }
            vocabulary.ids(i).iter().for_each(|&id| mask.set(id));
            i += 1;
        }
        Ok(())
    }

    /// Segue tudo o que não consome byte, a partir de `todo`, para `out`.
    fn closure(&mut self, out: &mut Set) -> Result<(), Overflow> {
        out.configs.clear();
        out.complete = false;
        let grammar = self.grammar;
        // O caso comum, no meio de um literal ou de um caractere.
        if let [config] = self.todo[..]
            && matches!(grammar.states[config.0 as usize], State::Bytes(_))
        {
            self.todo.clear();
            out.configs.push(config);
            return Ok(());
        }
        let mut seen = BTreeSet::new();
        while let Some(config) = self.todo.pop() {
            if !seen.insert(config) {
                continue;
            }
            self.work += 1;
            if seen.len() > MAX_CONFIGS || self.work > MAX_WORK {
                self.todo.clear();
                return Err(Overflow);
            }
            let (state, stack) = config;
            match &grammar.states[state as usize] {
                State::Bytes(_) => out.configs.push(config),
                State::Split(targets) => {
                    self.todo.extend(targets.iter().map(|&t| (t, stack)));
                }
                State::Call { rule, ret } => {
                    // Chamada no fim da regra não empilha: a recursão à
                    // direita fica com a pilha do mesmo tamanho.
                    let stack = if *ret == RETURN {
                        stack
                    } else {
                        self.intern(*ret, stack)?
                    };
                    self.todo.push((grammar.starts[*rule as usize], stack));
                }
                State::Return if stack == 0 => out.complete = true,
                State::Return => self.todo.push(self.stacks[stack as usize]),
            }
        }
        Ok(())
    }

    fn intern(&mut self, ret: u32, stack: u32) -> Result<u32, Overflow> {
        if let Some(&id) = self.known.get(&(ret, stack)) {
            return Ok(id);
        }
        if self.stacks.len() >= MAX_STACKS {
            self.todo.clear();
            return Err(Overflow);
        }
        let id = u32::try_from(self.stacks.len()).map_err(|_| Overflow)?;
        self.stacks.push((ret, stack));
        self.known.insert((ret, stack), id);
        Ok(id)
    }
}

/// Os destinos de `byte` a partir do conjunto, em `seeds` (vazio na entrada).
fn step(grammar: &Grammar, from: &Set, byte: u8, mut seeds: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    for &(state, stack) in &from.configs {
        if let State::Bytes(edges) = &grammar.states[state as usize] {
            let hits = edges.iter().filter(|e| (e.low..=e.high).contains(&byte));
            seeds.extend(hits.map(|e| (e.next, stack)));
        }
    }
    seeds
}
