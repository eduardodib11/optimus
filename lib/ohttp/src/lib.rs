//! `ohttp`: cliente HTTP/1.1 e conversor de HTML em texto do `fetchd` e do
//! `DoH` (ADR 0090, itens 2, 6 e 7; T-851).
//!
//! Tudo o que chega do servidor é dado hostil. A crate não faz E/S e não
//! aloca: quem chama escreve o pedido ([`write_request`]) no cano do `tlsd`,
//! entrega os bytes recebidos a [`Response`], em pedaços de qualquer
//! tamanho, e converte o corpo HTML com [`html::to_text`].
//!
//! Só o enquadramento estrito da RFC 9112 é aceito: CRLF, um único
//! `Content-Length` ou `Transfer-Encoding: chunked`, nunca os dois, sem
//! dobra de cabeçalho e sem codificação de conteúdo. Resposta cortada,
//! tamanho que não bate ou *chunk* malformado viram [`Error`], e o corpo
//! parcial não é entregue.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod doh;
pub mod html;
mod request;
mod response;

pub use request::{Method, Request, write_request};
pub use response::{MAX_HEADERS, Response};

/// Por que o pedido ou a resposta foi recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Linha de estado inválida, `101` ou respostas `1xx` demais.
    StatusLine,
    /// Cabeçalho fora da gramática, ou repetido onde só pode haver um.
    Header,
    /// Cabeça maior que o buffer ou com mais de [`MAX_HEADERS`] campos.
    HeadTooLarge,
    /// `Content-Length` que não é um número.
    Length,
    /// Enquadramento ambíguo ou `Transfer-Encoding` que não é `chunked`.
    Framing,
    /// `Content-Encoding` diferente de `identity`.
    Encoding,
    /// Corpo *chunked* malformado.
    Chunk,
    /// O corpo não cabe no buffer.
    BodyTooLarge,
    /// A conexão fechou antes do fim da resposta.
    Truncated,
    /// Chegou byte depois do fim da resposta.
    Trailing,
    /// Campo do pedido com byte que não pode ir na linha.
    Request,
    /// O pedido não cabe no buffer.
    NoSpace,
}

#[cfg(test)]
mod tests;
