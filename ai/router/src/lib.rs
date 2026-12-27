//! O que o `ai-router` decide sem modelo de linguagem (ADR 0081, item 4):
//! primeiro a [`gramatica`] de comandos, que já devolve um plano OPS; se nada
//! casa, o [`classificador`] escolhe entre conversa e planejamento.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod classificador;
pub mod gramatica;
pub mod texto;

use alloc::string::String;

use classificador::Modelo;
use gramatica::Gramatica;

/// Os comandos em pt-BR e en-US.
pub const COMANDOS: &str = include_str!("../../../data/router/comandos.txt");
/// Os pesos treinados por `tools/router-treino`.
pub const PESOS: &[u8] = include_bytes!("../../../data/router/modelo.bin");

/// Maior texto que vai junto de um plano (`Exec.executar`).
pub const MAX_TEXTO_EXECUTAR: usize = 1024;
/// Maior plano de `Exec.executar`.
pub const MAX_PLANO: usize = 2900;

/// Para onde vai um pedido.
#[derive(Debug, PartialEq, Eq)]
pub enum Destino {
    /// A gramática resolveu: este plano roda sem planejador.
    Plano(String),
    /// Só conversa.
    Conversa,
    /// Precisa do planejador.
    Planejar,
    /// Desfazer o último pedido que mudou arquivos (T-889). Não é uma
    /// ferramenta: o planejador não tem como pedir.
    Desfazer,
}

/// O corpo do bloco `[desfazer]` de [`COMANDOS`], no lugar de um plano.
const DESFAZER: &str = "!desfazer\n";

/// A gramática e o modelo prontos para uso.
pub struct Roteador {
    gramatica: Gramatica,
    modelo: Modelo<'static>,
}

impl Roteador {
    /// Lê [`COMANDOS`] e [`PESOS`]; `None` se algum estiver malformado.
    #[must_use]
    pub fn novo() -> Option<Self> {
        Some(Self {
            gramatica: Gramatica::le(COMANDOS)?,
            modelo: Modelo::le(PESOS)?,
        })
    }

    /// O destino de um pedido do usuário.
    #[must_use]
    pub fn roteia(&self, texto: &str) -> Destino {
        if texto.len() <= MAX_TEXTO_EXECUTAR
            && let Some(plano) = self.gramatica.casa(texto)
            && plano.len() <= MAX_PLANO
        {
            return if plano == DESFAZER {
                Destino::Desfazer
            } else {
                Destino::Plano(plano)
            };
        }
        if self.modelo.conversa(texto) {
            Destino::Conversa
        } else {
            Destino::Planejar
        }
    }
}

#[cfg(test)]
mod tests;
