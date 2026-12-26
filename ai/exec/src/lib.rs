//! O `ai-exec`: conduz cada pedido do usuário (ADR 0081) e executa os planos
//! OPS. Por enquanto só há a ponte entre o catálogo de ferramentas e o plano, a
//! calculadora e o cartão da tarefa; a execução e o serviço vêm nos próximos PRs da T-841.
//!
//! O plano e os textos vêm de modelos que podem ter sido manipulados: são dado
//! hostil.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod calc;
pub mod painel;
pub mod ponte;

#[cfg(test)]
mod testes_painel;
#[cfg(test)]
mod testes_ponte;
