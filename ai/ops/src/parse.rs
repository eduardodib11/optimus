//! Descida recursiva. Toda recursão tem teto: blocos em
//! [`MAX_NESTING`] e expressões em [`MAX_EXPR_DEPTH`], para a pilha do
//! serviço (e o `Drop` da árvore) não dependerem da entrada.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use ojson::Number;

use crate::ast::{Arg, Call, Expr, ExprKind, Op, Plan, Pos, Stmt, StmtKind};
use crate::lex::{Tok, lex};
use crate::{Error, ErrorKind, MAX_EXPR_DEPTH, MAX_LIST, MAX_NESTING, MAX_STATEMENTS};

const KEYWORDS: [&str; 11] = [
    "plan", "let", "if", "else", "for", "in", "and", "or", "not", "true", "false",
];

struct Parser {
    toks: Vec<(Tok, Pos)>,
    at: usize,
    statements: usize,
}

/// Lê um plano. Só a sintaxe e os limites: nomes e tipos são do
/// [`crate::check`].
///
/// # Errors
/// O primeiro defeito, com linha e coluna.
pub fn parse(source: &[u8]) -> Result<Plan, Error> {
    let mut p = Parser {
        toks: lex(source)?,
        at: 0,
        statements: 0,
    };
    p.keyword("plan", "`plan`")?;
    let title = match p.peek() {
        Tok::Text(t) => t.clone(),
        _ => return p.expected("a descrição do plano entre aspas"),
    };
    p.advance();
    let body = p.block(0)?;
    if *p.peek() != Tok::End {
        return p.expected("o fim do plano");
    }
    Ok(Plan { title, body })
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }

    fn pos(&self) -> Pos {
        self.toks[self.at].1
    }

    /// Nunca passa do [`Tok::End`].
    fn advance(&mut self) {
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
    }

    fn err<T>(&self, kind: ErrorKind) -> Result<T, Error> {
        Err(Error {
            kind,
            pos: self.pos(),
        })
    }

    fn expected<T>(&self, what: &'static str) -> Result<T, Error> {
        self.err(ErrorKind::Expected(what))
    }

    fn eat(&mut self, sym: &str) -> bool {
        let found = matches!(self.peek(), Tok::Sym(s) if *s == sym);
        if found {
            self.advance();
        }
        found
    }

    fn sym(&mut self, sym: &str, what: &'static str) -> Result<(), Error> {
        if self.eat(sym) {
            Ok(())
        } else {
            self.expected(what)
        }
    }

    fn eat_keyword(&mut self, word: &str) -> bool {
        let found = matches!(self.peek(), Tok::Ident(s) if s == word);
        if found {
            self.advance();
        }
        found
    }

    fn keyword(&mut self, word: &str, what: &'static str) -> Result<(), Error> {
        if self.eat_keyword(word) {
            Ok(())
        } else {
            self.expected(what)
        }
    }

    /// Um nome que não é palavra da linguagem.
    fn name(&mut self) -> Result<String, Error> {
        let name = match self.peek() {
            Tok::Ident(s) if !KEYWORDS.contains(&s.as_str()) => s.clone(),
            _ => return self.expected("um nome"),
        };
        self.advance();
        Ok(name)
    }

    fn count_statement(&mut self) -> Result<(), Error> {
        self.statements += 1;
        if self.statements > MAX_STATEMENTS {
            return self.err(ErrorKind::TooManyStatements);
        }
        Ok(())
    }

    /// `{ ... }`; `depth` é o nível deste bloco.
    fn block(&mut self, depth: usize) -> Result<Vec<Stmt>, Error> {
        if depth > MAX_NESTING {
            return self.err(ErrorKind::TooDeep);
        }
        self.sym("{", "`{`")?;
        let mut body = Vec::new();
        while !self.eat("}") {
            body.push(self.statement(depth)?);
        }
        Ok(body)
    }

    fn statement(&mut self, depth: usize) -> Result<Stmt, Error> {
        let pos = self.pos();
        self.count_statement()?;
        let kind = if self.eat_keyword("let") {
            let name = self.name()?;
            self.sym("=", "`=`")?;
            let value = self.expr(0)?;
            StmtKind::Let { name, value }
        } else if self.eat_keyword("if") {
            let mut branches = Vec::new();
            let mut otherwise = Vec::new();
            loop {
                let cond = self.expr(0)?;
                branches.push((cond, self.block(depth + 1)?));
                if !self.eat_keyword("else") {
                    break;
                }
                if !self.eat_keyword("if") {
                    otherwise = self.block(depth + 1)?;
                    break;
                }
                self.count_statement()?;
            }
            StmtKind::If {
                branches,
                otherwise,
            }
        } else if self.eat_keyword("for") {
            let name = self.name()?;
            self.keyword("in", "`in`")?;
            let list = self.expr(0)?;
            let body = self.block(depth + 1)?;
            StmtKind::For { name, list, body }
        } else {
            match self.expr(0)?.kind {
                ExprKind::Call(call) => StmtKind::Call(call),
                _ => {
                    return Err(Error {
                        kind: ErrorKind::Expected("uma instrução"),
                        pos,
                    });
                }
            }
        };
        Ok(Stmt { pos, kind })
    }

    /// Monta um nó, conferindo a altura.
    fn node(pos: Pos, kind: ExprKind) -> Result<Expr, Error> {
        use ExprKind as E;
        let below = match &kind {
            E::Text(_) | E::Number(_) | E::Bool(_) | E::Var(_) => 0,
            E::List(v) | E::And(v) | E::Or(v) => v.iter().map(|e| e.height).max().unwrap_or(0),
            E::Field(a, _) | E::Len(a) | E::Not(a) => a.height,
            E::Index(a, b) | E::Compare(_, a, b) => a.height.max(b.height),
            E::Call(c) => c.args.iter().map(|a| a.value.height).max().unwrap_or(0),
        };
        let height = below + 1;
        if height > MAX_EXPR_DEPTH {
            return Err(Error {
                kind: ErrorKind::ExprTooDeep,
                pos,
            });
        }
        Ok(Expr { pos, kind, height })
    }

    /// `depth` conta as recursões abertas (parênteses não criam nó).
    fn expr(&mut self, depth: usize) -> Result<Expr, Error> {
        if depth >= MAX_EXPR_DEPTH {
            return self.err(ErrorKind::ExprTooDeep);
        }
        self.chain("or", depth)
    }

    /// `a or b or c` e `a and b and c`, sem árvore torta.
    fn chain(&mut self, word: &str, depth: usize) -> Result<Expr, Error> {
        let next = |p: &mut Self| {
            if word == "or" {
                p.chain("and", depth)
            } else {
                p.not(depth)
            }
        };
        let first = next(self)?;
        let pos = self.pos();
        if !self.eat_keyword(word) {
            return Ok(first);
        }
        let mut items = Vec::from([first, next(self)?]);
        while self.eat_keyword(word) {
            items.push(next(self)?);
        }
        let kind = if word == "or" {
            ExprKind::Or(items)
        } else {
            ExprKind::And(items)
        };
        Self::node(pos, kind)
    }

    fn not(&mut self, depth: usize) -> Result<Expr, Error> {
        let pos = self.pos();
        if !self.eat_keyword("not") {
            return self.comparison(depth);
        }
        if depth + 1 >= MAX_EXPR_DEPTH {
            return self.err(ErrorKind::ExprTooDeep);
        }
        let inner = self.not(depth + 1)?;
        Self::node(pos, ExprKind::Not(Box::new(inner)))
    }

    fn comparison(&mut self, depth: usize) -> Result<Expr, Error> {
        let left = self.postfix(depth)?;
        let pos = self.pos();
        let op = match self.peek() {
            Tok::Sym("==") => Op::Eq,
            Tok::Sym("!=") => Op::Ne,
            Tok::Sym("<") => Op::Lt,
            Tok::Sym("<=") => Op::Le,
            Tok::Sym(">") => Op::Gt,
            Tok::Sym(">=") => Op::Ge,
            _ => return Ok(left),
        };
        self.advance();
        let right = self.postfix(depth)?;
        Self::node(pos, ExprKind::Compare(op, Box::new(left), Box::new(right)))
    }

    fn postfix(&mut self, depth: usize) -> Result<Expr, Error> {
        let mut e = self.primary(depth)?;
        loop {
            let pos = self.pos();
            if self.eat(".") {
                let member = self.name()?;
                if self.eat("(") {
                    if member == "len" {
                        self.sym(")", "`)`")?;
                        e = Self::node(pos, ExprKind::Len(Box::new(e)))?;
                    } else if let ExprKind::Var(space) = &e.kind {
                        // `espaco.nome(...)` é sempre uma chamada.
                        let name = [space.as_str(), member.as_str()].join(".");
                        let args = self.args(depth)?;
                        e = Self::node(e.pos, ExprKind::Call(Call { name, args }))?;
                    } else {
                        return Err(Error {
                            kind: ErrorKind::UnknownMethod(member),
                            pos,
                        });
                    }
                } else {
                    e = Self::node(pos, ExprKind::Field(Box::new(e), member))?;
                }
            } else if self.eat("[") {
                let index = self.expr(depth + 1)?;
                self.sym("]", "`]`")?;
                e = Self::node(pos, ExprKind::Index(Box::new(e), Box::new(index)))?;
            } else {
                return Ok(e);
            }
        }
    }

    /// Os argumentos, já depois do `(`.
    fn args(&mut self, depth: usize) -> Result<Vec<Arg>, Error> {
        let mut args = Vec::new();
        while !self.eat(")") {
            if !args.is_empty() {
                self.sym(",", "`,` ou `)`")?;
            }
            // `nome:` antes do valor.
            let named = matches!(self.toks.get(self.at + 1), Some((Tok::Sym(":"), _)));
            let name = if named {
                let name = self.name()?;
                self.advance();
                Some(name)
            } else {
                None
            };
            let value = self.expr(depth + 1)?;
            args.push(Arg { name, value });
        }
        Ok(args)
    }

    fn primary(&mut self, depth: usize) -> Result<Expr, Error> {
        let pos = self.pos();
        let kind = match self.peek().clone() {
            Tok::Text(t) => {
                self.advance();
                ExprKind::Text(t)
            }
            Tok::Number(n) => {
                self.advance();
                ExprKind::Number(n)
            }
            Tok::Sym("-") => {
                self.advance();
                let Tok::Number(n) = *self.peek() else {
                    return self.expected("um número depois de `-`");
                };
                self.advance();
                // A mantissa de um literal não é negativa: negar não estoura.
                ExprKind::Number(Number {
                    mantissa: -n.mantissa,
                    scale: n.scale,
                })
            }
            Tok::Sym("(") => {
                self.advance();
                let e = self.expr(depth + 1)?;
                self.sym(")", "`)`")?;
                return Ok(e);
            }
            Tok::Sym("[") => {
                self.advance();
                let mut items = Vec::new();
                while !self.eat("]") {
                    if !items.is_empty() {
                        self.sym(",", "`,` ou `]`")?;
                    }
                    if items.len() == MAX_LIST {
                        return self.err(ErrorKind::ListTooLong);
                    }
                    items.push(self.expr(depth + 1)?);
                }
                ExprKind::List(items)
            }
            Tok::Ident(word) if word == "true" || word == "false" => {
                self.advance();
                ExprKind::Bool(word == "true")
            }
            Tok::Ident(word) if !KEYWORDS.contains(&word.as_str()) => {
                self.advance();
                if self.eat("(") {
                    ExprKind::Call(Call {
                        name: word.clone(),
                        args: self.args(depth)?,
                    })
                } else {
                    ExprKind::Var(word)
                }
            }
            _ => return self.expected("um valor"),
        };
        Self::node(pos, kind)
    }
}
