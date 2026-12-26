//! `ops`: leitor e checagem de tipos do OPS, a linguagem de planos da IA
//! (ADR 0020 e 0085; especificação em `docs/spec/ops.md`; T-831).
//!
//! O plano é escrito por um modelo que pode ter sido manipulado por injeção
//! de prompt: é dado hostil. [`load`] recusa o plano **inteiro** na primeira
//! violação de sintaxe, limite, nome ou tipo, antes de qualquer passo rodar.
//! [`run`] executa o plano aceito e segue a origem de cada valor (T-833): quem
//! faz os passos é o [`Host`], e cada [`Step`] diz de onde veio o que ele usa.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod ast;
mod check;
mod error;
mod lex;
mod parse;
mod run;
mod types;
mod value;

pub use ast::{Arg, Call, Expr, ExprKind, Op, Plan, Pos, Stmt, StmtKind};
pub use check::{check, parse_date};
pub use error::{Error, ErrorKind};
pub use opl::Labels;
pub use parse::parse;
pub use run::{ArgValue, Env, Failed, Host, Reason, Step, StepArg, Stopped, run};
pub use types::{Catalog, Origin, Param, Record, Ret, SCHEMAS, Tool, Type};
pub use value::{Data, Items, Value};

/// Maior plano aceito, em bytes (ADR 0085, item 2).
pub const MAX_PLAN_LEN: usize = 16 * 1024;
/// Maior número de instruções no plano inteiro; cada `else if` conta uma.
pub const MAX_STATEMENTS: usize = 64;
/// Maior aninhamento de blocos `if`/`for` (o corpo do plano é o nível 0).
pub const MAX_NESTING: usize = 4;
/// Maior altura da árvore de uma expressão.
pub const MAX_EXPR_DEPTH: usize = 8;
/// Maior lista, escrita no plano ou devolvida por ferramenta.
pub const MAX_LIST: usize = 256;
/// Maior número de passos executados (conferido pelo interpretador).
pub const MAX_STEPS: usize = 512;
/// Maior trabalho do interpretador entre os passos: cada instrução, volta de
/// laço e nó de expressão conta 1. Sem ele, quatro laços vazios aninhados
/// sobre listas cheias dariam 4 bilhões de voltas sem dar um passo.
pub const MAX_WORK: usize = 1 << 20;

/// Lê e confere um plano contra o catálogo de ferramentas.
///
/// # Errors
/// O primeiro defeito encontrado, com linha e coluna.
pub fn load(source: &[u8], catalog: Catalog<'_>) -> Result<Plan, Error> {
    let plan = parse(source)?;
    check(&plan, catalog)?;
    Ok(plan)
}

#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod tests;
