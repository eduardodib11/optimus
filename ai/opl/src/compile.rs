//! Do texto para o binário de [`crate::policy`]. Descida recursiva, com a
//! recursão limitada por [`MAX_NESTING`]. Não usa heap: o `policyd` compila as
//! regras do usuário dentro de um buffer dele (T-883), e os textos ficam no
//! fonte até serem escritos. [`compile`] é a forma com `Vec`, para o build.

use alloc::vec::Vec;

use crate::policy::{Cmp, MAGIC, op};
use crate::{
    Labels, MAX_BINARY, MAX_ITEMS, MAX_NESTING, MAX_RULES, MAX_SOURCE, MAX_STRING, Number, Window,
    forbidden,
};

/// Onde e por que o texto foi recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompileError {
    /// Linha, a partir de 1.
    pub line: u32,
    /// Motivo.
    pub reason: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
enum Token<'s> {
    Word(&'s str),
    /// O que está entre as aspas, ainda com os escapes. Só existe uma forma de
    /// escrever cada texto, então comparar o cru compara o texto.
    Text(&'s str),
    Number(Number),
    Sym(&'static str),
    End,
}

/// Símbolos, os de dois caracteres primeiro.
const SYMBOLS: [&str; 15] = [
    "==", "!=", "<=", ">=", "<", ">", "{", "}", "(", ")", "[", "]", ",", ":", ".",
];

/// Nomes das classes, na ordem de [`crate::Risk`].
const RISKS: [&str; 5] = ["R0", "R1", "R2", "R3", "R4"];

/// Palavras que não podem ser nome de argumento sem `arg("…")`.
const RESERVED: [&str; 13] = [
    "rule", "when", "then", "and", "or", "not", "in", "tool", "arg", "taint", "rate", "true",
    "false",
];

/// O binário sendo escrito. Um byte que não cabe marca `full`, conferido no
/// fim de cada regra.
struct Out<'b> {
    buf: &'b mut [u8],
    len: usize,
    full: bool,
}

impl Out<'_> {
    fn push(&mut self, byte: u8) {
        match self.buf.get_mut(self.len) {
            Some(slot) => {
                *slot = byte;
                self.len += 1;
            }
            None => self.full = true,
        }
    }

    fn extend(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.push(b);
        }
    }

    fn set(&mut self, at: usize, byte: u8) {
        if let Some(slot) = self.buf.get_mut(at) {
            *slot = byte;
        }
    }

    /// Tamanho e bytes de um texto, sem os escapes. Todo texto que chega aqui
    /// passou por [`MAX_STRING`] no léxico.
    fn text(&mut self, raw: &str) {
        let at = self.len;
        self.push(0);
        let mut n = 0u8;
        let mut escaped = false;
        for &b in raw.as_bytes() {
            if b == b'\\' && !escaped {
                escaped = true;
                continue;
            }
            escaped = false;
            self.push(b);
            n = n.saturating_add(1);
        }
        self.set(at, n);
    }

    fn number(&mut self, n: Number) {
        self.extend(&n.mantissa.to_le_bytes());
        self.push(n.scale);
    }
}

/// Os itens de `show`.
struct Show<'s> {
    names: [&'s str; MAX_ITEMS],
    len: usize,
}

struct Parser<'s, 'b> {
    rest: &'s str,
    line: u32,
    token: Token<'s>,
    out: Out<'b>,
    nesting: usize,
}

type Parsed<T = ()> = Result<T, CompileError>;

fn is_name(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl<'s> Parser<'s, '_> {
    fn fail<T>(&self, reason: &'static str) -> Parsed<T> {
        Err(CompileError {
            line: self.line,
            reason,
        })
    }

    /// Lê o próximo token e devolve o atual.
    fn advance(&mut self) -> Parsed<Token<'s>> {
        loop {
            let trimmed = self.rest.trim_start_matches([' ', '\t', '\r', '\n']);
            let skipped = &self.rest[..self.rest.len() - trimmed.len()];
            self.line += skipped.bytes().map(|b| u32::from(b == b'\n')).sum::<u32>();
            self.rest = trimmed;
            let Some(comment) = trimmed.strip_prefix("//") else {
                break;
            };
            self.rest = &comment[comment.find('\n').unwrap_or(comment.len())..];
        }
        let next = self.lex()?;
        Ok(core::mem::replace(&mut self.token, next))
    }

    fn lex(&mut self) -> Parsed<Token<'s>> {
        let s = self.rest;
        let Some(first) = s.chars().next() else {
            return Ok(Token::End);
        };
        if first == '"' {
            return self.string();
        }
        if let Some(sym) = SYMBOLS.iter().find(|&&y| s.starts_with(y)) {
            self.rest = &s[sym.len()..];
            return Ok(Token::Sym(sym));
        }
        if first.is_ascii_alphabetic() || first == '_' {
            let end = s
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(s.len());
            self.rest = &s[end..];
            return Ok(Token::Word(&s[..end]));
        }
        if first.is_ascii_digit() || first == '-' {
            return self.number();
        }
        self.fail("caractere inesperado")
    }

    fn string(&mut self) -> Parsed<Token<'s>> {
        let body = &self.rest[1..];
        let mut len = 0;
        let mut chars = body.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &body[i + 1..];
                    return Ok(Token::Text(&body[..i]));
                }
                '\\' => match chars.next() {
                    Some((_, '"' | '\\')) => len += 1,
                    _ => return self.fail("escape que não é \\\" nem \\\\"),
                },
                c if forbidden(c) => return self.fail("caractere de controle no texto"),
                c => len += c.len_utf8(),
            }
            if len > MAX_STRING {
                return self.fail("texto longo demais");
            }
        }
        self.fail("texto sem fim")
    }

    /// `-?dígitos(.dígitos)?`, até 18 dígitos.
    fn number(&mut self) -> Parsed<Token<'s>> {
        let s = self.rest;
        let negative = s.starts_with('-');
        let mut digits = 0;
        let mut point = None;
        let mut mantissa = 0i64;
        let mut end = usize::from(negative);
        for c in s[end..].chars() {
            if let Some(d) = c.to_digit(10) {
                digits += 1;
                if digits > 18 {
                    return self.fail("número com mais de 18 dígitos");
                }
                mantissa = mantissa * 10 + i64::from(d);
            } else if c == '.' && point.is_none() && digits > 0 {
                point = Some(digits);
            } else {
                break;
            }
            end += 1;
        }
        if digits == 0 || point == Some(digits) {
            return self.fail("número incompleto");
        }
        self.rest = &s[end..];
        Ok(Token::Number(Number {
            mantissa: if negative { -mantissa } else { mantissa },
            scale: point.map_or(0, |p| digits - p),
        }))
    }

    fn eat(&mut self, want: &Token<'_>) -> Parsed<bool> {
        let found = &self.token == want;
        if found {
            self.advance()?;
        }
        Ok(found)
    }

    fn sym(&mut self, sym: &'static str) -> Parsed<bool> {
        self.eat(&Token::Sym(sym))
    }

    fn word(&mut self, word: &str) -> Parsed<bool> {
        self.eat(&Token::Word(word))
    }

    fn expect(&mut self, sym: &'static str) -> Parsed {
        if self.sym(sym)? {
            Ok(())
        } else {
            self.fail("falta um símbolo")
        }
    }

    fn keyword(&mut self, word: &str) -> Parsed {
        if self.word(word)? {
            Ok(())
        } else {
            self.fail("falta uma palavra da linguagem")
        }
    }

    fn any_word(&mut self) -> Parsed<&'s str> {
        match self.advance()? {
            Token::Word(w) => Ok(w),
            _ => self.fail("falta um nome"),
        }
    }

    fn text(&mut self) -> Parsed<&'s str> {
        match self.advance()? {
            Token::Text(t) => Ok(t),
            _ => self.fail("falta um texto entre aspas"),
        }
    }

    fn cmp(&mut self) -> Parsed<(Cmp, bool)> {
        Ok(match self.advance()? {
            Token::Sym("==") => (Cmp::Eq, false),
            Token::Sym("!=") => (Cmp::Eq, true),
            Token::Sym("<") => (Cmp::Lt, false),
            Token::Sym("<=") => (Cmp::Le, false),
            Token::Sym(">") => (Cmp::Gt, false),
            Token::Sym(">=") => (Cmp::Ge, false),
            _ => return self.fail("falta uma comparação"),
        })
    }

    /// O `]` ou o `,` depois do item número `count`: `false` no fim.
    fn more(&mut self, count: usize) -> Parsed<bool> {
        if count > MAX_ITEMS {
            return self.fail("lista longa demais");
        }
        if self.sym(",")? {
            return Ok(true);
        }
        self.expect("]")?;
        Ok(false)
    }

    /// `[ a, b ]` de `show`: nomes de argumentos.
    fn show_items(&mut self) -> Parsed<Show<'s>> {
        self.expect("[")?;
        let mut show = Show {
            names: [""; MAX_ITEMS],
            len: 0,
        };
        loop {
            let name = self.any_word()?;
            if !is_name(name) {
                return self.fail("nome de argumento inválido");
            }
            if let Some(slot) = show.names.get_mut(show.len) {
                *slot = name;
            }
            show.len += 1;
            if !self.more(show.len)? {
                return Ok(show);
            }
        }
    }

    /// `user.nome` ou uma lista literal.
    fn set(&mut self) -> Parsed {
        if self.word("user")? {
            self.expect(".")?;
            let name = self.any_word()?;
            if !is_name(name) {
                return self.fail("nome de lista inválido");
            }
            self.out.push(0);
            self.out.text(name);
            return Ok(());
        }
        self.expect("[")?;
        self.out.push(1);
        let at = self.out.len;
        self.out.push(0);
        let mut count = 0;
        loop {
            let item = self.text()?;
            self.out.text(item);
            count += 1;
            if !self.more(count)? {
                self.out.set(at, u8::try_from(count).unwrap_or(u8::MAX));
                return Ok(());
            }
        }
    }

    fn label(&self, word: &str) -> Parsed<u8> {
        match (0..).zip(Labels::NAMES).find(|(_, (n, _))| *n == word) {
            Some((i, _)) => Ok(i),
            None => self.fail("etiqueta desconhecida"),
        }
    }

    fn emit_label(&mut self, arg: Option<&str>, label: u8, negate: bool) {
        self.out.push(op::LABEL);
        self.out.push(u8::from(arg.is_some()));
        if let Some(a) = arg {
            self.out.text(a);
        }
        self.out.push(label);
        self.negate(negate);
    }

    fn negate(&mut self, yes: bool) {
        if yes {
            self.out.push(op::NOT);
        }
    }

    /// Nome de argumento: `nome` (já lido) ou `arg("nome")`.
    fn arg_name(&mut self, word: &'s str) -> Parsed<&'s str> {
        let name = if word == "arg" {
            self.expect("(")?;
            let name = self.text()?;
            self.expect(")")?;
            name
        } else if RESERVED.contains(&word) {
            return self.fail("palavra reservada no lugar de um argumento");
        } else {
            word
        };
        if is_name(name) {
            Ok(name)
        } else {
            self.fail("nome de argumento inválido")
        }
    }

    /// `taint == X` e `x.taint != X`, com o `taint` já lido.
    fn taint_is(&mut self, arg: Option<&str>) -> Parsed {
        let (cmp, negated) = self.cmp()?;
        if cmp != Cmp::Eq {
            return self.fail("etiquetas só aceitam == e !=");
        }
        let word = self.any_word()?;
        let label = self.label(word)?;
        self.emit_label(arg, label, negated);
        Ok(())
    }

    fn tool_atom(&mut self) -> Parsed {
        if self.sym(".")? {
            self.keyword("risk")?;
            let (cmp, negated) = self.cmp()?;
            let word = self.any_word()?;
            let Some((risk, _)) = (0..).zip(RISKS).find(|(_, r)| *r == word) else {
                return self.fail("classe de risco desconhecida");
            };
            self.out.extend(&[op::RISK, cmp as u8, risk]);
            self.negate(negated);
            return Ok(());
        }
        let negated = self.word("not")?;
        if negated || self.token == Token::Word("in") {
            self.keyword("in")?;
            self.out.push(op::TOOL_IN);
            self.set()?;
            self.negate(negated);
            return Ok(());
        }
        let (cmp, negated) = self.cmp()?;
        if cmp != Cmp::Eq {
            return self.fail("tool só aceita ==, != e in");
        }
        let name = self.text()?;
        self.out.push(op::TOOL_EQ);
        self.out.text(name);
        self.negate(negated);
        Ok(())
    }

    fn rate_atom(&mut self) -> Parsed {
        self.expect("(")?;
        let word = self.any_word()?;
        let Some((window, _)) = (0..).zip(Window::NAMES).find(|(_, (n, _))| *n == word) else {
            return self.fail("janela que não é minute, hour nem day");
        };
        self.expect(")")?;
        let (cmp, negated) = self.cmp()?;
        let count = match self.advance()? {
            Token::Number(n) if n.scale == 0 => u32::try_from(n.mantissa).ok(),
            _ => None,
        };
        let Some(count) = count else {
            return self.fail("a taxa compara com um inteiro não negativo");
        };
        self.out.extend(&[op::RATE, window, cmp as u8]);
        self.out.extend(&count.to_le_bytes());
        self.negate(negated);
        Ok(())
    }

    /// Operação sobre um argumento, depois do nome.
    fn field_atom(&mut self, name: &str) -> Parsed {
        let mut domain = false;
        if self.sym(".")? {
            if self.word("taint")? {
                return self.taint_is(Some(name));
            }
            self.keyword("domain")?;
            domain = true;
        }
        let start = self.out.len;
        self.out.push(0);
        self.out.text(name);
        self.out.push(u8::from(domain));
        let negated = self.word("not")?;
        if negated || self.token == Token::Word("in") {
            self.keyword("in")?;
            self.out.set(start, op::IN);
            self.set()?;
            self.negate(negated);
            return Ok(());
        }
        let (cmp, negated) = self.cmp()?;
        let value = self.advance()?;
        if cmp != Cmp::Eq {
            let Token::Number(n) = value else {
                return self.fail("<, <=, > e >= comparam com um número");
            };
            self.out.set(start, op::ORD);
            self.out.push(cmp as u8);
            self.out.number(n);
            return Ok(());
        }
        self.out.set(start, op::EQ);
        match value {
            Token::Text(t) => {
                self.out.push(0);
                self.out.text(t);
            }
            Token::Number(n) => {
                self.out.push(1);
                self.out.number(n);
            }
            Token::Word(w @ ("true" | "false")) => {
                self.out.extend(&[2, u8::from(w == "true")]);
            }
            _ => return self.fail("falta um valor"),
        }
        self.negate(negated);
        Ok(())
    }

    fn atom(&mut self) -> Parsed {
        let word = self.any_word()?;
        match word {
            "tool" => self.tool_atom(),
            "rate" => self.rate_atom(),
            "taint" => self.taint_is(None),
            w if Labels::NAMES.iter().any(|(n, _)| *n == w) => {
                let label = self.label(w)?;
                let negated = self.word("not")?;
                self.keyword("in")?;
                let word = self.any_word()?;
                let arg = if word == "taint" {
                    None
                } else {
                    let name = self.arg_name(word)?;
                    self.expect(".")?;
                    self.keyword("taint")?;
                    Some(name)
                };
                self.emit_label(arg, label, negated);
                Ok(())
            }
            w => {
                let name = self.arg_name(w)?;
                self.field_atom(name)
            }
        }
    }

    fn unary(&mut self) -> Parsed {
        let negated = self.word("not")?;
        if !negated && self.token != Token::Sym("(") {
            return self.atom();
        }
        self.nesting += 1;
        if self.nesting > MAX_NESTING {
            return self.fail("not e parênteses aninhados demais");
        }
        if negated {
            self.unary()?;
            self.out.push(op::NOT);
        } else {
            self.expect("(")?;
            self.condition()?;
            self.expect(")")?;
        }
        self.nesting -= 1;
        Ok(())
    }

    fn conjunction(&mut self) -> Parsed {
        self.unary()?;
        while self.word("and")? {
            self.unary()?;
            self.out.push(op::AND);
        }
        Ok(())
    }

    fn condition(&mut self) -> Parsed {
        self.conjunction()?;
        while self.word("or")? {
            self.conjunction()?;
            self.out.push(op::OR);
        }
        Ok(())
    }

    /// `deny` ou `confirm(…)`: decisão, aviso e `show`.
    fn effect(&mut self) -> Parsed<(u8, &'s str, Show<'s>)> {
        let (mut decision, mut warn, mut show) = (3, None, None);
        if !self.word("deny")? {
            self.keyword("confirm")?;
            let mut level = None;
            if self.sym("(")? && !self.sym(")")? {
                loop {
                    let key = self.any_word()?;
                    self.expect(":")?;
                    let repeated = match key {
                        "level" => {
                            let value = match self.any_word()? {
                                "screen" => 1,
                                "physical" => 2,
                                _ => return self.fail("level é screen ou physical"),
                            };
                            level.replace(value).is_some()
                        }
                        "warn" => warn.replace(self.text()?).is_some(),
                        "show" => show.replace(self.show_items()?).is_some(),
                        _ => return self.fail("parâmetro desconhecido em confirm"),
                    };
                    if repeated {
                        return self.fail("parâmetro repetido em confirm");
                    }
                    if !self.sym(",")? {
                        self.expect(")")?;
                        break;
                    }
                }
            }
            decision = level.unwrap_or(2);
        }
        let none = Show {
            names: [""; MAX_ITEMS],
            len: 0,
        };
        Ok((decision, warn.unwrap_or_default(), show.unwrap_or(none)))
    }

    /// Escreve o cabeçalho da regra antes do código da condição, que já está em
    /// `code..`: o `effect` vem depois no texto e antes no binário.
    fn header(&mut self, code: usize, decision: u8, warn: &str, show: &Show<'s>) -> Parsed {
        let end = self.out.len;
        let Ok(len) = u16::try_from(end - code) else {
            return self.fail("condição longa demais");
        };
        self.out.push(decision);
        self.out.text(warn);
        self.out.push(u8::try_from(show.len).unwrap_or(u8::MAX));
        for name in show.names.iter().take(show.len) {
            self.out.text(name);
        }
        self.out.extend(&len.to_le_bytes());
        if !self.out.full {
            // Troca de lugar o código e o cabeçalho.
            self.out.buf[code..self.out.len].rotate_left(end - code);
        }
        Ok(())
    }
}

/// Compila o texto de uma política em `out` e devolve quantos bytes usou. Não
/// usa heap; `out` de [`MAX_BINARY`] bytes cabe toda política aceita.
///
/// # Errors
///
/// A primeira violação da gramática ou dos limites; nada é aceito pela metade.
pub fn compile_into(source: &str, out: &mut [u8]) -> Result<usize, CompileError> {
    let limit = out.len().min(MAX_BINARY);
    let mut p = Parser {
        rest: source,
        line: 1,
        token: Token::End,
        out: Out {
            buf: &mut out[..limit],
            len: 0,
            full: false,
        },
        nesting: 0,
    };
    if source.len() > MAX_SOURCE {
        return p.fail("política maior que 16 KiB");
    }
    p.advance()?;
    p.out.extend(MAGIC);
    p.out.push(0);
    let mut names = [""; MAX_RULES];
    let mut rules = 0;
    while p.token != Token::End {
        p.keyword("rule")?;
        let name = p.text()?;
        if name.is_empty() || names[..rules].contains(&name) {
            return p.fail("nome de regra vazio ou repetido");
        }
        p.expect("{")?;
        p.keyword("when")?;
        p.out.text(name);
        let code = p.out.len;
        p.condition()?;
        p.keyword("then")?;
        let (decision, warn, show) = p.effect()?;
        p.expect("}")?;
        p.header(code, decision, warn, &show)?;
        let Some(slot) = names.get_mut(rules) else {
            return p.fail("regras demais");
        };
        *slot = name;
        rules += 1;
        if p.out.full {
            return p.fail("regras demais");
        }
        p.out
            .set(MAGIC.len(), u8::try_from(rules).unwrap_or(u8::MAX));
    }
    if p.out.full {
        return p.fail("regras demais");
    }
    Ok(p.out.len)
}

/// Como [`compile_into`], num `Vec`.
///
/// # Errors
///
/// Os de [`compile_into`].
pub fn compile(source: &str) -> Result<Vec<u8>, CompileError> {
    let mut out = alloc::vec![0; MAX_BINARY];
    let len = compile_into(source, &mut out)?;
    out.truncate(len);
    Ok(out)
}
