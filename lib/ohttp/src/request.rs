//! Escrita do pedido.

use core::fmt::Write as _;

use crate::Error;

/// Método do pedido: a `web.fetch` só usa `GET`; o `DoH`, `POST`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
}

/// Um pedido. Não há cabeçalho livre: sem cookie, sem autenticação e sem
/// `Referer` (ADR 0090, item 2).
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// Método.
    pub method: Method,
    /// Cabeçalho `Host`: nome, com porta opcional.
    pub host: &'a str,
    /// Caminho e consulta, já codificados, começando por `/`.
    pub target: &'a str,
    /// Cabeçalho `User-Agent`.
    pub user_agent: &'a str,
    /// Cabeçalho `Accept`.
    pub accept: &'a str,
    /// Tipo e corpo.
    pub body: Option<(&'a str, &'a [u8])>,
    /// Pede `Connection: close`.
    pub close: bool,
}

struct Out<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Out<'_> {
    fn bytes(&mut self, b: &[u8]) -> Result<(), Error> {
        let end = self.len.checked_add(b.len()).ok_or(Error::NoSpace)?;
        let dst = self.buf.get_mut(self.len..end).ok_or(Error::NoSpace)?;
        dst.copy_from_slice(b);
        self.len = end;
        Ok(())
    }
}

impl core::fmt::Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.bytes(s.as_bytes()).map_err(|_| core::fmt::Error)
    }
}

/// Valor de cabeçalho: ASCII visível e espaço, sem quebra de linha.
fn is_value(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| (0x20..0x7f).contains(&b))
}

/// Escreve o pedido em `out` e devolve o tamanho.
///
/// # Errors
///
/// [`Error::Request`] se um campo tiver byte que mude o enquadramento (CR,
/// LF, espaço no caminho, não ASCII); [`Error::NoSpace`] se não couber.
pub fn write_request(r: &Request<'_>, out: &mut [u8]) -> Result<usize, Error> {
    let host_ok = !r.host.is_empty()
        && r.host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:[]".contains(&b));
    let target_ok = r.target.starts_with('/') && r.target.bytes().all(|b| b.is_ascii_graphic());
    let type_ok = r.body.is_none_or(|(t, _)| is_value(t));
    if !(host_ok && target_ok && type_ok && is_value(r.user_agent) && is_value(r.accept)) {
        return Err(Error::Request);
    }
    let method = match r.method {
        Method::Get => "GET",
        Method::Post => "POST",
    };
    let mut o = Out { buf: out, len: 0 };
    write!(
        o,
        "{method} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: {}\r\n",
        r.target, r.host, r.user_agent, r.accept
    )
    .map_err(|_| Error::NoSpace)?;
    if let Some((content_type, body)) = r.body {
        write!(
            o,
            "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
            body.len()
        )
        .map_err(|_| Error::NoSpace)?;
    } else if r.method == Method::Post {
        // Há servidor que responde 411 a um `POST` sem tamanho.
        o.bytes(b"Content-Length: 0\r\n")?;
    }
    // Sem isto o servidor pode comprimir, e a `Response` recusa a resposta.
    if r.method == Method::Get {
        o.bytes(b"Accept-Encoding: identity\r\n")?;
    }
    if r.close {
        o.bytes(b"Connection: close\r\n")?;
    }
    o.bytes(b"\r\n")?;
    if let Some((_, body)) = r.body {
        o.bytes(body)?;
    }
    Ok(o.len)
}
