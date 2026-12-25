//! DNS sobre TLS (RFC 7858), o lado do cliente (T-656; ADR 0073).
//!
//! A biblioteca não faz E/S: monta a consulta `A` com o prefixo de 2 bytes de
//! tamanho, junta os bytes que voltam pelo anel do `tlsd` até haver uma
//! mensagem inteira e a confere com [`onet::dns::parse_response`], que trata
//! a resposta como entrada hostil (ID, pergunta e cadeia de `CNAME`). Quem
//! chama abre a conexão com o `tlsd` (porta 853, `pin` do servidor de DNS),
//! manda [`Query::request`] e alimenta o [`Reader`] com os dados que chegam.
//!
//! Uma conexão serve várias consultas em sequência: [`Reader::clear`] prepara
//! a próxima.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use onet::dns::{self, MAX_NAME, Name, ParseError, Reply};

/// Maior mensagem DNS aceita (sem o prefixo) por quem só pede `A`: o `tlsd`
/// entrega os dados em pedaços de até 4 KiB e a resposta cabe folgada em
/// 1 KiB. Quem pede a cadeia do DNSSEC usa um [`Reader`] maior.
pub const MAX_MSG: usize = 1024;

/// Uma consulta `A` pronta para a conexão.
#[derive(Clone, Copy, Debug)]
pub struct Query {
    id: u16,
    name: Name,
    wire: [u8; 2 + MAX_NAME + 32],
    len: usize,
}

impl Query {
    /// Consulta `A` de `name` com o `id` dado (sorteado por quem chama, do
    /// `keyd`). `None` se o nome não for um nome DNS aceito.
    #[must_use]
    pub fn new(id: u16, name: &str) -> Option<Self> {
        let name = Name::new(name.as_bytes())?;
        let mut wire = [0u8; 2 + MAX_NAME + 32];
        let n = dns::build_query(id, &name, &mut wire[2..])?;
        wire[..2].copy_from_slice(&u16::try_from(n).ok()?.to_be_bytes());
        Some(Self {
            id,
            name,
            wire,
            len: 2 + n,
        })
    }

    /// Os bytes a enviar: tamanho de 2 bytes e a consulta.
    #[must_use]
    pub fn request(&self) -> &[u8] {
        &self.wire[..self.len]
    }

    /// O ID da consulta.
    #[must_use]
    pub const fn id(&self) -> u16 {
        self.id
    }

    /// Confere `msg` (sem o prefixo) como resposta a esta consulta.
    ///
    /// # Errors
    ///
    /// [`ParseError`]; `WrongId` e `QuestionMismatch` são respostas falsas ou
    /// de outra consulta: quem chama as descarta e segue esperando.
    pub fn check(&self, msg: &[u8]) -> Result<Reply, ParseError> {
        dns::parse_response(msg, self.id, &self.name)
    }
}

/// Por que o fluxo não serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// O tamanho declarado é zero ou passa de [`MAX_MSG`].
    BadLength,
}

/// O leitor de quem só pede `A`.
pub type Reader = FrameReader<{ 2 + MAX_MSG }>;

/// Junta os bytes de uma mensagem com prefixo de tamanho. `N` é o tamanho do
/// buffer, o prefixo incluído.
#[derive(Debug)]
pub struct FrameReader<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Default for FrameReader<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> FrameReader<N> {
    /// Leitor vazio.
    #[must_use]
    pub const fn new() -> Self {
        const { assert!(N > 2, "o buffer precisa passar do prefixo") };
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    /// Declarado no prefixo, se já chegou.
    fn declared(&self) -> Option<usize> {
        (self.len >= 2).then(|| usize::from(u16::from_be_bytes([self.buf[0], self.buf[1]])))
    }

    /// Consome de `data` o que falta para completar a mensagem e devolve
    /// quantos bytes usou; o resto (outra mensagem) volta a quem chama.
    ///
    /// # Errors
    ///
    /// [`FrameError::BadLength`] se o prefixo for zero ou grande demais para
    /// o buffer.
    pub fn feed(&mut self, data: &[u8]) -> Result<usize, FrameError> {
        let mut used = 0;
        while used < data.len() {
            let want = match self.declared() {
                None => 2 - self.len,
                Some(n) if n == 0 || n > N - 2 => return Err(FrameError::BadLength),
                Some(n) => 2 + n - self.len,
            };
            if want == 0 {
                break;
            }
            let take = want.min(data.len() - used);
            self.buf[self.len..self.len + take].copy_from_slice(&data[used..used + take]);
            self.len += take;
            used += take;
            if let Some(n) = self.declared()
                && (n == 0 || n > N - 2)
            {
                return Err(FrameError::BadLength);
            }
        }
        Ok(used)
    }

    /// A mensagem inteira (sem o prefixo), se já chegou.
    #[must_use]
    pub fn message(&self) -> Option<&[u8]> {
        let n = self.declared()?;
        (self.len == 2 + n && n != 0).then(|| &self.buf[2..2 + n])
    }

    /// Descarta a mensagem e espera a próxima.
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

#[cfg(test)]
mod tests;
