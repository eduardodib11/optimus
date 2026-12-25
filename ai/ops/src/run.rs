//! O interpretador e a origem dos valores (ADR 0085, itens 4 a 6).
//!
//! **O que ele garante:** mudar só dado `EXTERNAL` nunca muda um passo que saiu
//! sem essa etiqueta: nem a ferramenta, nem os argumentos, nem a ordem. O dado
//! externo ainda pode parar o plano antes da hora (um índice fora da lista, uma
//! ferramenta que falha, um limite), e aí [`Stopped::labels`] o diz.
//!
//! Três regras sustentam isso. O valor derivado leva a união das etiquetas dos
//! operandos; o retorno de uma ferramenta leva também as dos argumentos e as
//! dos passos com efeito que vieram antes, que podem ter mudado o que ela lê. O
//! contexto de um bloco leva as da condição, ou as da lista do `for`. E nada
//! sai de um bloco: não há reatribuição, e o que ele declara some no fim.

use alloc::vec::Vec;
use core::cmp::Ordering;
use core::fmt;

use ojson::Number;
use opl::Labels;

use crate::ast::{Call, Expr, ExprKind, Op, Plan, Pos, Stmt, StmtKind};
use crate::check::{check, parse_date, resolve};
use crate::types::{Catalog, Origin, Param, Record, Ret, Type, schema};
use crate::value::{Data, Misfit, Value};
use crate::{ErrorKind, MAX_STEPS, MAX_WORK};

/// Bytes de texto que contam 1 em [`MAX_WORK`].
const TEXT_UNIT: usize = 64;

/// O que o plano recebe de fora antes de começar.
#[derive(Clone, Copy, Debug)]
pub struct Env {
    /// A união das etiquetas de tudo o que o planejador leu para escrever o
    /// plano. Ele sempre leu ao menos o pedido: vazia, vale `EXTERNAL`.
    pub context: Labels,
    /// O [`Stopped::world`] do plano anterior do mesmo pedido, ou nada.
    pub world: Labels,
    /// O que `today()` devolve no plano inteiro, em dias desde 1970-01-01.
    pub today: i32,
}

/// Quem executa os passos: o `ai-exec`.
pub trait Host {
    /// Por que um passo falhou.
    type Error;

    /// Executa um passo e devolve o que a chamada devolve, ou `None` se ela não
    /// devolve nada. O interpretador acrescenta as etiquetas da ferramenta e as
    /// do passo; aqui só são precisas as gravadas ([`Origin::Stored`]).
    ///
    /// # Errors
    /// Um erro para o plano.
    fn step(&mut self, step: &Step<'_>) -> Result<Option<Value>, Failed<Self::Error>>;

    /// O resultado de um passo ganhou o nome `name`, já com todas as etiquetas
    /// que o plano lhe dá. É o que se conta ao planejador num replanejamento.
    fn bound(&mut self, _name: &str, _value: &Value) {}
}

/// Um passo que falhou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed<E> {
    /// Motivo.
    pub error: E,
    /// A origem do que o fez falhar, numa ferramenta [`Origin::Stored`] ou com
    /// efeito: um arquivo que não se lê falha pelo conteúdo dele, e um que não
    /// se cria, pelo que já está na pasta. Vazia, vale `EXTERNAL`. As outras
    /// ferramentas não precisam dela.
    pub labels: Labels,
}

/// Um passo pronto para executar.
#[derive(Clone, Debug)]
pub struct Step<'a> {
    /// Onde a instrução começa.
    pub pos: Pos,
    /// A ferramenta, ou `ask_user`, `ui.show` ou `reader.extract`.
    pub tool: &'a str,
    /// Os argumentos, na ordem dos parâmetros.
    pub args: Vec<StepArg<'a>>,
    /// A origem do que decidiu que este passo acontece: o texto do plano, as
    /// condições e as listas dos blocos em volta. Nunca é vazia.
    pub context: Labels,
}

impl Step<'_> {
    /// A união do contexto e de todos os argumentos.
    #[must_use]
    pub fn labels(&self) -> Labels {
        self.args
            .iter()
            .fold(self.context, |l, a| l.union(a.labels()))
    }
}

/// Um argumento de um passo.
#[derive(Clone, Debug)]
pub struct StepArg<'a> {
    /// O nome do parâmetro.
    pub name: &'a str,
    /// O valor.
    pub value: ArgValue,
}

impl StepArg<'_> {
    /// As etiquetas do valor. O nome de um esquema não é dado e não tem.
    #[must_use]
    pub const fn labels(&self) -> Labels {
        match &self.value {
            ArgValue::Value(v) => v.labels(),
            ArgValue::Schema(_) => Labels::NONE,
        }
    }
}

/// O valor de um [`StepArg`].
#[derive(Clone, Debug)]
pub enum ArgValue {
    /// Um valor.
    Value(Value),
    /// Um esquema do leitor.
    Schema(&'static Record),
}

/// Por que o plano parou no meio.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason<E> {
    /// O plano não passa na checagem; nenhum passo rodou.
    Plan(ErrorKind),
    /// `lista[i]` fora da lista.
    Index,
    /// Uma ferramenta devolveu mais de [`crate::MAX_LIST`] itens.
    ListTooLong,
    /// Mais de [`MAX_STEPS`] passos.
    TooManySteps,
    /// Mais de [`MAX_WORK`] entre os passos.
    TooMuchWork,
    /// O valor devolvido não é o do contrato da ferramenta.
    BadResult,
    /// O passo falhou.
    Host(E),
}

/// Uma parada, onde ela foi e a origem do que a causou.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stopped<E> {
    /// Motivo.
    pub reason: Reason<E>,
    /// Linha e coluna, a partir de 1.
    pub pos: Pos,
    /// O que a parada revela. Quem a conta ao planejador soma isto ao contexto
    /// dele (ADR 0085, item 6).
    pub labels: Labels,
    /// `EXTERNAL` se dado externo já decidiu o que um passo com efeito mudou.
    /// Um plano seguinte começa daqui: as ferramentas leem o que este mudou.
    pub world: Labels,
}

impl<E: fmt::Display> fmt::Display for Stopped<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Reason::Plan(kind) = &self.reason {
            let (kind, pos) = (kind.clone(), self.pos);
            return crate::Error { kind, pos }.fmt(f);
        }
        write!(f, "linha {}, coluna {}: ", self.pos.line, self.pos.col)?;
        match &self.reason {
            Reason::Plan(_) => Ok(()),
            Reason::Index => f.write_str("índice fora da lista"),
            Reason::ListTooLong => f.write_str("a ferramenta devolveu mais de 256 itens"),
            Reason::TooManySteps => f.write_str("mais de 512 passos"),
            Reason::TooMuchWork => f.write_str("laços demais"),
            Reason::BadResult => f.write_str("a ferramenta devolveu um valor fora do contrato"),
            Reason::Host(e) => e.fmt(f),
        }
    }
}

type Outcome<T, H> = Result<T, Stopped<<H as Host>::Error>>;

struct Runner<'a, H> {
    catalog: Catalog<'a>,
    host: &'a mut H,
    today: i32,
    /// A etiqueta de tudo o que está escrito no plano.
    written: Labels,
    /// A do ponto atual: `written` e as das condições e listas em volta.
    context: Labels,
    /// A de tudo o que o plano já recebeu. É a de quem estoura um limite, que
    /// depende de tudo o que rodou.
    seen: Labels,
    /// `EXTERNAL` se dado externo já decidiu o que um passo com efeito mudou,
    /// ou se ele ia acontecer. Toda ferramenta do catálogo pode estar lendo
    /// isso. As outras etiquetas não entram: só dariam avisos à toa.
    world: Labels,
    scope: Vec<(&'a str, Value)>,
    steps: usize,
    work: usize,
}

/// Executa um plano, passo a passo, na ordem.
///
/// O plano é conferido de novo contra `catalog`: nenhum passo roda de um plano
/// inválido.
///
/// # Errors
/// Onde e por que parou. Os passos já dados não são desfeitos aqui.
pub fn run<H: Host>(
    plan: &Plan,
    catalog: Catalog<'_>,
    env: Env,
    host: &mut H,
) -> Result<(), Stopped<H::Error>> {
    let read = if env.context == Labels::NONE {
        Labels::EXTERNAL
    } else {
        env.context
    };
    let written = Labels::AI.union(read);
    check(plan, catalog).map_err(|e| Stopped {
        reason: Reason::Plan(e.kind),
        pos: e.pos,
        labels: written,
        world: env.world,
    })?;
    Runner {
        catalog,
        host,
        today: env.today,
        written,
        context: written,
        seen: written,
        world: env.world,
        scope: Vec::new(),
        steps: 0,
        work: 0,
    }
    .block(&plan.body)
}

impl<'a, H: Host> Runner<'a, H> {
    /// Para o plano. O contexto entra sempre: chegar aqui já revela a condição.
    fn stop<T>(&self, reason: Reason<H::Error>, pos: Pos, labels: Labels) -> Outcome<T, H> {
        let labels = labels.union(self.context);
        Err(Stopped {
            reason,
            pos,
            labels,
            world: self.world,
        })
    }

    /// O que a checagem já recusou não chega aqui; se chegar, para.
    fn unchecked<T>(&self, pos: Pos) -> Outcome<T, H> {
        let kind = ErrorKind::Expected("um plano conferido");
        self.stop(Reason::Plan(kind), pos, self.seen)
    }

    fn spend(&mut self, work: usize, pos: Pos) -> Outcome<(), H> {
        self.work += work;
        if self.work > MAX_WORK {
            return self.stop(Reason::TooMuchWork, pos, self.seen);
        }
        Ok(())
    }

    fn block(&mut self, body: &'a [Stmt]) -> Outcome<(), H> {
        let mark = self.scope.len();
        for stmt in body {
            self.statement(stmt)?;
        }
        self.scope.truncate(mark);
        Ok(())
    }

    fn statement(&mut self, stmt: &'a Stmt) -> Outcome<(), H> {
        self.spend(1, stmt.pos)?;
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                let v = match &value.kind {
                    ExprKind::Call(call) if resolve(call, self.catalog).is_some() => {
                        match self.call(call, value.pos)? {
                            Some(v) => {
                                self.host.bound(name, &v);
                                v
                            }
                            None => return self.unchecked(value.pos),
                        }
                    }
                    _ => self.eval(value)?,
                };
                self.scope.push((name, v));
                Ok(())
            }
            StmtKind::Call(call) => self.call(call, stmt.pos).map(drop),
            StmtKind::If {
                branches,
                otherwise,
            } => {
                let outside = self.context;
                let mut taken = otherwise;
                for (cond, body) in branches {
                    let v = self.eval(cond)?;
                    // Vale também para os ramos seguintes: eles só rodam
                    // porque esta condição foi falsa.
                    self.context = self.context.union(v.labels());
                    if self.truth(&v, cond.pos)? {
                        taken = body;
                        break;
                    }
                }
                for (_, body) in branches {
                    self.may_change(body)?;
                }
                self.may_change(otherwise)?;
                self.block(taken)?;
                self.context = outside;
                Ok(())
            }
            StmtKind::For { name, list, body } => {
                let v = self.eval(list)?;
                let outside = self.context;
                self.context = outside.union(v.labels());
                self.may_change(body)?;
                let mut i = 0;
                while let Some(item) = v.child(i) {
                    self.spend(1, stmt.pos)?;
                    self.scope.push((name, item));
                    self.block(body)?;
                    self.scope.pop();
                    i += 1;
                }
                self.context = outside;
                Ok(())
            }
        }
    }

    /// Um bloco que dado externo decide rodar ou não: se ele tem um passo com
    /// efeito, não o dar também muda o que as ferramentas leem depois.
    fn may_change(&mut self, body: &[Stmt]) -> Outcome<(), H> {
        if self.world == Labels::EXTERNAL || !self.context.contains(Labels::EXTERNAL) {
            return Ok(());
        }
        for stmt in body {
            self.spend(1, stmt.pos)?;
            let call = match &stmt.kind {
                StmtKind::Call(call) => Some(call),
                StmtKind::Let { value, .. } => match &value.kind {
                    ExprKind::Call(call) => Some(call),
                    _ => None,
                },
                StmtKind::If {
                    branches,
                    otherwise,
                } => {
                    for (_, body) in branches {
                        self.may_change(body)?;
                    }
                    self.may_change(otherwise)?;
                    None
                }
                StmtKind::For { body, .. } => {
                    self.may_change(body)?;
                    None
                }
            };
            if call
                .and_then(|c| resolve(c, self.catalog))
                .is_some_and(|t| t.effect)
            {
                self.world = Labels::EXTERNAL;
            }
        }
        Ok(())
    }

    /// Um passo.
    fn call(&mut self, call: &'a Call, pos: Pos) -> Outcome<Option<Value>, H> {
        let Some(tool) = resolve(call, self.catalog) else {
            return self.unchecked(pos);
        };
        let mut args = Vec::with_capacity(tool.params.len());
        let mut returns = match tool.ret {
            Ret::Value(ty) => Some(ty),
            Ret::Nothing | Ret::Schema => None,
        };
        for (i, (name, param)) in tool.params.iter().enumerate() {
            let mut given = call.args.iter().enumerate();
            let given = given.find(|(at, a)| a.name.as_ref().map_or(*at == i, |n| n == name));
            let Some((_, arg)) = given else {
                return self.unchecked(pos);
            };
            let value = match (param, &arg.value.kind) {
                (Param::Schema, ExprKind::Var(name)) => {
                    let Some(record) = schema(name) else {
                        return self.unchecked(pos);
                    };
                    if tool.ret == Ret::Schema {
                        returns = Some(Type::Record(record));
                    }
                    ArgValue::Schema(record)
                }
                _ => ArgValue::Value(self.eval(&arg.value)?),
            };
            args.push(StepArg { name, value });
        }
        if self.steps == MAX_STEPS {
            return self.stop(Reason::TooManySteps, pos, self.seen);
        }
        self.steps += 1;
        let step = Step {
            pos,
            tool: tool.name,
            args,
            context: self.context,
        };
        // O retorno deriva do que foi pedido, qualquer que seja a ferramenta,
        // e do que os passos anteriores mudaram. As da linguagem e a que não
        // acrescenta etiqueta (`calc.eval`) só dependem dos argumentos.
        let mut labels = step.labels();
        if tool.effect && labels.contains(Labels::EXTERNAL) {
            self.world = Labels::EXTERNAL;
        }
        if tool.origin != Origin::Fixed(Labels::NONE)
            && self.catalog.iter().any(|t| t.name == tool.name)
        {
            labels = labels.union(self.world);
        }
        // Numa ferramenta `Stored`, a etiqueta que falta vale `EXTERNAL`.
        let missing = match tool.origin {
            Origin::Fixed(fixed) => {
                labels = labels.union(fixed);
                Labels::NONE
            }
            Origin::Stored => Labels::EXTERNAL,
        };
        self.seen = self.seen.union(labels);
        let value = match self.host.step(&step) {
            Ok(value) => value,
            Err(e) => {
                let cause = if e.labels == Labels::NONE && tool.effect {
                    Labels::EXTERNAL
                } else if e.labels == Labels::NONE {
                    missing
                } else {
                    e.labels
                };
                return self.stop(Reason::Host(e.error), pos, labels.union(cause));
            }
        };
        let Some(ty) = returns else {
            return Ok(None);
        };
        let Some(mut value) = value else {
            return self.stop(Reason::BadResult, pos, labels.union(missing));
        };
        if value.has_unlabeled() {
            value = value.with(missing);
        }
        let value = value.with(labels);
        self.seen = self.seen.union(value.labels());
        match value.conforms(ty) {
            Ok(()) => Ok(Some(value)),
            Err(Misfit::Shape) => self.stop(Reason::BadResult, pos, value.labels()),
            Err(Misfit::ListTooLong) => self.stop(Reason::ListTooLong, pos, value.labels()),
        }
    }

    fn truth(&self, v: &Value, pos: Pos) -> Outcome<bool, H> {
        match v.data() {
            Data::Bool(b) => Ok(*b),
            _ => self.unchecked(pos),
        }
    }

    /// Uma expressão pura. A recursão é limitada pela altura que o leitor já
    /// conferiu.
    fn eval(&mut self, e: &'a Expr) -> Outcome<Value, H> {
        use ExprKind as E;
        let pos = e.pos;
        self.spend(1, pos)?;
        let written = self.written;
        match &e.kind {
            E::Text(t) => {
                self.spend(t.len() / TEXT_UNIT, pos)?;
                Ok(Value::text(t, written))
            }
            E::Number(n) => Ok(Value::number(*n, written)),
            E::Bool(b) => Ok(Value::bool(*b, written)),
            E::Var(name) => match self.scope.iter().rev().find(|v| v.0 == name) {
                Some(v) => Ok(v.1.clone()),
                None => self.unchecked(pos),
            },
            E::List(items) => {
                let items: Result<_, _> = items.iter().map(|i| self.eval(i)).collect();
                Ok(Value::list(items?, written))
            }
            E::Field(base, field) => {
                let base = self.eval(base)?;
                let at = match base.data() {
                    Data::Record(r, _) => r.fields.iter().position(|f| f.0 == field),
                    _ => None,
                };
                match at.and_then(|i| base.child(i)) {
                    Some(v) => Ok(v),
                    None => self.unchecked(pos),
                }
            }
            E::Index(list, index) => {
                let list = self.eval(list)?;
                let index = self.eval(index)?;
                // Quem está em cada posição depende de todos os itens.
                let labels = list.labels().union(index.labels());
                let at = match index.data() {
                    Data::Number(n) => n.to_i64().and_then(|n| usize::try_from(n).ok()),
                    _ => return self.unchecked(pos),
                };
                match at.and_then(|i| list.child(i)) {
                    Some(v) => Ok(v.with(labels)),
                    None => self.stop(Reason::Index, pos, labels),
                }
            }
            E::Len(base) => {
                let base = self.eval(base)?;
                let len = match base.data() {
                    Data::Text(t) => {
                        self.spend(t.len() / TEXT_UNIT, pos)?;
                        t.chars().count()
                    }
                    Data::List(items) => items.len(),
                    _ => return self.unchecked(pos),
                };
                // Um texto na memória tem menos de 2⁶³ caracteres.
                let len = Number::int(i64::try_from(len).unwrap_or(i64::MAX));
                Ok(Value::number(len, base.labels()))
            }
            E::Not(inner) => {
                let v = self.eval(inner)?;
                Ok(Value::bool(!self.truth(&v, pos)?, v.labels()))
            }
            E::And(items) => self.chain(items, false),
            E::Or(items) => self.chain(items, true),
            E::Compare(op, a, b) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                let order = match (a.data(), b.data()) {
                    (Data::Text(a), Data::Text(b)) => {
                        self.spend(a.len().min(b.len()) / TEXT_UNIT, pos)?;
                        a.cmp(b)
                    }
                    (Data::Number(a), Data::Number(b)) => a.cmp(b),
                    (Data::Bool(a), Data::Bool(b)) => a.cmp(b),
                    (Data::Date(a), Data::Date(b)) => a.cmp(b),
                    _ => return self.unchecked(pos),
                };
                let yes = match op {
                    Op::Eq => order == Ordering::Equal,
                    Op::Ne => order != Ordering::Equal,
                    Op::Lt => order == Ordering::Less,
                    Op::Le => order != Ordering::Greater,
                    Op::Gt => order == Ordering::Greater,
                    Op::Ge => order != Ordering::Less,
                };
                Ok(Value::bool(yes, a.labels().union(b.labels())))
            }
            E::Call(call) => match (call.name.as_str(), call.args.first()) {
                ("today", None) => Ok(Value::date(self.today, Labels::SYSTEM)),
                ("date", Some(arg)) => match &arg.value.kind {
                    E::Text(t) => match parse_date(t) {
                        Some(days) => Ok(Value::date(days, written)),
                        None => self.unchecked(pos),
                    },
                    _ => self.unchecked(pos),
                },
                _ => self.unchecked(pos),
            },
        }
    }

    /// `and` (para no primeiro `false`) e `or` (para no primeiro `true`). O
    /// resultado leva as etiquetas dos operandos avaliados: os outros não
    /// mudariam nada.
    fn chain(&mut self, items: &'a [Expr], last: bool) -> Outcome<Value, H> {
        let outside = self.context;
        let mut labels = Labels::NONE;
        let mut result = !last;
        for item in items {
            let v = self.eval(item)?;
            labels = labels.union(v.labels());
            if self.truth(&v, item.pos)? == last {
                result = last;
                break;
            }
            // Se o próximo operando parar o plano, foi este que o deixou rodar.
            self.context = self.context.union(labels);
        }
        self.context = outside;
        Ok(Value::bool(result, labels))
    }
}
