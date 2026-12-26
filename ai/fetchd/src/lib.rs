//! O `fetchd` (ADR 0090): a ferramenta `web.fetch`. Aqui fica tudo o que não
//! toca no kernel, testado no host; `main.rs` liga aos serviços.
//!
//! A URL vem de um plano e a resposta, de um servidor qualquer: as duas são
//! dado hostil. Só HTTPS por nome, sem cookie, autenticação nem `Referer`, e o
//! que volta é texto simples.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod busca;
mod url;
/// O código do contrato `web.oidl`, gerado pelo `oidlc`.
#[allow(clippy::all, clippy::pedantic)]
pub mod web_servidor;

pub use busca::{Feito, Rede, busca, erro_http, resgate_hash};
pub use url::Url;

/// Maior URL (o `string<2048>` do contrato).
pub const MAX_URL: usize = 2048;
/// Maior nome de servidor: o que o `connect_name` do `netd` aceita.
pub const MAX_HOST: usize = 64;
/// Maior corpo de resposta (ADR 0090, item 2).
pub const MAX_BODY: usize = 2 << 20;
/// Maior cabeça de resposta.
pub const MAX_HEAD: usize = 16 << 10;
/// Maior texto gravado; o `optfs` grava uma região de até 128 KiB num commit.
pub const MAX_TEXT: usize = 128 << 10;
/// Redirecionamentos seguidos no mesmo domínio (ADR 0090, item 3).
pub const MAX_REDIRECTS: usize = 3;
/// Prazo de uma busca inteira (ADR 0090, item 2).
pub const TIME_NS: u64 = 30_000_000_000;
/// `User-Agent` fixo e genérico, igual em todas as máquinas.
pub const USER_AGENT: &str = "Mozilla/5.0";
/// Os tipos aceitos.
pub const ACCEPT: &str = "text/html, text/plain, application/json";

#[cfg(test)]
mod tests;
