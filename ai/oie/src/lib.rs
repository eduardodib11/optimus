//! `oie`: motor de inferência local do Optimus OS (SDD v1.0, seção 12.12;
//! ADR 0021 e ADR 0084).
//!
//! O decodificador (T-824) está em [`Model`], os pesos conferidos de um GGUF;
//! [`Cache`], as chaves e os valores de uma sessão, em 8 bits
//! ([`KvType::Q8`]) e reaproveitáveis pelo mesmo cliente
//! ([`Cache::resume`], o cache de prefixo); e [`Decoder`], que passa um token
//! por vez pelas camadas e devolve os logits.
//!
//! Os kernels de cálculo (T-823) são as operações sobre vetores que ele
//! repete milhões de vezes, em três níveis que dão o mesmo resultado dentro
//! de uma tolerância fixa:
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
//! O codificador de embeddings (T-828) está em [`EmbedModel`] e [`Embedder`]:
//! o texto inteiro vira um vetor em 8 bits.
//!
//! Nada aqui cria threads: quem chama as empresta por [`Workers`] (ou monta
//! uma [`Crew`] com as que criou). Um
//! produto de matriz por vetor é dividido dando a cada thread uma faixa de
//! linhas; cada linha é calculada inteira por uma chamada, então o resultado
//! não depende da divisão.

#![cfg_attr(not(test), no_std)]
// `unsafe` só em `arch`, pelo orçamento de `unsafe-allowlist.toml`.
#![deny(unsafe_code)]

extern crate alloc;

mod arch;
mod decoder;
mod encoder;
mod float;
mod kernels;
mod matrix;
mod model;
pub mod quant;
mod rope;
mod scalar;
mod workers;

pub use arch::pool::{Crew, Park};
#[doc(hidden)]
pub use arch::{Avx2, probe};
pub use decoder::{Cache, DecodeError, Decoder};
pub use encoder::{EMBED_SCALE, EMBED_TOKENS, EmbedModel, Embedder};
pub use float::store_f16;
pub use kernels::{Kernels, Level, ShapeError};
pub use model::{KvType, Model, ModelError};
pub use workers::{Serial, Workers};
