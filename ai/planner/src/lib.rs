//! O planejador (ADR 0081, itens 5 a 7; T-843): recebe do `ai-exec` o que
//! pode ver, monta o contexto do modelo e devolve **uma** resposta em texto ou
//! **um** plano OPS. Não tem ferramenta, rede nem arquivo: o que ele devolve é
//! dado, e quem checa e executa é o `ai-exec`.
//!
//! - [`montagem`]: o único caminho de um byte do contexto até o modelo.
//! - [`prefixo`]: as instruções e o catálogo de ferramentas, iguais em todo
//!   pedido (o `oie` os guarda em cache).
//! - [`gramatica`]: o formato da saída.
//! - [`ciclo`]: a geração, o cabeçalho com a autoavaliação e a autocrítica.
//!
//! Tudo aqui roda no host; `main.rs` liga aos serviços.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod ciclo;
mod completa;
pub mod gramatica;
pub mod montagem;
pub mod prefixo;

#[cfg(test)]
mod testes;

/// Contexto pedido ao `oie` em `abrir`, em tokens (o cache KV do Lite, ADR
/// 0088).
pub const CONTEXTO: u32 = 4096;
/// Limite de tokens gerados quando o `ai-exec` não diz, e o maior aceito.
pub const LIMITE: u32 = 1024;
/// Autocríticas por pedido, no máximo.
pub const CRITICAS: u8 = 1;
/// Bytes por token na estimativa, para errar para mais.
pub const BYTES_POR_TOKEN: usize = 3;
