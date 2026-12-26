//! O autômato em movimento. Uma configuração é um estado mais uma pilha de
//! retornos; as pilhas iguais têm o mesmo número, então configurações
//! repetidas somem e a ambiguidade da gramática não multiplica o trabalho.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec::Vec;
use core::ops::Deref;

use crate::compile::{Grammar, RETURN, State};
use crate::vocab::{Mask, Vocabulary};

/// Configurações distintas entre dois bytes.
const MAX_CONFIGS: usize = 4096;
/// Pilhas distintas numa geração.
const MAX_STACKS: usize = 1 << 17;
/// Teto de CPU de um passo (máscara ou token), para uma gramática hostil não
/// prender o `oie`: cada alvo e cada transição examinados contam 1. O teto
/// cresce com os bytes a ler: um fixo, mais uma folga por byte.
const BASE_WORK: usize = 1 << 22;
const WORK_PER_BYTE: usize = 64;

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
///
/// `G` é quem guarda a gramática: `&Grammar`, ou um `Rc` para o `Matcher` andar
/// junto dela numa sessão.
pub struct Matcher<G> {
    grammar: G,
    /// `(retorno, pilha de baixo)`; a pilha 0 é a vazia.
    stacks: Vec<(u32, u32)>,
    known: BTreeMap<(u32, u32), u32>,
    current: Set,
    todo: Vec<(u32, u32)>,
    /// Trabalho do passo até aqui, e o teto dele.
    work: usize,
    budget: usize,
}

impl<G: Deref<Target = Grammar> + Clone> Matcher<G> {
    /// No começo de uma frase de `root`.
    ///
    /// # Errors
    /// O começo da gramática já passa dos tetos.
    pub fn new(grammar: G) -> Result<Self, Overflow> {
        let root = grammar.starts[grammar.root as usize];
        let mut matcher = Self {
            grammar,
            stacks: Vec::from([(RETURN, 0)]),
            known: BTreeMap::new(),
            current: Set::default(),
            todo: Vec::new(),
            work: 0,
            budget: BASE_WORK,
        };
        let mut start = Set::default();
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
        self.start_step(bytes.len());
        let mut set = Set::default();
        let mut next = Set::default();
        for (i, &byte) in bytes.iter().enumerate() {
            let from = if i == 0 { &self.current } else { &set };
            let seeds = core::mem::take(&mut self.todo);
            let (seeds, cost) = step(&self.grammar, from, byte, seeds);
            self.todo = seeds;
            self.work += cost;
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
        self.start_step(vocabulary.nodes.len());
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
            let (seeds, cost) = step(&self.grammar, from, node.byte, seeds);
            self.todo = seeds;
            self.work += cost;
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

    fn start_step(&mut self, bytes: usize) {
        self.work = 0;
        self.budget = BASE_WORK.saturating_add(bytes.saturating_mul(WORK_PER_BYTE));
    }

    /// Segue tudo o que não consome byte, a partir de `todo`, para `out`.
    fn closure(&mut self, out: &mut Set) -> Result<(), Overflow> {
        out.configs.clear();
        out.complete = false;
        // Outra referência: `intern` muda o resto do `Matcher`.
        let grammar = self.grammar.clone();
        if self.work > self.budget {
            self.todo.clear();
            return Err(Overflow);
        }
        // O caso comum, no meio de um literal ou de um caractere.
        if let [config] = self.todo[..]
            && matches!(grammar.states[config.0 as usize], State::Bytes(_))
        {
            self.todo.clear();
            out.configs.push(config);
            return Ok(());
        }
        // Só entra em `todo` o que ainda não foi visto, para ele não crescer
        // com os alvos repetidos de uma gramática hostil.
        let mut seen = BTreeSet::new();
        self.todo.retain(|&config| seen.insert(config));
        while let Some(config) = self.todo.pop() {
            if seen.len() > MAX_CONFIGS || self.work > self.budget {
                self.todo.clear();
                return Err(Overflow);
            }
            let (state, stack) = config;
            let next = match &grammar.states[state as usize] {
                State::Bytes(_) => {
                    out.configs.push(config);
                    continue;
                }
                State::Split(targets) => {
                    self.work += targets.len();
                    let new = targets.iter().map(|&t| (t, stack));
                    self.todo.extend(new.filter(|&c| seen.insert(c)));
                    continue;
                }
                State::Call { rule, ret } => {
                    // Chamada no fim da regra não empilha: a recursão à
                    // direita fica com a pilha do mesmo tamanho.
                    let stack = if *ret == RETURN {
                        stack
                    } else {
                        self.intern(*ret, stack)?
                    };
                    (grammar.starts[*rule as usize], stack)
                }
                State::Return if stack == 0 => {
                    out.complete = true;
                    continue;
                }
                State::Return => self.stacks[stack as usize],
            };
            self.work += 1;
            if seen.insert(next) {
                self.todo.push(next);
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

/// Os destinos de `byte` a partir do conjunto, em `seeds` (vazio na
/// entrada), e quantas transições foram olhadas.
fn step(
    grammar: &Grammar,
    from: &Set,
    byte: u8,
    mut seeds: Vec<(u32, u32)>,
) -> (Vec<(u32, u32)>, usize) {
    let mut cost = 0;
    for &(state, stack) in &from.configs {
        if let State::Bytes(edges) = &grammar.states[state as usize] {
            cost += edges.len();
            let hits = edges.iter().filter(|e| (e.low..=e.high).contains(&byte));
            seeds.extend(hits.map(|e| (e.next, stack)));
        }
    }
    (seeds, cost)
}
