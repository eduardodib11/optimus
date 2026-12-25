//! `forge`: rasterizador 2D em ponto fixo do Optimus (T-711, ADR 0075).
//!
//! `no_std` (usa `alloc`), `#![forbid(unsafe_code)]` e **sem ponto flutuante**:
//! coordenadas em ponto fixo 24.8 ([`Fx`]), cobertura do antialiasing por área
//! acumulada por linha de varredura e cores em inteiros de 8 bits. A saída é
//! determinística, então os testes comparam somas de verificação
//! ([`checksum`]) de imagens de referência.
//!
//! O `forge` desenha numa [`Target`] (pixels `ARGB8888` com alfa
//! pré-multiplicado, em sRGB) a partir de comandos ([`Command`]); não sabe de
//! superfícies, IPC nem `gpu-hal`. O texto (T-712b) está em [`Face`]: shaping,
//! hinting leve vertical e cache de glifos sobre o `ofont`.
//!
//! Primitivas: retângulo, caminho de linhas e curvas quadráticas e cúbicas,
//! setor de anel, traço (junções chanfradas, pontas retas), preenchimento
//! par-ímpar e não nulo, recorte retangular e gradiente linear e radial. A
//! parte de um quadro que não muda é guardada uma vez numa [`Layer`].

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(clippy::float_arithmetic)]
// Aritmética de raster: índices e coordenadas são limitados ao alvo (<= 2^15
// por lado) e cada conversão é coberta pelos testes de cobertura exata.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::similar_names
)]

extern crate alloc;

mod arc;
mod canvas;
mod color;
mod fixed;
mod layer;
mod paint;
mod path;
mod raster;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_anel;
#[cfg(test)]
mod tests_texto;
mod text;

pub use arc::{TURN, sin_cos};
#[cfg(feature = "contagem")]
pub use canvas::MISTURADOS;
pub use canvas::{Canvas, Command, FillRule, Target, checksum};
pub use color::Color;
pub use fixed::{Fx, ONE, from_px, isqrt};
pub use layer::Layer;
pub use paint::{Paint, Stop};
pub use path::{Path, Point, Rect};
pub use text::{
    Face, Features, LineMetrics, MAX_CHARS, MAX_HINT_SIZE, MAX_SIZE, MIN_SIZE, Mask, Placed,
    Shaped, Style, shape,
};
