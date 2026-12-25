//! Do texto aos símbolos.

use alloc::string::String;
use alloc::vec::Vec;

use ojson::{Number, Parser as Json, Token as JsonToken};

use crate::ast::Pos;
use crate::{Error, ErrorKind, MAX_PLAN_LEN};

/// Maior nome de variável, campo, ferramenta ou argumento.
const MAX_IDENT: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tok {
    Ident(String),
    Text(String),
    Number(Number),
    /// Pontuação e operadores.
    Sym(&'static str),
    End,
}

/// Os de dois bytes vêm primeiro.
const SYMBOLS: [&str; 17] = [
    "==", "!=", "<=", ">=", "<", ">", "=", "{", "}", "(", ")", "[", "]", ",", ":", ".", "-",
];

/// Controles e marcas de direção, que forjariam texto na tela de
/// confirmação ou esconderiam código (a mesma lista da HUD Spec).
fn forbidden(c: char) -> bool {
    !matches!(c, '\n' | '\r' | '\t')
        && (c.is_control()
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
            ))
}

struct Lexer<'a> {
    rest: &'a str,
    pos: Pos,
}

impl Lexer<'_> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.rest = &self.rest[c.len_utf8()..];
        if c == '\n' {
            self.pos.line += 1;
            self.pos.col = 1;
        } else {
            self.pos.col += 1;
        }
        Some(c)
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let mut s = String::new();
        while let Some(c) = self.peek().filter(|&c| keep(c)) {
            s.push(c);
            self.bump();
        }
        s
    }

    fn skip_blank(&mut self) {
        loop {
            if self.rest.starts_with("//") {
                self.take_while(|c| c != '\n');
            } else if self.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                self.bump();
            } else {
                return;
            }
        }
    }

    fn text(&mut self) -> Option<String> {
        self.bump();
        let mut s = String::new();
        loop {
            match self.bump()? {
                '"' => return Some(s),
                '\\' => s.push(match self.bump()? {
                    c @ ('"' | '\\') => c,
                    'n' => '\n',
                    't' => '\t',
                    _ => return None,
                }),
                '\n' | '\r' | '\t' => return None,
                c => s.push(c),
            }
        }
    }

    fn token(&mut self) -> Result<Tok, ErrorKind> {
        let Some(c) = self.peek() else {
            return Ok(Tok::End);
        };
        if c == '"' {
            return self.text().map(Tok::Text).ok_or(ErrorKind::Token);
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let s = self.take_while(|c| c.is_ascii_alphanumeric() || c == '_');
            if s.len() > MAX_IDENT {
                return Err(ErrorKind::Token);
            }
            return Ok(Tok::Ident(s));
        }
        if c.is_ascii_digit() {
            // O ponto só faz parte do número se vier um dígito depois.
            let mut s = self.take_while(|c| c.is_ascii_digit());
            let mut after = self.rest.chars();
            if after.next() == Some('.') && after.next().is_some_and(|c| c.is_ascii_digit()) {
                self.bump();
                s.push('.');
                s.push_str(&self.take_while(|c| c.is_ascii_digit()));
            }
            return number(&s).map(Tok::Number).ok_or(ErrorKind::Number);
        }
        let sym = SYMBOLS.iter().find(|s| self.rest.starts_with(**s));
        let sym = sym.ok_or(ErrorKind::Token)?;
        for _ in 0..sym.len() {
            self.bump();
        }
        Ok(Tok::Sym(sym))
    }
}

/// O mesmo decimal da HUD Spec (`ojson`), sem expoente.
fn number(s: &str) -> Option<Number> {
    let mut json = Json::new(s.as_bytes()).ok()?;
    let Ok(Some(JsonToken::Num(n))) = json.next_token() else {
        return None;
    };
    // `finish` recusa o que sobrar, como o `07` de `007`.
    json.finish().ok()?;
    // O `ojson` limita os decimais; um inteiro caberia até o fim do `i64`.
    (n.mantissa.unsigned_abs() < 10_u64.pow(18)).then_some(n)
}

/// Confere tamanho, UTF-8 e caracteres e separa os símbolos; o último é
/// [`Tok::End`].
pub(crate) fn lex(source: &[u8]) -> Result<Vec<(Tok, Pos)>, Error> {
    let start = Pos { line: 1, col: 1 };
    let fail = |kind, pos| Err(Error { kind, pos });
    if source.len() > MAX_PLAN_LEN {
        return fail(ErrorKind::TooLarge, start);
    }
    let Ok(text) = core::str::from_utf8(source) else {
        return fail(ErrorKind::Utf8, start);
    };
    let mut lexer = Lexer {
        rest: text,
        pos: start,
    };
    while let Some(c) = lexer.peek() {
        // `\r` só em `\r\n`: sozinho, numa tela, o resto da linha cobriria o começo.
        let lone_cr = c == '\r' && !lexer.rest.starts_with("\r\n");
        if lone_cr || forbidden(c) {
            return fail(ErrorKind::ForbiddenChar, lexer.pos);
        }
        lexer.bump();
    }
    lexer = Lexer {
        rest: text,
        pos: start,
    };
    let mut out = Vec::new();
    loop {
        lexer.skip_blank();
        let pos = lexer.pos;
        let tok = lexer.token().map_err(|kind| Error { kind, pos })?;
        let end = tok == Tok::End;
        out.push((tok, pos));
        if end {
            return Ok(out);
        }
    }
}
