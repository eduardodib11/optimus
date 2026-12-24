//! Leitura tipada sobre o [`ojson::Parser`]: cada função confere o tipo JSON
//! e as regras de conteúdo do campo e devolve o valor já dono dos dados.

use alloc::string::String;
use alloc::vec::Vec;
use ojson::{Kind, Number, Parser, Str, Token};

use crate::{Error, MAX_SOURCES};

/// Leitor de um documento: o [`Parser`] e os nomes de token já citados.
pub struct Reader<'a> {
    pub p: Parser<'a>,
    pub sources: Vec<String>,
}

/// Maior nome de campo conhecido, em bytes; chave maior é desconhecida.
pub const KEY_BUF: usize = 24;

/// O nome de uma chave como `&str`, ou `""` se for longa demais para ser
/// campo do esquema (e portanto desconhecida).
pub fn key_name<'b>(k: Str<'_>, buf: &'b mut [u8; KEY_BUF]) -> &'b str {
    let mut n = 0;
    for c in k.chars() {
        let len = c.len_utf8();
        if n + len > KEY_BUF {
            return "";
        }
        c.encode_utf8(&mut buf[n..]);
        n += len;
    }
    // Só `char`s foram codificados, então é UTF-8 válido.
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

/// Caracteres que nenhum texto da spec pode ter: controles (menos `\n` e
/// `\t` onde o campo é de várias linhas), separadores de linha e controles
/// de direção, que servem para forjar texto na tela.
pub(crate) fn forbidden(c: char, multiline: bool) -> bool {
    if multiline && (c == '\n' || c == '\t') {
        return false;
    }
    c.is_control()
        || matches!(
            c,
            '\u{61c}'
                | '\u{200e}'
                | '\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
        )
}

impl<'a> Reader<'a> {
    pub fn new(input: &'a [u8]) -> Result<Self, Error> {
        Ok(Self {
            p: Parser::new(input)?,
            sources: Vec::new(),
        })
    }

    /// O próximo token; o fim do documento no meio de um valor é erro.
    pub fn tok(&mut self) -> Result<Token<'a>, Error> {
        match self.p.next_token()? {
            Some(t) => Ok(t),
            None => Err(Error::Json(ojson::Error {
                kind: Kind::Eof,
                pos: self.p.pos(),
            })),
        }
    }

    /// Abre um objeto.
    pub fn start_object(&mut self, what: &'static str) -> Result<(), Error> {
        match self.tok()? {
            Token::StartObject => Ok(()),
            _ => Err(Error::WrongType(what)),
        }
    }

    /// Abre um vetor.
    pub fn start_array(&mut self, what: &'static str) -> Result<(), Error> {
        match self.tok()? {
            Token::StartArray => Ok(()),
            _ => Err(Error::WrongType(what)),
        }
    }

    /// A próxima chave do objeto aberto, ou `None` no fecho.
    pub fn key(&mut self) -> Result<Option<Str<'a>>, Error> {
        match self.tok()? {
            Token::Key(k) => Ok(Some(k)),
            Token::EndObject => Ok(None),
            _ => Err(Error::WrongType("objeto")),
        }
    }

    /// O próximo elemento do vetor aberto, ou `None` no fecho.
    pub fn elem(&mut self) -> Result<Option<Token<'a>>, Error> {
        match self.tok()? {
            Token::EndArray => Ok(None),
            t => Ok(Some(t)),
        }
    }

    /// Texto de um token, conferido: até `max` bytes, sem caractere proibido.
    pub fn text_of(
        t: Token<'a>,
        what: &'static str,
        max: usize,
        multiline: bool,
    ) -> Result<String, Error> {
        let Token::Str(s) = t else {
            return Err(Error::WrongType(what));
        };
        let mut out = String::with_capacity(s.raw().len().min(max));
        for c in s.chars() {
            if forbidden(c, multiline) {
                return Err(Error::Invalid(what));
            }
            if out.len() + c.len_utf8() > max {
                return Err(Error::Limit(what));
            }
            out.push(c);
        }
        Ok(out)
    }

    /// O valor do campo como texto de uma linha.
    pub fn text(&mut self, what: &'static str, max: usize) -> Result<String, Error> {
        let t = self.tok()?;
        Self::text_of(t, what, max, false)
    }

    /// O valor do campo como texto de várias linhas.
    pub fn block(&mut self, what: &'static str, max: usize) -> Result<String, Error> {
        let t = self.tok()?;
        Self::text_of(t, what, max, true)
    }

    /// Texto que não pode ficar vazio.
    pub fn name(&mut self, what: &'static str, max: usize) -> Result<String, Error> {
        let s = self.text(what, max)?;
        if s.is_empty() {
            return Err(Error::Invalid(what));
        }
        Ok(s)
    }

    /// Número de um token.
    pub fn number_of(t: Token<'a>, what: &'static str) -> Result<Number, Error> {
        match t {
            Token::Num(n) => Ok(n),
            _ => Err(Error::WrongType(what)),
        }
    }

    /// O valor do campo como número.
    pub fn number(&mut self, what: &'static str) -> Result<Number, Error> {
        let t = self.tok()?;
        Self::number_of(t, what)
    }

    /// Inteiro dentro de `lo..=hi`.
    pub fn int(&mut self, what: &'static str, lo: i64, hi: i64) -> Result<i64, Error> {
        let n = self.number(what)?;
        match n.to_i64() {
            Some(v) if (lo..=hi).contains(&v) => Ok(v),
            Some(_) => Err(Error::Limit(what)),
            None => Err(Error::WrongType(what)),
        }
    }

    /// O valor do campo como booleano.
    pub fn boolean(&mut self, what: &'static str) -> Result<bool, Error> {
        match self.tok()? {
            Token::Bool(b) => Ok(b),
            _ => Err(Error::WrongType(what)),
        }
    }

    /// Valor enumerado: o texto tem de estar na tabela.
    pub fn pick<T: Copy>(&mut self, what: &'static str, table: &[(&str, T)]) -> Result<T, Error> {
        let Token::Str(s) = self.tok()? else {
            return Err(Error::WrongType(what));
        };
        table
            .iter()
            .find(|(name, _)| s.eq_str(name))
            .map(|&(_, v)| v)
            .ok_or(Error::UnknownValue(what))
    }

    /// Nome de token de leitura (`[a-z][a-z0-9_]{0,15}`), registrado entre os
    /// citados pela spec.
    pub fn source(&mut self) -> Result<String, Error> {
        let name = self.text("fonte", 16)?;
        let ok = name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !ok {
            return Err(Error::Invalid("fonte"));
        }
        if !self.sources.contains(&name) {
            if self.sources.len() == MAX_SOURCES {
                return Err(Error::Limit("fontes"));
            }
            self.sources.push(name.clone());
        }
        Ok(name)
    }

    /// Identificador de spec ou de painel (`[A-Za-z0-9._-]{1,64}`).
    pub fn id(&mut self) -> Result<String, Error> {
        let id = self.name("id", crate::MAX_ID)?;
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        {
            return Err(Error::Invalid("id"));
        }
        Ok(id)
    }
}
