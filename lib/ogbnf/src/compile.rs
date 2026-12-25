//! Da árvore ao autômato. Cada repetição chama o item como uma regra, então o
//! número de estados cresce com a soma das contagens, nunca com o produto.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::class::{self, Ranges, Utf8};
use crate::parse::{self, Node};
use crate::{Error, MAX_STATES};

/// Uma transição: bytes `low..=high` levam a `next`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Edge {
    pub low: u8,
    pub high: u8,
    pub next: u32,
}

pub(crate) enum State {
    /// Consome um byte.
    Bytes(Vec<Edge>),
    /// Segue por qualquer um, sem consumir.
    Split(Vec<u32>),
    /// Entra na regra e depois continua em `ret`.
    Call { rule: u32, ret: u32 },
    /// Fim da regra.
    Return,
}

/// O único estado [`State::Return`].
pub(crate) const RETURN: u32 = 0;

/// Uma gramática aceita e compilada.
pub struct Grammar {
    pub(crate) states: Vec<State>,
    /// Primeiro estado de cada regra.
    pub(crate) starts: Vec<u32>,
    pub(crate) root: u32,
}

impl Grammar {
    /// Lê e confere o texto.
    ///
    /// # Errors
    /// O primeiro defeito encontrado.
    pub fn parse(source: &[u8]) -> Result<Self, Error> {
        let source = parse::parse(source)?;
        let mut grammar = Self {
            states: Vec::from([State::Return]),
            starts: core::iter::repeat_n(RETURN, source.rules.len()).collect(),
            root: u32::try_from(source.root).map_err(|_| Error::TooLarge)?,
        };
        for (i, rule) in source.rules.iter().enumerate() {
            grammar.starts[i] = grammar.node(rule, RETURN)?;
        }
        if !grammar.solve(true).iter().all(|&ends| ends) {
            return Err(Error::EndlessRule);
        }
        grammar.no_left_recursion()?;
        Ok(grammar)
    }

    fn push(&mut self, state: State) -> Result<u32, Error> {
        if self.states.len() >= MAX_STATES {
            return Err(Error::TooLarge);
        }
        self.states.push(state);
        u32::try_from(self.states.len() - 1).map_err(|_| Error::TooLarge)
    }

    /// Compila `node` para continuar em `next`; devolve o estado de entrada.
    fn node(&mut self, node: &Node, next: u32) -> Result<u32, Error> {
        match node {
            Node::Literal(bytes) => bytes.iter().rev().try_fold(next, |next, &b| {
                let edge = Edge {
                    low: b,
                    high: b,
                    next,
                };
                self.push(State::Bytes(Vec::from([edge])))
            }),
            Node::Class(ranges) => self.class(ranges, next),
            Node::Rule(i) => {
                let rule = u32::try_from(*i).map_err(|_| Error::TooLarge)?;
                self.push(State::Call { rule, ret: next })
            }
            Node::Seq(all) => all
                .iter()
                .rev()
                .try_fold(next, |next, n| self.node(n, next)),
            Node::Alt(all) => {
                let targets: Result<Vec<u32>, Error> =
                    all.iter().map(|n| self.node(n, next)).collect();
                // Alternativas vazias ou iguais caem no mesmo estado.
                let mut targets = targets?;
                targets.sort_unstable();
                targets.dedup();
                self.push(State::Split(targets))
            }
            Node::Repeat(item, min, max) => self.repeat(item, *min, *max, next),
        }
    }

    fn repeat(&mut self, item: &Node, min: u32, max: Option<u32>, next: u32) -> Result<u32, Error> {
        let rule = if let Node::Rule(i) = item {
            u32::try_from(*i).map_err(|_| Error::TooLarge)?
        } else {
            let start = self.node(item, RETURN)?;
            self.starts.push(start);
            u32::try_from(self.starts.len() - 1).map_err(|_| Error::TooLarge)?
        };
        let mut entry = next;
        if let Some(max) = max {
            for _ in min..max {
                let call = self.push(State::Call { rule, ret: entry })?;
                entry = self.push(State::Split(Vec::from([call, next])))?;
            }
        } else {
            entry = self.push(State::Split(Vec::new()))?;
            let call = self.push(State::Call { rule, ret: entry })?;
            self.states[entry as usize] = State::Split(Vec::from([call, next]));
        }
        for _ in 0..min {
            entry = self.push(State::Call { rule, ret: entry })?;
        }
        Ok(entry)
    }

    /// As sequências UTF-8 da classe, com os finais iguais partilhados.
    fn class(&mut self, ranges: &Ranges, next: u32) -> Result<u32, Error> {
        let mut sequences = Vec::new();
        for &(low, high) in ranges {
            class::utf8(low, high, &mut sequences);
            if sequences.len() > MAX_STATES {
                return Err(Error::TooLarge);
            }
        }
        sequences.sort_unstable();
        let all: Vec<&[(u8, u8)]> = sequences.iter().map(Utf8::as_slice).collect();
        self.trie(&all, next, &mut BTreeMap::new())
    }

    /// Recursão de no máximo 4 níveis, um por byte.
    fn trie(
        &mut self,
        sequences: &[&[(u8, u8)]],
        next: u32,
        seen: &mut BTreeMap<Vec<Edge>, u32>,
    ) -> Result<u32, Error> {
        let mut edges = Vec::new();
        for group in sequences.chunk_by(|a, b| a.first() == b.first()) {
            let Some(&(low, high)) = group[0].first() else {
                continue;
            };
            let rest: Vec<&[(u8, u8)]> = group.iter().map(|s| &s[1..]).collect();
            let next = if rest[0].is_empty() {
                next
            } else {
                self.trie(&rest, next, seen)?
            };
            edges.push(Edge { low, high, next });
        }
        if let Some(&state) = seen.get(&edges) {
            return Ok(state);
        }
        let state = self.push(State::Bytes(edges.clone()))?;
        seen.insert(edges, state);
        Ok(state)
    }

    /// Para cada regra: ela chega ao fim? Com `consume`, lendo o que for
    /// preciso; sem, só por caminhos que não leem nada. Linear no autômato.
    fn solve(&self, consume: bool) -> Vec<bool> {
        let n = self.states.len();
        // Quantos sucessores ainda faltam, e quem depende de cada estado.
        let mut missing: Vec<u8> = core::iter::repeat_n(1, n).collect();
        let mut users: Vec<Vec<u32>> = core::iter::repeat_with(Vec::new).take(n).collect();
        for (i, state) in (0u32..).zip(&self.states) {
            let mut user = |of: u32| users[of as usize].push(i);
            match state {
                State::Bytes(edges) if consume => edges.iter().for_each(|e| user(e.next)),
                State::Bytes(_) | State::Return => {}
                State::Split(targets) => targets.iter().for_each(|&t| user(t)),
                State::Call { rule, ret } => {
                    missing[i as usize] = 2;
                    user(self.starts[*rule as usize]);
                    user(*ret);
                }
            }
        }
        let mut done: Vec<bool> = core::iter::repeat_n(false, n).collect();
        done[RETURN as usize] = true;
        let mut ready = Vec::from([RETURN]);
        while let Some(state) = ready.pop() {
            for &user in &users[state as usize] {
                let i = user as usize;
                if !done[i] {
                    missing[i] -= 1;
                    if missing[i] == 0 {
                        done[i] = true;
                        ready.push(user);
                    }
                }
            }
        }
        self.starts.iter().map(|&s| done[s as usize]).collect()
    }

    /// Recusa ciclo de regras chamadas antes do primeiro byte: o autômato
    /// empilharia sem parar.
    fn no_left_recursion(&self) -> Result<(), Error> {
        let empty = self.solve(false);
        let mut seen: Vec<usize> = core::iter::repeat_n(usize::MAX, self.states.len()).collect();
        let first: Vec<Vec<u32>> = self
            .starts
            .iter()
            .enumerate()
            .map(|(rule, &start)| {
                let mut calls = Vec::new();
                let mut todo = Vec::from([start]);
                while let Some(state) = todo.pop() {
                    if core::mem::replace(&mut seen[state as usize], rule) == rule {
                        continue;
                    }
                    match &self.states[state as usize] {
                        State::Split(targets) => todo.extend_from_slice(targets),
                        State::Call { rule, ret } => {
                            calls.push(*rule);
                            if empty[*rule as usize] {
                                todo.push(*ret);
                            }
                        }
                        State::Bytes(_) | State::Return => {}
                    }
                }
                calls
            })
            .collect();
        // Busca em profundidade sem recursão: 1 no caminho, 2 conferida.
        let mut mark: Vec<u8> = core::iter::repeat_n(0, first.len()).collect();
        for rule in 0..first.len() {
            if mark[rule] != 0 {
                continue;
            }
            mark[rule] = 1;
            let mut path = Vec::from([(rule, 0)]);
            while let Some(top) = path.last_mut() {
                let (rule, at) = *top;
                top.1 += 1;
                match first[rule].get(at).map(|&r| r as usize) {
                    Some(next) if mark[next] == 1 => return Err(Error::LeftRecursion),
                    Some(next) if mark[next] == 0 => {
                        mark[next] = 1;
                        path.push((next, 0));
                    }
                    Some(_) => {}
                    None => {
                        mark[rule] = 2;
                        path.pop();
                    }
                }
            }
        }
        Ok(())
    }
}
