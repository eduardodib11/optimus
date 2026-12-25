//! `ogbnf`: a gramática que restringe a saída do `oie` (ADR 0084, item 11;
//! T-826). A gramática chega do cliente em texto e é entrada hostil; a
//! especificação do formato está em `docs/spec/gramatica.md`.
//!
//! - [`Grammar::parse`] lê um subconjunto do GBNF do `llama.cpp` e o compila
//!   para um autômato de pilha sobre bytes;
//! - [`Vocabulary`] guarda os tokens do modelo em árvore de prefixos;
//! - [`Matcher`] acompanha uma geração: dá a máscara dos tokens que ainda
//!   continuam uma frase válida, avança com o token escolhido e diz quando e
//!   como parar.
//!
//! Sem gramática (texto livre), o `oie` não usa nada disto.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod class;
mod compile;
mod matcher;
mod parse;
#[cfg(test)]
mod tests;
mod vocab;

pub use compile::Grammar;
pub use matcher::{Matcher, Overflow, Stop};
pub use vocab::{Mask, Vocabulary};

/// Maior texto de gramática, em bytes (ADR 0084, item 11).
pub const MAX_SOURCE: usize = 64 * 1024;
/// Maior contagem numa repetição `{m,n}`.
pub const MAX_REPEAT: u32 = 65_535;
/// Maior gramática compilada, em estados do autômato.
pub const MAX_STATES: usize = 100_000;
/// Maior aninhamento de parênteses, e de repetições umas dentro das outras.
pub const MAX_DEPTH: usize = 32;

/// Por que a gramática foi recusada. Na interface do `oie`, tudo isto é
/// `BadGrammar`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Texto, repetição, aninhamento ou autômato além dos limites.
    TooLarge,
    /// Texto que não é UTF-8.
    NotUtf8,
    /// Construção fora do formato, no byte indicado.
    Syntax(usize),
    /// Regra usada e não definida.
    UndefinedRule,
    /// Regra definida duas vezes.
    DuplicateRule,
    /// Falta a regra `root`.
    NoRoot,
    /// Uma regra chama a si mesma antes de consumir um byte.
    LeftRecursion,
    /// Uma regra nunca termina.
    EndlessRule,
    /// Classe que não aceita caractere nenhum.
    EmptyClass,
}
