//! Leitor do texto GBNF. A recursão tem teto ([`MAX_DEPTH`]), e a árvore
//! que sai daqui também, para a pilha do serviço não depender da entrada.

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::class::{self, Ranges};
use crate::{Error, MAX_DEPTH, MAX_REPEAT, MAX_SOURCE};

/// Um pedaço de regra.
pub(crate) enum Node {
    /// Bytes exatos.
    Literal(Vec<u8>),
    /// Um caractere de uma das faixas.
    Class(Ranges),
    /// Outra regra.
    Rule(usize),
    /// Um depois do outro.
    Seq(Vec<Node>),
    /// Qualquer um deles.
    Alt(Vec<Node>),
    /// De `min` a `max` vezes; sem `max`, sem limite.
    Repeat(Box<Node>, u32, Option<u32>),
}

/// As regras, na ordem em que os nomes apareceram, e o índice de `root`.
pub(crate) struct Source {
    pub rules: Vec<Node>,
    pub root: usize,
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    names: BTreeMap<&'a str, usize>,
    bodies: Vec<Option<Node>>,
}

pub(crate) fn parse(source: &[u8]) -> Result<Source, Error> {
    if source.len() > MAX_SOURCE {
        return Err(Error::TooLarge);
    }
    let text = core::str::from_utf8(source).map_err(|_| Error::NotUtf8)?;
    let mut p = Parser {
        text,
        at: 0,
        names: BTreeMap::new(),
        bodies: Vec::new(),
    };
    p.space(true);
    while p.peek().is_some() {
        p.rule()?;
    }
    let root = *p.names.get("root").ok_or(Error::NoRoot)?;
    let rules: Option<Vec<Node>> = p.bodies.into_iter().collect();
    let rules = rules.ok_or(Error::UndefinedRule)?;
    Ok(Source { rules, root })
}

fn is_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, what: &str) -> bool {
        let found = self.text[self.at..].starts_with(what);
        if found {
            self.at += what.len();
        }
        found
    }

    fn bad<T>(&self) -> Result<T, Error> {
        Err(Error::Syntax(self.at))
    }

    /// Salta espaços e comentários; quebras de linha só com `lines`.
    fn space(&mut self, lines: bool) {
        while let Some(c) = self.peek() {
            if c == '#' {
                while self.peek().is_some_and(|c| c != '\n' && c != '\r') {
                    self.next();
                }
            } else if c == ' ' || c == '\t' || (lines && (c == '\n' || c == '\r')) {
                self.next();
            } else {
                break;
            }
        }
    }

    fn name(&mut self) -> Result<&'a str, Error> {
        let start = self.at;
        while self.peek().is_some_and(is_name) {
            self.next();
        }
        if self.at == start {
            return self.bad();
        }
        Ok(&self.text[start..self.at])
    }

    /// O índice da regra, criado no primeiro uso.
    fn index(&mut self, name: &'a str) -> usize {
        let next = self.bodies.len();
        let i = *self.names.entry(name).or_insert(next);
        if i == next {
            self.bodies.push(None);
        }
        i
    }

    fn rule(&mut self) -> Result<(), Error> {
        let name = self.name()?;
        let i = self.index(name);
        self.space(false);
        if !self.eat("::=") {
            return self.bad();
        }
        self.space(true);
        let body = self.alternatives(false, 0)?;
        if self.bodies[i].replace(body).is_some() {
            return Err(Error::DuplicateRule);
        }
        // A regra acaba na linha.
        if !matches!(self.peek(), None | Some('\n' | '\r')) {
            return self.bad();
        }
        self.space(true);
        Ok(())
    }

    fn alternatives(&mut self, nested: bool, depth: usize) -> Result<Node, Error> {
        let mut all = Vec::new();
        all.push(self.sequence(nested, depth)?);
        while self.eat("|") {
            self.space(true);
            all.push(self.sequence(nested, depth)?);
        }
        Ok(if all.len() == 1 {
            all.swap_remove(0)
        } else {
            Node::Alt(all)
        })
    }

    fn sequence(&mut self, nested: bool, depth: usize) -> Result<Node, Error> {
        let mut all = Vec::new();
        loop {
            // `deep`: repetições umas dentro das outras no nó.
            let (mut node, mut deep) = match self.peek() {
                Some('"') => (self.literal()?, 0),
                Some('[') => (self.class()?, 0),
                Some('.') => {
                    self.next();
                    (Node::Class(class::any()), 0)
                }
                Some('(') => {
                    self.next();
                    if depth == MAX_DEPTH {
                        return Err(Error::TooLarge);
                    }
                    self.space(true);
                    let inner = self.alternatives(true, depth + 1)?;
                    if !self.eat(")") {
                        return self.bad();
                    }
                    let deep = height(&inner);
                    (inner, deep)
                }
                Some(c) if is_name(c) => {
                    let name = self.name()?;
                    (Node::Rule(self.index(name)), 0)
                }
                _ => break,
            };
            self.space(nested);
            while let Some((min, max)) = self.repetition()? {
                deep += 1;
                if deep > MAX_DEPTH {
                    return Err(Error::TooLarge);
                }
                node = Node::Repeat(Box::new(node), min, max);
                self.space(nested);
            }
            all.push(node);
        }
        Ok(Node::Seq(all))
    }

    fn repetition(&mut self) -> Result<Option<(u32, Option<u32>)>, Error> {
        if self.eat("*") {
            return Ok(Some((0, None)));
        }
        if self.eat("+") {
            return Ok(Some((1, None)));
        }
        if self.eat("?") {
            return Ok(Some((0, Some(1))));
        }
        if !self.eat("{") {
            return Ok(None);
        }
        let min = self.count()?;
        let max = if self.eat(",") {
            self.space(false);
            if self.peek() == Some('}') {
                None
            } else {
                Some(self.count()?)
            }
        } else {
            Some(min)
        };
        if !self.eat("}") || max.is_some_and(|m| m < min) {
            return self.bad();
        }
        Ok(Some((min, max)))
    }

    /// Um número entre espaços.
    fn count(&mut self) -> Result<u32, Error> {
        self.space(false);
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.next();
        }
        let digits = &self.text[start..self.at];
        if digits.is_empty() {
            return self.bad();
        }
        let n: u32 = digits.parse().map_err(|_| Error::TooLarge)?;
        if n > MAX_REPEAT {
            return Err(Error::TooLarge);
        }
        self.space(false);
        Ok(n)
    }

    /// Um caractere de literal ou classe, com os escapes do `llama.cpp`.
    fn character(&mut self) -> Result<u32, Error> {
        let Some(c) = self.next() else {
            return self.bad();
        };
        if c != '\\' {
            return Ok(u32::from(c));
        }
        let digits = match self.next() {
            Some('n') => return Ok(u32::from('\n')),
            Some('r') => return Ok(u32::from('\r')),
            Some('t') => return Ok(u32::from('\t')),
            Some(c @ ('\\' | '"' | '[' | ']')) => return Ok(u32::from(c)),
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            _ => return self.bad(),
        };
        let mut value = 0;
        for _ in 0..digits {
            let Some(d) = self.next().and_then(|c| c.to_digit(16)) else {
                return self.bad();
            };
            value = value * 16 + d;
        }
        // Metade de par substituto ou além do Unicode.
        if char::from_u32(value).is_none() {
            return self.bad();
        }
        Ok(value)
    }

    fn literal(&mut self) -> Result<Node, Error> {
        self.next();
        let mut out = String::new();
        while !self.eat("\"") {
            let c = self.character()?;
            let Some(c) = char::from_u32(c) else {
                return self.bad();
            };
            out.push(c);
        }
        Ok(Node::Literal(out.into_bytes()))
    }

    fn class(&mut self) -> Result<Node, Error> {
        self.next();
        let negated = self.eat("^");
        let mut ranges = Vec::new();
        while !self.eat("]") {
            let low = self.character()?;
            // `-` antes de `]` é o próprio `-`.
            let rest = &self.text[self.at..];
            let high = if rest.starts_with('-') && !rest.starts_with("-]") {
                self.next();
                self.character()?
            } else {
                low
            };
            if high < low {
                return self.bad();
            }
            ranges.push((low, high));
        }
        let ranges = class::normalize(ranges, negated);
        if ranges.is_empty() {
            return Err(Error::EmptyClass);
        }
        Ok(Node::Class(ranges))
    }
}

/// Repetições umas dentro das outras no nó. A própria recursão é curta:
/// parênteses e repetições têm teto, conferido a cada nível montado.
fn height(node: &Node) -> usize {
    match node {
        Node::Literal(_) | Node::Class(_) | Node::Rule(_) => 0,
        Node::Seq(all) | Node::Alt(all) => all.iter().map(height).max().unwrap_or(0),
        Node::Repeat(inner, ..) => 1 + height(inner),
    }
}
