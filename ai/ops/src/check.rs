//! Nomes, tipos e argumentos, antes do primeiro passo (ADR 0085, item 3).

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt::Display;

use crate::ast::{Call, Expr, ExprKind, Op, Plan, Pos, Stmt, StmtKind};
use crate::types::{Catalog, Origin, Param, Record, Ret, Tool, Type, schema};
use crate::{Error, ErrorKind, Labels};

/// As chamadas da própria linguagem que dão um passo.
static ASK_USER: Tool = Tool {
    name: "ask_user",
    params: &[("question", Param::Value(Type::Text))],
    ret: Ret::Value(Type::Bool),
    origin: Origin::Fixed(Labels::USER),
    effect: false,
};
static UI_SHOW: Tool = Tool {
    name: "ui.show",
    params: &[("panel", Param::Value(Type::Text)), ("data", Param::Any)],
    ret: Ret::Nothing,
    origin: Origin::Fixed(Labels::SYSTEM),
    effect: false,
};
static EXTRACT: Tool = Tool {
    name: "reader.extract",
    params: &[("source", Param::Any), ("schema", Param::Schema)],
    ret: Ret::Schema,
    origin: Origin::Fixed(Labels::AI),
    effect: false,
};
/// `reader.extract(..., schema: Resposta)` leva também a pergunta.
static EXTRACT_ANSWER: Tool = Tool {
    params: &[
        ("source", Param::Any),
        ("schema", Param::Schema),
        ("question", Param::Value(Type::Text)),
    ],
    ..EXTRACT
};

/// O que uma chamada com efeito chama: a linguagem vem antes do catálogo.
pub(crate) fn resolve<'c>(call: &Call, catalog: Catalog<'c>) -> Option<&'c Tool> {
    match call.name.as_str() {
        "today" | "date" => None,
        "ask_user" => Some(&ASK_USER),
        "ui.show" => Some(&UI_SHOW),
        "reader.extract" => {
            let answer = call
                .args
                .iter()
                .any(|a| matches!(&a.value.kind, ExprKind::Var(v) if v == "Resposta"));
            Some(if answer { &EXTRACT_ANSWER } else { &EXTRACT })
        }
        name => catalog.iter().find(|t| t.name == name),
    }
}

fn fail<T>(kind: ErrorKind, pos: Pos) -> Result<T, Error> {
    Err(Error { kind, pos })
}

fn mismatch<T>(expected: impl Display, found: Type, pos: Pos) -> Result<T, Error> {
    let expected = expected.to_string();
    fail(ErrorKind::Mismatch { expected, found }, pos)
}

fn expect(found: Type, ok: bool, expected: impl Display, pos: Pos) -> Result<(), Error> {
    if ok {
        Ok(())
    } else {
        mismatch(expected, found, pos)
    }
}

struct Checker<'a> {
    catalog: Catalog<'a>,
    /// Variáveis visíveis, da mais antiga para a mais nova.
    scope: Vec<(&'a str, Type)>,
}

/// Confere um plano já lido.
///
/// # Errors
/// O primeiro defeito, com linha e coluna.
pub fn check(plan: &Plan, catalog: Catalog<'_>) -> Result<(), Error> {
    Checker {
        catalog,
        scope: Vec::new(),
    }
    .block(&plan.body)
}

impl<'a> Checker<'a> {
    fn declare(&mut self, name: &'a str, ty: Type, pos: Pos) -> Result<(), Error> {
        if self.scope.iter().any(|v| v.0 == name) || schema(name).is_some() {
            return fail(ErrorKind::Redeclared(name.to_string()), pos);
        }
        self.scope.push((name, ty));
        Ok(())
    }

    /// Um bloco; o que ele declara some no fim.
    fn block(&mut self, body: &'a [Stmt]) -> Result<(), Error> {
        let mark = self.scope.len();
        for stmt in body {
            self.statement(stmt)?;
        }
        self.scope.truncate(mark);
        Ok(())
    }

    fn statement(&mut self, stmt: &'a Stmt) -> Result<(), Error> {
        let pos = stmt.pos;
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                let ty = match &value.kind {
                    ExprKind::Call(call) => match self.call(call, value.pos)? {
                        Some(ty) => ty,
                        None => return fail(ErrorKind::NoValue(call.name.clone()), value.pos),
                    },
                    _ => self.value(value)?,
                };
                self.declare(name, ty, pos)
            }
            StmtKind::Call(call) => {
                if matches!(call.name.as_str(), "today" | "date") {
                    return fail(ErrorKind::UnusedValue, pos);
                }
                self.call(call, pos).map(drop)
            }
            StmtKind::If {
                branches,
                otherwise,
            } => {
                for (cond, body) in branches {
                    let ty = self.value(cond)?;
                    expect(ty, ty == Type::Bool, "logico", cond.pos)?;
                    self.block(body)?;
                }
                self.block(otherwise)
            }
            StmtKind::For { name, list, body } => {
                let ty = self.value(list)?;
                let Type::List(item) = ty else {
                    return mismatch("uma lista", ty, list.pos);
                };
                let mark = self.scope.len();
                self.declare(name, *item, pos)?;
                self.block(body)?;
                self.scope.truncate(mark);
                Ok(())
            }
        }
    }

    /// Uma chamada no nível da instrução (ou logo depois do `=`).
    fn call(&mut self, call: &'a Call, pos: Pos) -> Result<Option<Type>, Error> {
        let name = call.name.as_str();
        if matches!(name, "today" | "date") {
            return pure_call(call, pos).map(Some);
        }
        let Some(tool) = resolve(call, self.catalog) else {
            self.method_on_variable(name, pos)?;
            return fail(ErrorKind::UnknownTool(name.to_string()), pos);
        };
        let found = self.args(call, tool.params, pos)?;
        Ok(match tool.ret {
            Ret::Nothing => None,
            Ret::Value(ty) => Some(ty),
            Ret::Schema => found.map(Type::Record),
        })
    }

    /// `x.nome()` com `x` variável é um método que não existe, não uma
    /// ferramenta: o leitor não sabe quais nomes são variáveis.
    fn method_on_variable(&self, name: &str, pos: Pos) -> Result<(), Error> {
        match name.split_once('.') {
            Some((base, method)) if self.scope.iter().any(|v| v.0 == base) => {
                fail(ErrorKind::UnknownMethod(method.to_string()), pos)
            }
            _ => Ok(()),
        }
    }

    /// Liga cada argumento ao parâmetro e confere o tipo. Devolve o esquema
    /// citado, se há parâmetro [`Param::Schema`].
    fn args(
        &mut self,
        call: &'a Call,
        params: &[(&str, Param)],
        pos: Pos,
    ) -> Result<Option<&'static Record>, Error> {
        let bad = |what: &str, at| fail(ErrorKind::Argument(String::from(what)), at);
        let mut given = Vec::new();
        given.resize(params.len(), false);
        let mut found = None;
        let mut named = false;
        for (i, arg) in call.args.iter().enumerate() {
            let at = arg.value.pos;
            let index = match &arg.name {
                Some(name) => {
                    named = true;
                    match params.iter().position(|p| p.0 == name) {
                        Some(index) => index,
                        None => return bad(name, at),
                    }
                }
                None if named => return bad("posicional depois de nomeado", at),
                None if i < params.len() => i,
                None => return bad("argumento a mais", at),
            };
            if core::mem::replace(&mut given[index], true) {
                return bad(params[index].0, at);
            }
            match params[index].1 {
                Param::Value(want) => {
                    let ty = self.value(&arg.value)?;
                    if ty != want {
                        return mismatch(want, ty, at);
                    }
                }
                Param::Any => {
                    self.value(&arg.value)?;
                }
                Param::Schema => {
                    let ExprKind::Var(name) = &arg.value.kind else {
                        return bad("o esquema é um nome, como Resumo", at);
                    };
                    match schema(name) {
                        Some(record) => found = Some(record),
                        None => return fail(ErrorKind::UnknownSchema(name.clone()), at),
                    }
                }
            }
        }
        match given.iter().position(|g| !g) {
            Some(missing) => bad(params[missing].0, pos),
            None => Ok(found),
        }
    }

    /// O tipo de uma expressão pura. A recursão é limitada pela altura que o
    /// leitor já conferiu.
    fn value(&mut self, e: &'a Expr) -> Result<Type, Error> {
        use ExprKind as E;
        let pos = e.pos;
        match &e.kind {
            E::Text(_) => Ok(Type::Text),
            E::Number(_) => Ok(Type::Number),
            E::Bool(_) => Ok(Type::Bool),
            E::Var(name) => match self.scope.iter().rev().find(|v| v.0 == name) {
                Some(v) => Ok(v.1),
                None => fail(ErrorKind::UnknownVariable(name.clone()), pos),
            },
            E::List(items) => {
                let Some(first) = items.first() else {
                    return fail(ErrorKind::EmptyList, pos);
                };
                let ty = self.value(first)?;
                for item in items {
                    let found = self.value(item)?;
                    expect(found, found == ty, ty, item.pos)?;
                }
                let list: &'static Type = match ty {
                    Type::Text => &Type::Text,
                    Type::Number => &Type::Number,
                    Type::Bool => &Type::Bool,
                    Type::Date => &Type::Date,
                    _ => return mismatch("um valor simples", ty, pos),
                };
                Ok(Type::List(list))
            }
            E::Field(base, field) => {
                let ty = self.value(base)?;
                let Type::Record(record) = ty else {
                    return mismatch("um registro", ty, pos);
                };
                match record.field(field) {
                    Some(ty) => Ok(ty),
                    None => fail(ErrorKind::UnknownField(field.clone()), pos),
                }
            }
            E::Index(list, index) => {
                let ty = self.value(list)?;
                let Type::List(item) = ty else {
                    return mismatch("uma lista", ty, pos);
                };
                let found = self.value(index)?;
                expect(found, found == Type::Number, "numero", index.pos)?;
                if let E::Number(n) = index.kind
                    && (n.scale != 0 || n.mantissa < 0)
                {
                    return fail(ErrorKind::Number, index.pos);
                }
                Ok(*item)
            }
            E::Len(base) => {
                let ty = self.value(base)?;
                let ok = matches!(ty, Type::Text | Type::List(_));
                expect(ty, ok, "um texto ou uma lista", pos)?;
                Ok(Type::Number)
            }
            E::Not(inner) => {
                let ty = self.value(inner)?;
                expect(ty, ty == Type::Bool, "logico", inner.pos)?;
                Ok(Type::Bool)
            }
            E::And(items) | E::Or(items) => {
                for item in items {
                    let ty = self.value(item)?;
                    expect(ty, ty == Type::Bool, "logico", item.pos)?;
                }
                Ok(Type::Bool)
            }
            E::Compare(op, a, b) => {
                let left = self.value(a)?;
                let right = self.value(b)?;
                if matches!(op, Op::Eq | Op::Ne) {
                    let simple = !matches!(left, Type::List(_) | Type::Record(_));
                    expect(left, simple, "um valor simples", a.pos)?;
                } else {
                    let ordered = matches!(left, Type::Number | Type::Date);
                    expect(left, ordered, "numero ou data", a.pos)?;
                }
                expect(right, right == left, left, b.pos)?;
                Ok(Type::Bool)
            }
            E::Call(call) => {
                if !self.catalog.iter().any(|t| t.name == call.name) {
                    self.method_on_variable(&call.name, pos)?;
                }
                pure_call(call, pos)
            }
        }
    }
}

/// `today()` e `date("AAAA-MM-DD")`, que valem em qualquer expressão.
fn pure_call(call: &Call, pos: Pos) -> Result<Type, Error> {
    match (call.name.as_str(), call.args.as_slice()) {
        ("today", []) => Ok(Type::Date),
        ("date", [arg]) if arg.name.is_none() => match &arg.value.kind {
            ExprKind::Text(t) if parse_date(t).is_some() => Ok(Type::Date),
            _ => fail(ErrorKind::Date, arg.value.pos),
        },
        ("date", _) => fail(ErrorKind::Date, pos),
        ("today", _) => fail(
            ErrorKind::Argument("today() não tem argumentos".into()),
            pos,
        ),
        (name, _) => fail(ErrorKind::NestedCall(name.to_string()), pos),
    }
}

/// Os dias de `AAAA-MM-DD` desde 1970-01-01, se a data existe.
#[must_use]
pub fn parse_date(s: &str) -> Option<i32> {
    let b = s.as_bytes();
    let digits = |from: usize, to: usize| {
        b[from..to].iter().try_fold(0i32, |n, c| {
            c.is_ascii_digit().then(|| n * 10 + i32::from(c - b'0'))
        })
    };
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (year, month, day) = (digits(0, 4)?, digits(5, 7)?, digits(8, 10)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=days).contains(&day) {
        return None;
    }
    // O ano começa em março, para o dia 29 de fevereiro ser o último dele.
    // Mais 400 anos, para nada ficar negativo no ano 0.
    let (y, m) = if month > 2 {
        (year + 400, month - 3)
    } else {
        (year + 399, month + 9)
    };
    let before = y * 365 + y / 4 - y / 100 + y / 400;
    Some(before + (153 * m + 2) / 5 + day - 1 - 719_468 - 146_097)
}
