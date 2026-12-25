//! O formato binário e o avaliador. O código de uma condição é pós-fixado:
//! cada átomo empilha um valor de três estados e `and`, `or` e `not` os
//! combinam, numa pilha fixa. [`Policy::load`] decodifica tudo com o mesmo
//! leitor que a avaliação usa, então o que carrega avalia sem erro.
//!
//! ```text
//! "OPL" 1, u8 regras, e por regra:
//!   str nome, u8 decisão, str aviso, u8 n, n × str (show), u16 tamanho, código
//! str = u8 tamanho e UTF-8; inteiros em little-endian
//! ```

use crate::{
    Arg, Decision, Env, Labels, MAX_BINARY, MAX_ITEMS, MAX_RULES, MAX_STRING, Number, Request,
    Risk, Value, Window, forbidden,
};

pub(crate) const MAGIC: &[u8; 4] = b"OPL\x01";
/// Cabe o pior caso de [`crate::MAX_NESTING`].
const STACK: usize = 64;

pub(crate) mod op {
    pub const AND: u8 = 1;
    pub const OR: u8 = 2;
    pub const NOT: u8 = 3;
    pub const TOOL_EQ: u8 = 16;
    pub const TOOL_IN: u8 = 17;
    pub const RISK: u8 = 18;
    pub const RATE: u8 = 19;
    pub const LABEL: u8 = 20;
    pub const EQ: u8 = 21;
    pub const ORD: u8 = 22;
    pub const IN: u8 = 23;
}

/// Comparação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cmp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Cmp {
    const ALL: [Self; 5] = [Self::Eq, Self::Lt, Self::Le, Self::Gt, Self::Ge];

    fn test<T: Ord + Copy>(self, a: T, b: T) -> bool {
        match self {
            Self::Eq => a == b,
            Self::Lt => a < b,
            Self::Le => a <= b,
            Self::Gt => a > b,
            Self::Ge => a >= b,
        }
    }
}

/// Três estados, em ordem: `and` é o mínimo e `or` é o máximo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tri {
    No,
    Maybe,
    Yes,
}

impl Tri {
    fn of(b: Option<bool>) -> Self {
        match b {
            Some(true) => Self::Yes,
            Some(false) => Self::No,
            None => Self::Maybe,
        }
    }

    fn not(self) -> Self {
        match self {
            Self::No => Self::Yes,
            Self::Maybe => Self::Maybe,
            Self::Yes => Self::No,
        }
    }
}

#[derive(Clone, Copy)]
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[b]| b)
    }

    fn str(&mut self) -> Option<&'a str> {
        let n = usize::from(self.u8()?);
        let s = core::str::from_utf8(self.take(n)?).ok()?;
        (n <= MAX_STRING && !s.chars().any(forbidden)).then_some(s)
    }

    /// `n` textos: confere e devolve o trecho, para percorrer depois.
    fn strs(&mut self) -> Option<Strs<'a>> {
        let n = self.u8()?;
        let start = *self;
        for _ in 0..n {
            self.str()?;
        }
        (usize::from(n) <= MAX_ITEMS).then_some(Strs { rest: start, n })
    }

    fn set(&mut self) -> Option<Set<'a>> {
        match self.u8()? {
            0 => self.str().map(Set::Named),
            1 => self.strs().map(Set::Literal),
            _ => None,
        }
    }

    fn cmp(&mut self) -> Option<Cmp> {
        Cmp::ALL.get(usize::from(self.u8()?)).copied()
    }

    /// Argumento e, se `true`, o `.domain` dele.
    fn field(&mut self) -> Option<Field<'a>> {
        let name = self.str()?;
        let domain = self.u8()?;
        (domain <= 1).then_some(Field {
            name,
            domain: domain == 1,
        })
    }

    fn number(&mut self) -> Option<Number> {
        let mantissa = i64::from_le_bytes(self.array()?);
        let scale = self.u8()?;
        (scale <= 18).then_some(Number { mantissa, scale })
    }

    fn literal(&mut self) -> Option<Value<'a>> {
        match self.u8()? {
            0 => self.str().map(Value::Text),
            1 => self.number().map(Value::Number),
            2 => match self.u8()? {
                0 => Some(Value::Bool(false)),
                1 => Some(Value::Bool(true)),
                _ => None,
            },
            _ => None,
        }
    }

    fn instr(&mut self) -> Option<Instr<'a>> {
        Some(match self.u8()? {
            op::AND => Instr::And,
            op::OR => Instr::Or,
            op::NOT => Instr::Not,
            op::TOOL_EQ => Instr::ToolEq(self.str()?),
            op::TOOL_IN => Instr::ToolIn(self.set()?),
            op::RISK => Instr::Risk(self.cmp()?, *Risk::ALL.get(usize::from(self.u8()?))?),
            op::RATE => {
                let window = Window::NAMES.get(usize::from(self.u8()?))?.1;
                Instr::Rate(window, self.cmp()?, u32::from_le_bytes(self.array()?))
            }
            op::LABEL => {
                let arg = match self.u8()? {
                    0 => None,
                    1 => Some(self.str()?),
                    _ => return None,
                };
                Instr::Label(arg, Labels::NAMES.get(usize::from(self.u8()?))?.1)
            }
            op::EQ => Instr::Eq(self.field()?, self.literal()?),
            op::ORD => Instr::Ord(self.field()?, self.cmp()?, self.number()?),
            op::IN => Instr::In(self.field()?, self.set()?),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
struct Strs<'a> {
    rest: Reader<'a>,
    n: u8,
}

impl<'a> Strs<'a> {
    fn iter(mut self) -> impl Iterator<Item = &'a str> {
        core::iter::from_fn(move || {
            self.n = self.n.checked_sub(1)?;
            self.rest.str()
        })
    }
}

#[derive(Clone, Copy)]
enum Set<'a> {
    Named(&'a str),
    Literal(Strs<'a>),
}

impl Set<'_> {
    fn contains(self, item: &str, ignore_case: bool, env: &dyn Env) -> Tri {
        match self {
            Self::Named(list) => Tri::of(env.list_contains(list, item, ignore_case)),
            Self::Literal(items) => Tri::of(Some(items.iter().any(|s| same(s, item, ignore_case)))),
        }
    }
}

fn same(a: &str, b: &str, ignore_case: bool) -> bool {
    if ignore_case {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

#[derive(Clone, Copy)]
struct Field<'a> {
    name: &'a str,
    domain: bool,
}

#[derive(Clone, Copy)]
enum Instr<'a> {
    And,
    Or,
    Not,
    ToolEq(&'a str),
    ToolIn(Set<'a>),
    Risk(Cmp, Risk),
    Rate(Window, Cmp, u32),
    Label(Option<&'a str>, Labels),
    Eq(Field<'a>, Value<'a>),
    Ord(Field<'a>, Cmp, Number),
    In(Field<'a>, Set<'a>),
}

fn arg<'r>(req: &Request<'r>, name: &str) -> Option<&'r Arg<'r>> {
    req.args.iter().find(|a| a.name == name)
}

/// Aplica `test` ao valor do campo. Argumento que a ferramenta não tem é
/// falso; domínio que não se consegue ler é "talvez".
fn with_field(req: &Request<'_>, field: Field<'_>, test: impl FnOnce(Value<'_>) -> Tri) -> Tri {
    match arg(req, field.name).map(|a| a.value) {
        None => Tri::No,
        Some(v) if !field.domain => test(v),
        Some(Value::Text(s)) => domain(s).map_or(Tri::Maybe, |d| test(Value::Text(d))),
        Some(_) => Tri::Maybe,
    }
}

impl Instr<'_> {
    /// Valor de um átomo.
    fn atom(self, req: &Request<'_>, env: &dyn Env) -> Tri {
        match self {
            Self::And | Self::Or | Self::Not => Tri::Maybe,
            Self::ToolEq(t) => Tri::of(Some(req.tool == t)),
            Self::ToolIn(set) => set.contains(req.tool, false, env),
            Self::Risk(cmp, r) => Tri::of(Some(cmp.test(req.risk, r))),
            Self::Rate(window, cmp, n) => Tri::of(env.rate(window).map(|have| cmp.test(have, n))),
            Self::Label(name, label) => {
                let labels = match name {
                    None => Some(req.args.iter().fold(req.context, |l, a| l.union(a.labels))),
                    Some(n) => arg(req, n).map(|a| a.labels.union(req.context)),
                };
                Tri::of(Some(labels.is_some_and(|l| l.contains(label))))
            }
            Self::Eq(field, want) => with_field(req, field, |have| match (have, want) {
                (Value::Text(a), Value::Text(b)) => Tri::of(Some(same(a, b, field.domain))),
                (Value::Number(a), Value::Number(b)) => Tri::of(Some(scaled(a, b) == scaled(b, a))),
                (Value::Bool(a), Value::Bool(b)) => Tri::of(Some(a == b)),
                _ => Tri::Maybe,
            }),
            Self::Ord(field, cmp, want) => with_field(req, field, |have| match have {
                Value::Number(a) if a.scale <= 18 => {
                    Tri::of(Some(cmp.test(scaled(a, want), scaled(want, a))))
                }
                _ => Tri::Maybe,
            }),
            Self::In(field, set) => with_field(req, field, |have| match have {
                Value::Text(s) => set.contains(s, field.domain, env),
                _ => Tri::Maybe,
            }),
        }
    }
}

/// `a` na escala de `a` e `b` juntas. Com escalas até 18, cabe em `i128`.
fn scaled(a: Number, b: Number) -> i128 {
    i128::from(a.mantissa).saturating_mul(10i128.saturating_pow(u32::from(b.scale)))
}

/// O domínio de um endereço de e-mail ou de uma URL `http(s)`. `None` no que
/// for ambíguo (usuário na URL, `\`, `%`, lista de endereços, não ASCII):
/// quem chama trata como "talvez".
#[must_use]
pub fn domain(text: &str) -> Option<&str> {
    let url = ["https://", "http://"].iter().find_map(|scheme| {
        let head = text.get(..scheme.len())?;
        head.eq_ignore_ascii_case(scheme)
            .then(|| &text[scheme.len()..])
    });
    let host = if let Some(rest) = url {
        let authority = rest.split(['/', '?', '#']).next()?;
        match authority.split_once(':') {
            Some((host, port)) if port.parse::<u16>().is_ok() => host,
            Some(_) => return None,
            None => authority,
        }
    } else {
        let (user, host) = text.split_once('@')?;
        let ok = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
        if user.is_empty() || !user.chars().all(ok) {
            return None;
        }
        host
    };
    let host = host.strip_suffix('.').unwrap_or(host);
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    (host.len() <= 253 && host.split('.').all(label)).then_some(host)
}

/// O binário não é uma política.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invalid;

/// Uma regra carregada.
#[derive(Clone, Copy)]
pub struct Rule<'a> {
    /// Nome, o motivo mostrado ao usuário.
    pub name: &'a str,
    /// O que ela exige.
    pub decision: Decision,
    /// Aviso da regra, ou vazio.
    pub warn: &'a str,
    show: Strs<'a>,
    code: Reader<'a>,
}

impl<'a> Rule<'a> {
    fn read(r: &mut Reader<'a>) -> Option<Self> {
        let name = r.str()?;
        let decision = match r.u8()? {
            1 => Decision::ConfirmScreen,
            2 => Decision::ConfirmPhysical,
            3 => Decision::Deny,
            _ => return None,
        };
        let warn = r.str()?;
        let show = r.strs()?;
        let len = usize::from(u16::from_le_bytes(r.array()?));
        let code = Reader(r.take(len)?);
        let mut depth = 0usize;
        let mut c = code;
        while !c.0.is_empty() {
            depth = match c.instr()? {
                Instr::And | Instr::Or => depth.checked_sub(2)? + 1,
                Instr::Not => depth.checked_sub(1)? + 1,
                _ => depth + 1,
            };
            if depth > STACK {
                return None;
            }
        }
        (depth == 1).then_some(Self {
            name,
            decision,
            warn,
            show,
            code,
        })
    }

    /// O que a confirmação deve mostrar: nomes de argumentos e `provenance`.
    pub fn show(&self) -> impl Iterator<Item = &'a str> {
        self.show.iter()
    }

    /// `true` se a condição não é falsa.
    #[must_use]
    pub fn applies(&self, req: &Request<'_>, env: &dyn Env) -> bool {
        let mut stack = [Tri::Maybe; STACK];
        let mut top = 0;
        let mut code = self.code;
        while let Some(instr) = code.instr() {
            let value = match instr {
                Instr::And | Instr::Or => {
                    top -= 2;
                    let (a, b) = (stack[top], stack[top + 1]);
                    if matches!(instr, Instr::And) {
                        a.min(b)
                    } else {
                        a.max(b)
                    }
                }
                Instr::Not => {
                    top -= 1;
                    stack[top].not()
                }
                atom => atom.atom(req, env),
            };
            stack[top] = value;
            top += 1;
        }
        stack[0] != Tri::No
    }
}

/// Uma política conferida, sobre os bytes compilados.
#[derive(Clone, Copy)]
pub struct Policy<'a> {
    rules: Reader<'a>,
    count: u8,
}

impl<'a> Policy<'a> {
    /// Confere o binário inteiro.
    ///
    /// # Errors
    ///
    /// [`Invalid`] em qualquer byte fora do formato ou dos limites.
    pub fn load(bytes: &'a [u8]) -> Result<Self, Invalid> {
        let mut r = Reader(bytes);
        if bytes.len() > MAX_BINARY || r.take(MAGIC.len()) != Some(MAGIC) {
            return Err(Invalid);
        }
        let count = r.u8().ok_or(Invalid)?;
        let rules = r;
        for _ in 0..count {
            Rule::read(&mut r).ok_or(Invalid)?;
        }
        if usize::from(count) > MAX_RULES || !r.0.is_empty() {
            return Err(Invalid);
        }
        Ok(Self { rules, count })
    }

    /// Todas as regras, na ordem do texto.
    pub fn rules(&self) -> impl Iterator<Item = Rule<'a>> {
        let mut r = self.rules;
        (0..self.count).map_while(move |_| Rule::read(&mut r))
    }

    /// As regras que valem para o pedido.
    pub fn matches(&self, req: &Request<'_>, env: &dyn Env) -> impl Iterator<Item = Rule<'a>> {
        self.rules().filter(move |rule| rule.applies(req, env))
    }

    /// A decisão mais severa entre as regras que valem.
    #[must_use]
    pub fn evaluate(&self, req: &Request<'_>, env: &dyn Env) -> Decision {
        self.matches(req, env)
            .map(|rule| rule.decision)
            .max()
            .unwrap_or(Decision::Allow)
    }
}
