//! `holo`: toolkit declarativo de interface (T-716, ADR 0075).
//!
//! `no_std` (usa `alloc`), `#![forbid(unsafe_code)]`, sem ponto flutuante.
//! Quem usa descreve uma árvore de nós ([`Tree`]) com estilos ([`Style`]);
//! o [`layout`] calcula os retângulos (flexbox de uma linha: direção,
//! crescer, encolher, base, alinhamento, justificação, espaçamento e
//! margens); o [`Animator`] move propriedades por tempo, e a opção de
//! **redução de movimento** pula direto ao estado final; [`paint`] desenha
//! com o `forge`. Tudo é determinístico: os testes de aceite comparam
//! retângulos e somas de verificação de imagens de referência.
//!
//! Limites fixos: [`MAX_NODES`] nós, profundidade [`MAX_DEPTH`], lado de no
//! máximo [`MAX_DIM`] px. Fora disso a operação devolve [`Error`], nunca
//! pânico. A paleta vem de um arquivo de tema ([`Theme`], com alto contraste
//! num deles) e a escala de 100 a 300 % é aplicada por [`Tree::scaled`].

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]
// Aritmética de layout: tudo é limitado a MAX_DIM antes de converter.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::items_after_statements
)]

extern crate alloc;

mod anim;
mod layout;
mod paint;
mod scale;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_tema;
mod theme;
mod tree;

pub use anim::{Animator, Easing, Prop, Tween};
pub use layout::{Measure, layout};
pub use paint::paint;
pub use scale::Scale;
pub use theme::{MAX_METRIC, MAX_THEME_LEN, Theme, ThemeError};
pub use tree::{
    Align, Border, Dim, Direction, Edges, Error, Justify, Kind, MAX_DEPTH, MAX_DIM, MAX_NODES,
    NodeId, Style, Tree,
};
