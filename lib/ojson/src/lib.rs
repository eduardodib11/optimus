//! `ojson`: leitor JSON estrito do HUD Spec (ADR 0077, itens 2 e 3; T-717).
//!
//! O texto vem de um modelo que pode ter sido manipulado por injeção de
//! prompt e é dado hostil. O leitor segue a RFC 8259 sem extensões (sem
//! comentário, sem vírgula sobrando, sem BOM) e acrescenta limites:
//!
//! - até [`MAX_LEN`] bytes, em UTF-8 válido;
//! - até [`MAX_DEPTH`] níveis de objeto e vetor;
//! - número sem ponto flutuante ([`Number`]): inteiro de 64 bits ou decimal
//!   de até 18 dígitos, com expoente de módulo até 18;
//! - texto com escapes conferidos (`\u` só em pares substitutos válidos).
//!
//! É um leitor por *tokens* ([`Parser`]): não aloca, não recorre (a pilha de
//! contêineres é um mapa de bits de [`MAX_DEPTH`] posições) e custa tempo
//! linear na entrada. Chave repetida não é conferida aqui: quem lê um objeto
//! de campos fechados sabe quais chaves existem e recusa a repetição (o
//! `ohud` faz isso).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use core::cmp::Ordering;

/// Maior documento aceito, em bytes.
pub const MAX_LEN: usize = 64 * 1024;
/// Maior profundidade de objetos e vetores (o documento é o nível 1).
pub const MAX_DEPTH: usize = 8;
/// Maior número de casas decimais de um [`Number`], e do expoente aceito.
pub const MAX_SCALE: u8 = 18;

/// Por que o documento foi recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Mais de [`MAX_LEN`] bytes.
    TooLarge,
    /// Mais de [`MAX_DEPTH`] níveis.
    TooDeep,
    /// Os bytes não são UTF-8 válido.
    Utf8,
    /// O documento acaba antes de terminar o valor.
    Eof,
    /// Byte que não cabe na gramática naquele ponto.
    Unexpected,
    /// Sobra algo depois do valor do topo.
    Trailing,
    /// Número fora da gramática ou dos limites de [`Number`].
    Number,
    /// Texto com escape inválido, par substituto solto ou byte de controle.
    String,
}

/// Erro de leitura: o motivo e o deslocamento do byte onde ocorreu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    /// Motivo.
    pub kind: Kind,
    /// Deslocamento, em bytes, no documento.
    pub pos: usize,
}

/// Número decimal sem ponto flutuante: `mantissa × 10^-scale`.
///
/// A forma é canônica: sem zeros à direita da parte decimal, então
/// `1.50` e `1.5` são iguais.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Number {
    /// Mantissa com sinal.
    pub mantissa: i64,
    /// Casas decimais, de 0 a [`MAX_SCALE`].
    pub scale: u8,
}

impl Number {
    /// Um inteiro.
    #[must_use]
    pub const fn int(v: i64) -> Self {
        Self {
            mantissa: v,
            scale: 0,
        }
    }

    /// O valor, se for inteiro.
    #[must_use]
    pub const fn to_i64(self) -> Option<i64> {
        if self.scale == 0 {
            Some(self.mantissa)
        } else {
            None
        }
    }

    /// Valor multiplicado por `10^MAX_SCALE`, que sempre cabe em `i128`.
    fn wide(self) -> i128 {
        i128::from(self.mantissa) * 10_i128.pow(u32::from(MAX_SCALE - self.scale))
    }
}

impl PartialOrd for Number {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Number {
    fn cmp(&self, other: &Self) -> Ordering {
        self.wide().cmp(&other.wide())
    }
}

/// Um texto JSON já conferido (aspas, escapes e UTF-8), ainda com os escapes.
#[derive(Clone, Copy, Debug)]
pub struct Str<'a> {
    raw: &'a str,
}

impl<'a> Str<'a> {
    /// O texto entre as aspas, como está no documento.
    #[must_use]
    pub const fn raw(&self) -> &'a str {
        self.raw
    }

    /// Os caracteres, com os escapes resolvidos.
    #[must_use]
    pub const fn chars(&self) -> Chars<'a> {
        Chars { rest: self.raw }
    }

    /// Tamanho em bytes UTF-8 depois de resolver os escapes.
    #[must_use]
    pub fn decoded_len(&self) -> usize {
        self.chars().map(char::len_utf8).sum()
    }

    /// Igualdade com um texto literal, depois de resolver os escapes.
    #[must_use]
    pub fn eq_str(&self, other: &str) -> bool {
        self.chars().eq(other.chars())
    }
}

/// Caracteres de um [`Str`] com os escapes resolvidos.
#[derive(Clone, Debug)]
pub struct Chars<'a> {
    rest: &'a str,
}

impl Iterator for Chars<'_> {
    type Item = char;

    fn next(&mut self) -> Option<char> {
        let c = self.rest.chars().next()?;
        if c != '\\' {
            self.rest = &self.rest[c.len_utf8()..];
            return Some(c);
        }
        // O escape já foi conferido na leitura: depois da barra só há ASCII.
        let b = self.rest.as_bytes();
        let simple = match b.get(1)? {
            b'b' => Some('\u{8}'),
            b'f' => Some('\u{c}'),
            b'n' => Some('\n'),
            b'r' => Some('\r'),
            b't' => Some('\t'),
            e @ (b'"' | b'\\' | b'/') => Some(char::from(*e)),
            _ => None,
        };
        if let Some(c) = simple {
            self.rest = &self.rest[2..];
            return Some(c);
        }
        let hi = hex4(b.get(2..)?)?;
        if (0xD800..0xDC00).contains(&hi) {
            // Par substituto: `\uXXXX` baixo logo depois.
            let lo = hex4(b.get(8..)?)?;
            self.rest = &self.rest[12..];
            let code = 0x10000 + ((u32::from(hi) - 0xD800) << 10) + (u32::from(lo) - 0xDC00);
            return char::from_u32(code);
        }
        self.rest = &self.rest[6..];
        char::from_u32(u32::from(hi))
    }
}

fn hex4(b: &[u8]) -> Option<u16> {
    let h = b.get(..4)?;
    let mut v = 0u16;
    for &d in h {
        v = v << 4 | u16::try_from(char::from(d).to_digit(16)?).ok()?;
    }
    Some(v)
}

/// Um item do documento.
#[derive(Clone, Copy, Debug)]
pub enum Token<'a> {
    /// `{`.
    StartObject,
    /// `}`.
    EndObject,
    /// `[`.
    StartArray,
    /// `]`.
    EndArray,
    /// Nome de campo de um objeto.
    Key(Str<'a>),
    /// Valor texto.
    Str(Str<'a>),
    /// Valor número.
    Num(Number),
    /// `true` ou `false`.
    Bool(bool),
    /// `null`.
    Null,
}

/// O que o leitor espera encontrar a seguir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    /// Um valor (topo, depois de `:` ou de `,` num vetor).
    Value,
    /// Um valor ou `]` (logo depois de `[`).
    ValueOrEnd,
    /// Uma chave ou `}` (logo depois de `{`).
    KeyOrEnd,
    /// Uma chave (depois de `,` num objeto).
    Key,
    /// `:` depois da chave.
    Colon,
    /// `,` ou o fecho do contêiner (depois de um valor).
    CommaOrEnd,
    /// O valor do topo terminou.
    Done,
}

/// Leitor por tokens.
#[derive(Clone, Debug)]
pub struct Parser<'a> {
    src: &'a [u8],
    text: &'a str,
    pos: usize,
    depth: u8,
    /// Bit `n` ligado: o contêiner do nível `n + 1` é um objeto.
    objects: u8,
    expect: Expect,
}

impl<'a> Parser<'a> {
    /// Abre um documento: confere o tamanho e o UTF-8 de uma vez.
    ///
    /// # Errors
    /// [`Kind::TooLarge`] ou [`Kind::Utf8`].
    pub fn new(src: &'a [u8]) -> Result<Self, Error> {
        if src.len() > MAX_LEN {
            return Err(Error {
                kind: Kind::TooLarge,
                pos: MAX_LEN,
            });
        }
        let text = core::str::from_utf8(src).map_err(|e| Error {
            kind: Kind::Utf8,
            pos: e.valid_up_to(),
        })?;
        Ok(Self {
            src,
            text,
            pos: 0,
            depth: 0,
            objects: 0,
            expect: Expect::Value,
        })
    }

    /// Deslocamento do próximo byte a ler.
    #[must_use]
    pub const fn pos(&self) -> usize {
        self.pos
    }

    /// Nível de contêiner em que o leitor está (0 fora de tudo).
    #[must_use]
    pub const fn depth(&self) -> usize {
        self.depth as usize
    }

    fn err<T>(&self, kind: Kind) -> Result<T, Error> {
        Err(Error {
            kind,
            pos: self.pos,
        })
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.src.get(self.pos) {
            self.pos += 1;
        }
    }

    fn in_object(&self) -> bool {
        self.depth > 0 && self.objects >> (self.depth - 1) & 1 == 1
    }

    /// Depois de um valor completo.
    fn after_value(&mut self) {
        self.expect = if self.depth == 0 {
            Expect::Done
        } else {
            Expect::CommaOrEnd
        };
    }

    fn open(&mut self, object: bool) -> Result<(), Error> {
        if usize::from(self.depth) == MAX_DEPTH {
            return self.err(Kind::TooDeep);
        }
        self.pos += 1;
        self.depth += 1;
        if object {
            self.objects |= 1 << (self.depth - 1);
        } else {
            self.objects &= !(1 << (self.depth - 1));
        }
        self.expect = if object {
            Expect::KeyOrEnd
        } else {
            Expect::ValueOrEnd
        };
        Ok(())
    }

    fn close(&mut self) {
        self.pos += 1;
        self.depth -= 1;
        self.after_value();
    }

    /// O próximo token, ou `None` quando o valor do topo acabou (e depois
    /// dele só havia espaço).
    ///
    /// # Errors
    /// Qualquer violação da gramática ou dos limites; depois de um erro o
    /// leitor não deve mais ser usado.
    pub fn next_token(&mut self) -> Result<Option<Token<'a>>, Error> {
        self.skip_ws();
        let Some(&b) = self.src.get(self.pos) else {
            return if self.expect == Expect::Done {
                Ok(None)
            } else {
                self.err(Kind::Eof)
            };
        };
        match self.expect {
            Expect::Done => self.err(Kind::Trailing),
            Expect::Colon => {
                if b != b':' {
                    return self.err(Kind::Unexpected);
                }
                self.pos += 1;
                self.expect = Expect::Value;
                self.next_token()
            }
            Expect::CommaOrEnd => match b {
                b',' => {
                    self.pos += 1;
                    self.expect = if self.in_object() {
                        Expect::Key
                    } else {
                        Expect::Value
                    };
                    self.next_token()
                }
                b'}' if self.in_object() => {
                    self.close();
                    Ok(Some(Token::EndObject))
                }
                b']' if !self.in_object() => {
                    self.close();
                    Ok(Some(Token::EndArray))
                }
                _ => self.err(Kind::Unexpected),
            },
            Expect::KeyOrEnd | Expect::Key => {
                if b == b'}' && self.expect == Expect::KeyOrEnd {
                    self.close();
                    return Ok(Some(Token::EndObject));
                }
                if b != b'"' {
                    return self.err(Kind::Unexpected);
                }
                let s = self.string()?;
                self.expect = Expect::Colon;
                Ok(Some(Token::Key(s)))
            }
            Expect::Value | Expect::ValueOrEnd => {
                if b == b']' && self.expect == Expect::ValueOrEnd {
                    self.close();
                    return Ok(Some(Token::EndArray));
                }
                self.value(b).map(Some)
            }
        }
    }

    fn value(&mut self, b: u8) -> Result<Token<'a>, Error> {
        let token = match b {
            b'{' => {
                self.open(true)?;
                return Ok(Token::StartObject);
            }
            b'[' => {
                self.open(false)?;
                return Ok(Token::StartArray);
            }
            b'"' => Token::Str(self.string()?),
            b'-' | b'0'..=b'9' => Token::Num(self.number()?),
            b't' => self.literal(b"true", Token::Bool(true))?,
            b'f' => self.literal(b"false", Token::Bool(false))?,
            b'n' => self.literal(b"null", Token::Null)?,
            _ => return self.err(Kind::Unexpected),
        };
        self.after_value();
        Ok(token)
    }

    fn literal(&mut self, word: &[u8], token: Token<'a>) -> Result<Token<'a>, Error> {
        if self.src[self.pos..].starts_with(word) {
            self.pos += word.len();
            Ok(token)
        } else {
            self.err(Kind::Unexpected)
        }
    }

    /// Lê um texto a partir da aspa de abertura e confere os escapes.
    fn string(&mut self) -> Result<Str<'a>, Error> {
        self.pos += 1;
        let start = self.pos;
        loop {
            let Some(&b) = self.src.get(self.pos) else {
                return self.err(Kind::Eof);
            };
            match b {
                b'"' => break,
                0..=0x1F => return self.err(Kind::String),
                b'\\' => self.escape()?,
                _ => self.pos += 1,
            }
        }
        // `start` e `pos` caem em fronteiras de caractere: delimitam-se por
        // bytes ASCII.
        let raw = &self.text[start..self.pos];
        self.pos += 1;
        Ok(Str { raw })
    }

    fn escape(&mut self) -> Result<(), Error> {
        match self.src.get(self.pos + 1) {
            Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => {
                self.pos += 2;
                Ok(())
            }
            Some(b'u') => {
                let hi = hex4(self.src.get(self.pos + 2..).unwrap_or_default());
                let Some(hi) = hi else {
                    return self.err(Kind::String);
                };
                self.pos += 6;
                match hi {
                    0xDC00..=0xDFFF => self.err(Kind::String),
                    0xD800..=0xDBFF => {
                        let rest = self.src.get(self.pos..).unwrap_or_default();
                        let lo = rest
                            .strip_prefix(b"\\u")
                            .and_then(hex4)
                            .filter(|lo| (0xDC00..0xE000).contains(lo));
                        if lo.is_none() {
                            return self.err(Kind::String);
                        }
                        self.pos += 6;
                        Ok(())
                    }
                    _ => Ok(()),
                }
            }
            _ => self.err(Kind::String),
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while self.src.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        self.pos - start
    }

    /// Número da RFC 8259 reduzido a [`Number`].
    fn number(&mut self) -> Result<Number, Error> {
        let negative = self.src[self.pos] == b'-';
        if negative {
            self.pos += 1;
        }
        let int_start = self.pos;
        if self.src.get(self.pos) == Some(&b'0') {
            self.pos += 1;
        } else if self.digits() == 0 {
            return self.err(Kind::Number);
        }
        let int_end = self.pos;
        let mut frac = &self.src[0..0];
        if self.src.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let f = self.pos;
            if self.digits() == 0 {
                return self.err(Kind::Number);
            }
            frac = &self.src[f..self.pos];
        }
        let mut exp: i32 = 0;
        let has_exp = matches!(self.src.get(self.pos), Some(b'e' | b'E'));
        if has_exp {
            self.pos += 1;
            let neg = match self.src.get(self.pos) {
                Some(b'-') => {
                    self.pos += 1;
                    true
                }
                Some(b'+') => {
                    self.pos += 1;
                    false
                }
                _ => false,
            };
            let e = self.pos;
            if self.digits() == 0 || self.pos - e > 2 {
                return self.err(Kind::Number);
            }
            for &d in &self.src[e..self.pos] {
                exp = exp * 10 + i32::from(d - b'0');
            }
            if exp > i32::from(MAX_SCALE) {
                return self.err(Kind::Number);
            }
            if neg {
                exp = -exp;
            }
        }
        // `-` isolado ou `01` nunca chegam aqui: a gramática acima os barra.
        let int_digits = &self.src[int_start..int_end];
        let bad = |p: &Self| p.err(Kind::Number);
        let mut mantissa: i128 = 0;
        for &d in int_digits.iter().chain(frac) {
            mantissa = mantissa * 10 + i128::from(d - b'0');
            if mantissa > i128::from(u64::MAX) {
                return bad(self);
            }
        }
        let mut scale = i32::try_from(frac.len()).unwrap_or(i32::MAX) - exp;
        while scale < 0 {
            mantissa *= 10;
            scale += 1;
            if mantissa > i128::from(i64::MAX) {
                return bad(self);
            }
        }
        while scale > 0 && mantissa % 10 == 0 {
            mantissa /= 10;
            scale -= 1;
        }
        // Decimal: no máximo 18 dígitos (a mantissa canônica, sem zeros à direita).
        if scale > 0 && mantissa >= 10_i128.pow(u32::from(MAX_SCALE)) {
            return bad(self);
        }
        let signed = if negative { -mantissa } else { mantissa };
        let (Ok(mantissa), Ok(scale)) = (i64::try_from(signed), u8::try_from(scale)) else {
            return bad(self);
        };
        if scale > MAX_SCALE {
            return bad(self);
        }
        Ok(Number { mantissa, scale })
    }

    /// Pula o valor que vem a seguir, com seus filhos.
    ///
    /// # Errors
    /// Como [`Parser::next_token`].
    pub fn skip_value(&mut self) -> Result<(), Error> {
        let base = self.depth;
        loop {
            if self.next_token()?.is_none() {
                return self.err(Kind::Eof);
            }
            if self.depth == base {
                return Ok(());
            }
        }
    }

    /// Confere que o documento acabou, sem sobras.
    ///
    /// # Errors
    /// [`Kind::Trailing`] ou [`Kind::Eof`].
    pub fn finish(&mut self) -> Result<(), Error> {
        match self.next_token()? {
            None => Ok(()),
            Some(_) => self.err(Kind::Trailing),
        }
    }
}

#[cfg(test)]
mod tests;
