//! DNS sobre HTTPS (RFC 8484), o lado do cliente sobre o cano do `tlsd`
//! (ADR 0090, item 7; T-853). O `netd` monta a consulta DNS de sempre, põe-na
//! num `POST` ([`write_query`]) e entrega o que volta ao [`Reader`].
//!
//! Um pedido por vez na mesma conexão, sem *pipelining*. Como no resto da
//! crate, a resposta é dado hostil: enquadramento errado, sobra depois do fim
//! ou corpo grande demais são [`Error`] e a conexão não serve mais.

use crate::{Error, Method, Request, Response, write_request};

/// O tipo das consultas e das respostas.
const MEDIA_TYPE: &str = "application/dns-message";
/// `User-Agent` fixo e genérico, igual em todas as máquinas.
const USER_AGENT: &str = "optimus";
/// Maior cabeça de resposta.
pub const MAX_HEAD: usize = 4096;
/// Maior resposta DNS: a cadeia do DNSSEC traz `DNSKEY` e negações que passam
/// de 1 KiB.
pub const MAX_ANSWER: usize = 8192;

/// Escreve em `out` o `POST` da consulta `query` (mensagem DNS, sem prefixo
/// de tamanho) e devolve o tamanho.
///
/// # Errors
///
/// Os de [`write_request`].
pub fn write_query(host: &str, path: &str, query: &[u8], out: &mut [u8]) -> Result<usize, Error> {
    write_request(
        &Request {
            method: Method::Post,
            host,
            target: path,
            user_agent: USER_AGENT,
            accept: MEDIA_TYPE,
            body: Some((MEDIA_TYPE, query)),
            close: false,
        },
        out,
    )
}

/// Lê as respostas de uma conexão, uma por vez. Os buffers são de quem
/// chama ([`MAX_HEAD`] e [`MAX_ANSWER`]): no `netd` ficam no heap, porque 12
/// KiB estouram a pilha dele.
pub struct Reader<H, B> {
    response: Response<H, B>,
}

impl<H, B> Reader<H, B>
where
    H: AsRef<[u8]> + AsMut<[u8]>,
    B: AsRef<[u8]> + AsMut<[u8]>,
{
    /// Leitor vazio sobre os buffers da cabeça e do corpo.
    pub fn new(head: H, body: B) -> Self {
        Self {
            response: Response::new(head, body),
        }
    }

    /// Entrega bytes recebidos; `true` quando a resposta terminou.
    ///
    /// # Errors
    ///
    /// Os de [`Response::push`], e [`Error::Framing`] para um corpo que só
    /// termina quando a conexão fecha: o enlace não entrega esse fim.
    pub fn push(&mut self, data: &[u8]) -> Result<bool, Error> {
        let done = self.response.push(data)?;
        if !done
            && self.response.status().is_some()
            && self.response.header("content-length").is_none()
            && self.response.header("transfer-encoding").is_none()
        {
            return Err(Error::Framing);
        }
        Ok(done)
    }

    /// Código de estado da resposta, depois de lida a cabeça.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        self.response.status()
    }

    /// A mensagem DNS de uma resposta terminada. `None` se o servidor não
    /// respondeu `200` com `application/dns-message`: a conexão segue boa.
    #[must_use]
    pub fn message(&self) -> Option<&[u8]> {
        let media = self.response.header("content-type")?;
        let essence = media.split(|&b| b == b';').next()?.trim_ascii();
        let ok = self.response.status() == Some(200)
            && essence.eq_ignore_ascii_case(MEDIA_TYPE.as_bytes());
        Some(self.response.body()).filter(|b| ok && !b.is_empty())
    }

    /// O servidor vai fechar a conexão depois desta resposta.
    #[must_use]
    pub fn closes(&self) -> bool {
        self.response.header("connection").is_some_and(|v| {
            v.split(|&b| b == b',')
                .any(|t| t.trim_ascii().eq_ignore_ascii_case(b"close"))
        })
    }

    /// Descarta a resposta e espera a próxima.
    pub fn clear(&mut self) {
        self.response.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(head: &str, body: &[u8]) -> Vec<u8> {
        let mut r =
            format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn reader() -> Reader<Vec<u8>, Vec<u8>> {
        Reader::new(vec![0; MAX_HEAD], vec![0; MAX_ANSWER])
    }

    const OK: &str = "200 OK\r\nContent-Type: application/dns-message";

    #[test]
    fn pedido_e_um_post_com_a_consulta() {
        let mut out = [0u8; 256];
        let n = write_query("dns.example:8443", "/dns-query", b"abc", &mut out).unwrap();
        assert_eq!(
            core::str::from_utf8(&out[..n]).unwrap(),
            "POST /dns-query HTTP/1.1\r\nHost: dns.example:8443\r\nUser-Agent: optimus\r\n\
             Accept: application/dns-message\r\nContent-Type: application/dns-message\r\n\
             Content-Length: 3\r\n\r\nabc"
        );
    }

    #[test]
    fn duas_respostas_na_mesma_conexao_em_pedacos() {
        let mut r = reader();
        for body in [&b"primeira"[..], b"segunda"] {
            let wire = answer(OK, body);
            let done = wire.chunks(3).map(|c| r.push(c).unwrap()).last();
            assert_eq!(done, Some(true));
            assert_eq!(r.message(), Some(body));
            assert!(!r.closes());
            r.clear();
            assert_eq!(r.message(), None);
        }
    }

    #[test]
    fn status_tipo_ou_corpo_errado_nao_entregam_mensagem() {
        for (head, body) in [
            (
                "500 Erro\r\nContent-Type: application/dns-message",
                &b"x"[..],
            ),
            ("200 OK\r\nContent-Type: text/html", b"x"),
            ("200 OK", b"x"),
            (OK, b""),
        ] {
            let mut r = reader();
            assert_eq!(r.push(&answer(head, body)), Ok(true), "{head}");
            assert_eq!(r.message(), None, "{head}");
        }
    }

    #[test]
    fn nota_o_fechamento_e_recusa_sobra_e_resposta_grande() {
        let mut r = reader();
        let head = "200 OK\r\nContent-Type: Application/DNS-Message; x=1\r\nConnection: Close";
        r.push(&answer(head, b"x")).unwrap();
        assert!(r.closes() && r.message() == Some(&b"x"[..]));
        assert_eq!(r.push(b"H"), Err(Error::Trailing));
        let mut r = reader();
        let big = vec![0u8; MAX_ANSWER + 1];
        assert_eq!(r.push(&answer(OK, &big)), Err(Error::BodyTooLarge));
        let mut r = reader();
        let sem_tamanho = b"HTTP/1.0 200 OK\r\nContent-Type: application/dns-message\r\n\r\nx";
        assert_eq!(r.push(sem_tamanho), Err(Error::Framing));
    }
}
