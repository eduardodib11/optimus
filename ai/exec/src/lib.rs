//! O `ai-exec`: conduz cada pedido do usuário (ADR 0081) e executa os planos
//! OPS. Aqui fica tudo o que não toca no kernel, testado no host; o serviço vem no
//! último PR da T-841.
//!
//! O plano e os textos vêm de modelos que podem ter sido manipulados: são dado
//! hostil. Um plano só roda depois de conferido por inteiro, e cada passo só
//! depois de o `policyd` responder. O que não dá para conferir não acontece, e
//! um passo com efeito nunca é tentado de novo sozinho.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod calc;
pub mod ciclo;
pub mod executor;
pub mod mundo;
pub mod painel;
pub mod ponte;

#[cfg(test)]
mod testes_ciclo;
#[cfg(test)]
mod testes_painel;
#[cfg(test)]
mod testes_ponte;
