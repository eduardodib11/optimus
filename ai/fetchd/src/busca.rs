//! Uma busca: o pedido, os redirecionamentos e o texto da resposta.

use alloc::string::{String, ToString};

use ohttp::html::{self, Charset};
use ohttp::{Method, Request, Response, write_request};

use crate::web_servidor::WebError;
use crate::{ACCEPT, MAX_REDIRECTS, USER_AGENT, Url};

/// A resposta em leitura, nos buffers de quem busca.
#[doc(hidden)]
pub type Resposta<'a> = Response<&'a mut [u8], &'a mut [u8]>;

/// Uma ida ao servidor.
pub trait Rede {
    /// Abre uma conexão TLS com `url`, escreve `pedido` e entrega o que
    /// chegar a `resposta`, até ela terminar ou até `prazo`.
    ///
    /// # Errors
    ///
    /// O motivo, se a resposta não terminou.
    fn troca(
        &mut self,
        url: &Url,
        pedido: &[u8],
        resposta: &mut Resposta<'_>,
        prazo: u64,
    ) -> Result<(), WebError>;
}

/// O resultado de uma busca.
#[derive(Debug, PartialEq, Eq)]
pub enum Feito {
    /// Há `len` bytes de texto no começo do buffer de saída.
    Pagina(usize),
    /// Redirecionamento para outro domínio, que pede autorização própria.
    Redireciona(String),
}

/// O erro de uma resposta HTTP recusada.
#[must_use]
pub const fn erro_http(e: ohttp::Error) -> WebError {
    match e {
        ohttp::Error::BodyTooLarge | ohttp::Error::HeadTooLarge => WebError::TooLarge,
        ohttp::Error::Truncated => WebError::Connect,
        _ => WebError::Status,
    }
}

/// O BLAKE3 do corpo do pedido com o `auth` (os 8 primeiros bytes) zerado, o
/// que o `policyd` compara no resgate (ADR 0086).
#[must_use]
pub fn resgate_hash(corpo: &[u8]) -> Option<[u8; 32]> {
    let resto = corpo.get(8..)?;
    let mut h = optcrypt::blake3::Hasher::new();
    h.update(&[0; 8]);
    h.update(resto);
    Some(h.finalize())
}

/// O que fazer com o corpo, pelo `Content-Type`.
enum Tipo {
    Html,
    Texto,
}

fn tipo(content_type: &[u8]) -> Option<Tipo> {
    let media = content_type
        .split(|&b| b == b';')
        .next()
        .unwrap_or_default();
    let media = media.trim_ascii().to_ascii_lowercase();
    match media.as_slice() {
        b"text/html" | b"application/xhtml+xml" => Some(Tipo::Html),
        b"text/plain" | b"application/json" => Some(Tipo::Texto),
        m if m.starts_with(b"application/") && m.ends_with(b"+json") => Some(Tipo::Texto),
        _ => None,
    }
}

/// Acrescentado ao texto que não coube.
const CORTADO: &[u8] = b"\n[texto cortado]";

fn converte(tipo: &Tipo, content_type: &[u8], corpo: &[u8], saida: &mut [u8]) -> usize {
    let charset = match Charset::from_content_type(content_type) {
        // JSON é UTF-8 (RFC 8259).
        Charset::Unknown if content_type.windows(4).any(|w| w == b"json") => Charset::Utf8,
        c => c,
    };
    let room = saida.len().saturating_sub(CORTADO.len());
    let texto = match tipo {
        Tipo::Html => html::to_text(corpo, charset, &mut saida[..room]),
        Tipo::Texto => html::plain_to_text(corpo, charset, &mut saida[..room]),
    };
    if texto.truncated {
        saida[texto.len..texto.len + CORTADO.len()].copy_from_slice(CORTADO);
        return texto.len + CORTADO.len();
    }
    texto.len
}

/// Busca `url`, seguindo até [`MAX_REDIRECTS`] redirecionamentos no mesmo
/// domínio, e escreve o texto em `saida`.
///
/// # Errors
///
/// O motivo, como vai a quem chamou.
pub fn busca<R: Rede>(
    rede: &mut R,
    mut url: Url,
    cabeca: &mut [u8],
    corpo: &mut [u8],
    saida: &mut [u8],
    prazo: u64,
) -> Result<Feito, WebError> {
    // O pedido cabe: URL e nome têm teto.
    let mut pedido = [0u8; crate::MAX_URL + 512];
    for seguidos in 0.. {
        let host = url.authority();
        let n = write_request(
            &Request {
                method: Method::Get,
                host: &host,
                target: &url.target,
                user_agent: USER_AGENT,
                accept: ACCEPT,
                body: None,
                close: true,
            },
            &mut pedido,
        )
        .map_err(|_| WebError::BadUrl)?;
        let mut resposta = Response::new(&mut *cabeca, &mut *corpo);
        rede.troca(&url, &pedido[..n], &mut resposta, prazo)?;
        match resposta.status() {
            Some(200) => {
                let ct = resposta.header("content-type").ok_or(WebError::BadType)?;
                let t = tipo(ct).ok_or(WebError::BadType)?;
                return Ok(Feito::Pagina(converte(&t, ct, resposta.body(), saida)));
            }
            Some(301 | 302 | 303 | 307 | 308) => {
                let destino = resposta.header("location").ok_or(WebError::Status)?;
                let proxima = url.resolve(destino).ok_or(WebError::BadUrl)?;
                if !url.same_site(&proxima) {
                    return Ok(Feito::Redireciona(proxima.to_string()));
                }
                if seguidos == MAX_REDIRECTS {
                    return Err(WebError::Status);
                }
                url = proxima;
            }
            _ => return Err(WebError::Status),
        }
    }
    Err(WebError::Status)
}
