//! `oie`: motor de inferência local do Optimus OS (SDD v1.0, seção 12.12;
//! ADR 0021 e ADR 0084).
//!
//! Por ora só os kernels de cálculo (T-823): cada operação sobre vetores que
//! o decodificador repete milhões de vezes, em três níveis que dão o mesmo
//! resultado dentro de uma tolerância fixa:
//!
//! - [`Level::Scalar`], em Rust comum, é a referência dos testes;
//! - [`Level::Sse2`] roda em qualquer x86-64;
//! - [`Level::Avx2`] pede AVX2, FMA e F16C, conferidos no CPUID.
//!
//! A imagem compila para um alvo sem ponto flutuante de hardware (ADR 0025),
//! então o `f32` do Rust vira chamadas a rotinas de software: serve para uma
//! conta por linha ou por bloco, nunca para um laço quente. Os laços quentes
//! ficam em `asm!`, em [`arch`], o único lugar da crate com `unsafe`.
//!
//! Nada aqui aloca nem cria threads. Um produto de matriz por vetor é
//! dividido entre threads dando a cada uma uma faixa de linhas; cada linha é
//! calculada inteira por uma chamada, então o resultado não depende da
//! divisão.

#![cfg_attr(not(test), no_std)]
// `unsafe` só em `arch`, pelo orçamento de `unsafe-allowlist.toml`.
#![deny(unsafe_code)]

mod arch;
mod float;
mod kernels;
pub mod quant;
mod scalar;

#[doc(hidden)]
pub use arch::{Avx2, probe};
pub use float::store_f16;
pub use kernels::{Kernels, Level, ShapeError};
