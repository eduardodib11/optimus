//! `policyd` (T-835; ADR 0086): decide se um passo da IA pode acontecer. Aqui
//! fica tudo o que não toca no kernel, testado no host.
//!
//! Antes de um passo R2 ou R3, o `ai-exec` pede uma autorização
//! ([`Core::authorize`]). O serviço que executa a ferramenta a resgata
//! ([`Core::redeem`]) com o hash dos argumentos que recebeu. Ela vale uma vez,
//! por [`TTL_NS`], para uma ferramenta, uns argumentos e um serviço: com o
//! `ai-exec` tomado, ainda assim nada R3 acontece sem o usuário responder na
//! Faixa de Confiança, com os argumentos reais à vista.
//!
//! Falha fechada: o que não dá para conferir, mostrar ou registrar é negado.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod args;
pub mod journal;
mod names;
mod summary;
pub mod user;

use args::Args;
pub use args::args_hash;
use catalogo::{Ferramenta, Risco};
pub use names::MAX_MOVED;
use names::{Names, Path};
use opl::{Decision, Env, Labels, Policy, Request, Risk, Value};
pub use summary::MAX_SUMMARY;
use summary::Summary;
use user::{Lists, Rules, User};

/// Quanto uma autorização vale, contado da decisão.
pub const TTL_NS: u64 = 60_000_000_000;
/// Autorizações vivas ao mesmo tempo.
pub const MAX_GRANTS: usize = 8;
/// Confirmações por pedido do usuário.
pub const MAX_PER_REQUEST: usize = 3;
/// Confirmações por hora, somando todos os pedidos.
pub const MAX_PER_HOUR: usize = 20;
/// Uma hora.
pub const HOUR_NS: u64 = 3_600_000_000_000;
/// O que a Faixa diz ao usuário quando um pedido passa dos tetos (ADR 0086,
/// item 8).
pub const ALERT: &str = "A IA pediu confirmações demais. As que passam do limite são negadas.";
/// Bytes de argumentos que o contrato aceita.
pub const MAX_ARGS: usize = 3584;
/// Bytes de uma regra proposta que o contrato aceita.
pub const MAX_RULE: usize = 640;
/// Como a proposta de uma regra aparece no registro.
pub const PROPOSE: &str = "policy.propose";

/// As regras de fábrica, compiladas de `data/policy/fabrica.opl`.
static FACTORY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fabrica.bin"));

/// As regras de fábrica.
///
/// # Panics
/// Se o binário que o build gerou não carregar: sem regras não há `policyd`.
#[must_use]
pub fn factory() -> Policy<'static> {
    Policy::load(FACTORY).expect("o build gera regras válidas")
}

/// Por que um passo não acontece, com os valores de `Denial` no contrato.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Denial {
    /// A ferramenta não está no catálogo.
    UnknownTool,
    /// Argumentos ou etiquetas fora do contrato da ferramenta.
    BadArgs,
    /// Uma regra nega.
    Rule,
    /// O usuário recusou.
    User,
    /// Passou das confirmações por pedido ou por hora.
    Limit,
    /// Sem Faixa de Confiança, ou o resumo não cabe nela.
    NoDisplay,
    /// O registro de auditoria não confirmou.
    NoAudit,
    /// Outra confirmação aberta, autorizações demais ou sem número sorteado.
    Busy,
    /// Autorização inexistente, vencida ou de outro serviço.
    BadRequest,
    /// O usuário aceitou a regra e ela não foi gravada.
    NotSaved,
}

/// O que vai para `/data/policy` com o sim do usuário (ADR 0105).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// Um item de `known_domains`.
    Domain,
    /// Uma regra de `regras.opl`.
    Rule,
}

/// Uma linha a acrescentar.
#[derive(Clone, Copy)]
pub struct Addition {
    /// Em que arquivo.
    pub what: What,
    bytes: [u8; MAX_RULE],
    len: usize,
}

impl Addition {
    /// `None` se `text` não cabe.
    #[must_use]
    pub fn new(what: What, text: &str) -> Option<Self> {
        let mut bytes = [0; MAX_RULE];
        bytes
            .get_mut(..text.len())?
            .copy_from_slice(text.as_bytes());
        let len = text.len();
        Some(Self { what, bytes, len })
    }

    /// O domínio, em minúsculas, ou a regra.
    #[must_use]
    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

/// Uma regra que o `ai-exec` quer acrescentar.
#[derive(Clone, Copy, Debug)]
pub struct Proposal<'a> {
    /// O badge de quem pede.
    pub caller: u64,
    /// O pedido do usuário.
    pub request: u64,
    /// O texto em OPL.
    pub rule: &'a str,
    /// A origem dele; zero vale `External`.
    pub origin: u8,
}

/// Um passo que o `ai-exec` quer dar.
#[derive(Clone, Copy, Debug)]
pub struct Step<'a> {
    /// O badge de quem pede.
    pub caller: u64,
    /// O pedido do usuário a que o passo pertence.
    pub request: u64,
    /// Nome da ferramenta.
    pub tool: &'a str,
    /// Corpo do pedido da ferramenta, com `auth` em zero.
    pub args: &'a [u8],
    /// Uma etiqueta por argumento do plano.
    pub labels: &'a [u8],
    /// Etiqueta do contexto.
    pub context: u8,
}

/// O que fazer com um passo que não foi negado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// R0 ou R1: não há o que resgatar.
    Free,
    /// Autorizado, com este número.
    Granted(u64),
    /// O número só vale depois de o usuário confirmar [`Core::summary`].
    Confirm(u64),
}

/// A decisão que vai para o registro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Passo R0 ou R1.
    Free,
    /// Vai perguntar ao usuário.
    Asked,
    /// Autorizado.
    Granted,
    /// Negado.
    Denied(Denial),
    /// Alguém tentou resgatar uma autorização com outros argumentos, outra
    /// ferramenta, outro serviço ou fora do prazo. O registro leva o que
    /// chegou no resgate.
    Misused,
}

/// Um registro de auditoria (ADR 0086, item 9).
#[derive(Clone, Copy, Debug)]
pub struct Record<'a> {
    /// O badge de quem pediu.
    pub caller: u64,
    /// O pedido do usuário.
    pub request: u64,
    /// Nome da ferramenta, como veio.
    pub tool: &'a str,
    /// A decisão.
    pub verdict: Verdict,
    /// As etiquetas somadas.
    pub labels: Labels,
    /// BLAKE3 dos argumentos.
    pub hash: [u8; 32],
    /// O resumo sem conteúdo de arquivo, ou vazio se não há.
    pub summary: &'a str,
}

/// Onde as decisões são gravadas.
pub trait Audit {
    /// Grava `r`; `true` só com o registro confirmado.
    fn record(&mut self, r: &Record<'_>) -> bool;
}

/// O que um passo tem com os nomes dos arquivos (ADR 0100, item 3).
#[derive(Clone, Copy)]
enum Touch {
    Nothing,
    /// Muda o que estes caminhos querem dizer.
    Renames([Path; 2]),
    /// Muda a pasta inteira.
    Reverts,
    /// O usuário confirma este caminho, perguntado neste instante.
    Confirms(Path, u64),
}

impl Touch {
    fn of(now: u64, tool: &Ferramenta, args: &Args<'_>) -> Self {
        let path = |name| match args.get(name).map(|a| a.value) {
            Some(Value::Text(t)) => Some(Path::new(t)),
            _ => None,
        };
        match (tool.nome, path("path"), path("from"), path("to")) {
            ("files.move", _, Some(from), Some(to)) => Self::Renames([from, to]),
            ("files.trash" | "files.write", Some(path), ..) => {
                Self::Renames([path, Path::new(names::TRASH)])
            }
            ("files.undo", ..) => Self::Reverts,
            (_, Some(path), ..) if tool.risco == Risco::R3 => Self::Confirms(path, now),
            _ => Self::Nothing,
        }
    }
}

/// O domínio que o sim de uma `web.fetch` guarda (ADR 0090, item 5): um que
/// não está na lista, se ela carregou e ainda cabe mais um. Uma URL que leva
/// dado `LOCAL` não guarda: o usuário tem de vê-la sem nada a menos.
fn new_site(tool: &str, args: &Args<'_>, user: &User<'_>) -> Option<Addition> {
    let Value::Text(url) = args.get("url")?.value else {
        return None;
    };
    let domain = opl::domain(url)?;
    let lists = user.lists?;
    let room = lists.len() + user::KNOWN.len() + domain.len() + 3 <= user::MAX_FILE;
    let unknown = Lists(Some(lists)).list_contains(user::KNOWN, domain, true) == Some(false);
    if tool != "web.fetch" || args.taint.contains(Labels::LOCAL) || !room || !unknown {
        return None;
    }
    let mut site = Addition::new(What::Domain, domain)?;
    site.bytes.make_ascii_lowercase();
    Some(site)
}

/// Um passo já conferido.
#[derive(Clone, Copy)]
struct Bound {
    auth: u64,
    caller: u64,
    request: u64,
    tool: &'static str,
    hash: [u8; 32],
    labels: Labels,
    touch: Touch,
    /// O que o sim grava em `/data/policy`.
    adds: Option<Addition>,
    /// O que o usuário vê e o que fica no registro.
    summary: Summary,
    log: Summary,
}

impl Bound {
    fn record(&self, verdict: Verdict, audit: &mut dyn Audit) -> bool {
        audit.record(&Record {
            caller: self.caller,
            request: self.request,
            tool: self.tool,
            verdict,
            labels: self.labels,
            hash: self.hash,
            summary: self.log.text(),
        })
    }
}

/// Uma autorização viva.
#[derive(Clone, Copy)]
struct Grant {
    auth: u64,
    caller: u64,
    request: u64,
    tool: &'static str,
    hash: [u8; 32],
    labels: Labels,
    touch: Touch,
    until: u64,
}

/// A confirmação na Faixa: aberta (`denied` vazio) ou recusada e ainda não
/// lida.
struct Waiting {
    step: Bound,
    denied: Option<Denial>,
}

/// Uma confirmação já pedida, para os tetos.
#[derive(Clone, Copy)]
struct Asked {
    at: u64,
    caller: u64,
    request: u64,
}

/// O que o usuário aceitou e ainda falta gravar.
#[derive(Clone, Copy)]
struct Accepted {
    auth: u64,
    caller: u64,
    until: u64,
    adds: Addition,
}

/// O estado do `policyd`.
pub struct Core<'p> {
    policy: Policy<'p>,
    grants: [Option<Grant>; MAX_GRANTS],
    waiting: Option<Waiting>,
    /// As últimas confirmações, em círculo a partir de `next`.
    asked: [Option<Asked>; MAX_PER_HOUR],
    next: usize,
    /// Um pedido passou do teto e o usuário ainda não foi avisado.
    limited: bool,
    /// O último aviso.
    alerted: Option<u64>,
    names: Names,
    /// Um só: há uma confirmação por vez, e o `status` o leva em seguida.
    accepted: Option<Accepted>,
}

impl<'p> Core<'p> {
    /// O estado inicial, com as regras de fábrica `policy`.
    #[must_use]
    pub const fn new(policy: Policy<'p>) -> Self {
        Self {
            policy,
            grants: [None; MAX_GRANTS],
            waiting: None,
            asked: [None; MAX_PER_HOUR],
            next: 0,
            limited: false,
            alerted: None,
            names: Names::new(),
            accepted: None,
        }
    }

    /// Decide o passo `step`, com as regras e listas `user`. `auth` é um
    /// número sorteado agora pelo gerador do kernel (zero: não houve sorteio).
    /// A decisão é gravada em `audit` antes de a resposta existir.
    ///
    /// # Errors
    /// O motivo da negativa.
    pub fn authorize(
        &mut self,
        now: u64,
        step: &Step<'_>,
        auth: u64,
        user: &User<'_>,
        audit: &mut dyn Audit,
    ) -> Result<Outcome, Denial> {
        let known = catalogo::ferramenta(step.tool);
        let hash = args::record_hash(known, step.args);
        let checked = known.ok_or(Denial::UnknownTool).and_then(|tool| {
            Labels::from_bits(step.context)
                .and_then(|context| args::decode(tool, step.args, step.labels, context))
                .filter(|args| summary::legible(tool.nome, args))
                .map(|args| (tool, args))
                .ok_or(Denial::BadArgs)
        });
        let (tool, args) = match checked {
            Ok(c) => c,
            Err(denial) => {
                audit.record(&Record {
                    caller: step.caller,
                    request: step.request,
                    tool: step.tool,
                    verdict: Verdict::Denied(denial),
                    labels: Labels::NONE,
                    hash,
                    summary: "",
                });
                return Err(denial);
            }
        };
        let mut bound = Bound {
            auth,
            caller: step.caller,
            request: step.request,
            tool: tool.nome,
            hash,
            labels: args.taint,
            touch: Touch::of(now, tool, &args),
            adds: None,
            summary: Summary::EMPTY,
            log: Summary::EMPTY,
        };
        let verdict = self.decide(now, step, tool, &args, user, &mut bound);
        if verdict == Err(Denial::Limit) {
            self.over_limit(now);
        }
        let recorded = bound.record(
            match verdict {
                Ok(Outcome::Free) => Verdict::Free,
                Ok(Outcome::Granted(_)) => Verdict::Granted,
                Ok(Outcome::Confirm(_)) => Verdict::Asked,
                Err(d) => Verdict::Denied(d),
            },
            audit,
        );
        match verdict? {
            // R0 e R1 seguem sem o registro (ADR 0086, item 10).
            Outcome::Free => {}
            _ if !recorded => return Err(Denial::NoAudit),
            Outcome::Granted(_) => self.grant(now, &bound)?,
            Outcome::Confirm(_) => self.ask(now, &bound),
        }
        verdict
    }

    /// Abre a confirmação de `step` e a conta nos tetos.
    fn ask(&mut self, now: u64, step: &Bound) {
        self.asked[self.next] = Some(Asked {
            at: now,
            caller: step.caller,
            request: step.request,
        });
        self.next = (self.next + 1) % MAX_PER_HOUR;
        self.waiting = Some(Waiting {
            step: *step,
            denied: None,
        });
    }

    fn over_limit(&mut self, now: u64) {
        let quiet = |at: u64| now < at.saturating_add(HOUR_NS);
        self.limited |= !self.alerted.is_some_and(quiet);
    }

    /// `auth` pode numerar um pedido novo? Zero nunca é um número válido, um
    /// repetido trocaria a autorização de outro passo, e a confirmação aberta
    /// tem a vaga dela guardada.
    fn numbered(&self, now: u64, auth: u64) -> Result<(), Denial> {
        let taken = self.grants.iter().flatten().any(|g| g.auth == auth)
            || self.waiting.as_ref().is_some_and(|w| w.step.auth == auth);
        let live = self.grants.iter().flatten().filter(|g| now < g.until);
        if auth == 0 || taken || live.count() + usize::from(self.open()) >= MAX_GRANTS {
            return Err(Denial::Busy);
        }
        Ok(())
    }

    /// Cabe mais uma confirmação deste pedido?
    fn room(&self, now: u64, caller: u64, request: u64) -> Result<(), Denial> {
        if self.open() {
            return Err(Denial::Busy);
        }
        let asked = || self.asked.iter().flatten();
        let mine = asked().filter(|a| (a.caller, a.request) == (caller, request));
        let hour = asked().filter(|a| now < a.at.saturating_add(HOUR_NS));
        if mine.count() >= MAX_PER_REQUEST || hour.count() >= MAX_PER_HOUR {
            return Err(Denial::Limit);
        }
        Ok(())
    }

    /// Pergunta ao usuário se a regra `p` entra nas dele (ADR 0105, item 4).
    /// `accepts` diz se ela pode entrar (ver [`user::Buffers::accepts`]).
    ///
    /// # Errors
    /// O motivo da negativa.
    pub fn propose(
        &mut self,
        now: u64,
        p: &Proposal<'_>,
        auth: u64,
        accepts: bool,
        audit: &mut dyn Audit,
    ) -> Result<(), Denial> {
        let labels = Labels::from_bits(p.origin)
            .filter(|l| *l != Labels::NONE)
            .unwrap_or(Labels::EXTERNAL);
        let adds = Addition::new(What::Rule, p.rule).filter(|_| accepts);
        let summary = summary::proposal(p.rule, labels);
        let verdict = adds
            .ok_or(Denial::BadArgs)
            .and_then(|_| self.numbered(now, auth))
            .and_then(|()| self.room(now, p.caller, p.request))
            .and_then(|()| summary.ok_or(Denial::NoDisplay));
        if verdict.err() == Some(Denial::Limit) {
            self.over_limit(now);
        }
        let mut bound = Bound {
            auth,
            caller: p.caller,
            request: p.request,
            tool: PROPOSE,
            hash: args::record_hash(None, p.rule.as_bytes()),
            labels,
            touch: Touch::Nothing,
            adds,
            summary: Summary::EMPTY,
            log: Summary::EMPTY,
        };
        if let Ok(summary) = verdict {
            (bound.summary, bound.log) = (summary, summary);
        }
        let asked = verdict.map_or_else(Verdict::Denied, |_| Verdict::Asked);
        let recorded = bound.record(asked, audit);
        verdict?;
        if !recorded {
            return Err(Denial::NoAudit);
        }
        self.ask(now, &bound);
        Ok(())
    }

    /// O que o usuário aceitou no pedido `auth` de `caller`, para gravar. Uma
    /// vez só.
    pub fn accepted(&mut self, now: u64, caller: u64, auth: u64) -> Option<Addition> {
        let mine = |a: &Accepted| (a.caller, a.auth) == (caller, auth) && now < a.until;
        let taken = self.accepted.filter(mine)?;
        self.accepted = None;
        Some(taken.adds)
    }

    /// A classe de base e as regras, a mais severa; e se há como atender. Com
    /// as regras do usuário sem carregar, nada R2 ou R3 passa (ADR 0099).
    fn decide(
        &self,
        now: u64,
        step: &Step<'_>,
        tool: &'static Ferramenta,
        args: &Args<'_>,
        user: &User<'_>,
        bound: &mut Bound,
    ) -> Result<Outcome, Denial> {
        let external = args.taint.contains(Labels::EXTERNAL);
        let (risk, name, base) = match tool.risco {
            Risco::R0 => (Risk::R0, "R0", Decision::Allow),
            Risco::R1 => (Risk::R1, "R1", Decision::Allow),
            Risco::R2 if external => (Risk::R2, "R2", Decision::ConfirmScreen),
            Risco::R2 => (Risk::R2, "R2", Decision::Allow),
            Risco::R3 => (Risk::R3, "R3", Decision::ConfirmPhysical),
        };
        let request = Request {
            tool: tool.nome,
            risk,
            args: args.plan(),
            context: args.context,
        };
        let state = Lists(user.lists);
        let mine = match user.rules {
            Rules::Loaded(policy) => Some(policy),
            Rules::Absent => None,
            Rules::Broken if matches!(risk, Risk::R0 | Risk::R1) => None,
            Rules::Broken => return Err(Denial::Rule),
        };
        let theirs = mine.map_or(Decision::Allow, |p| p.evaluate(&request, &state));
        let factory = self.policy.evaluate(&request, &state);
        let decision = base.max(factory).max(theirs);
        if decision == Decision::Deny {
            return Err(Denial::Rule);
        }
        if decision == Decision::Allow && matches!(risk, Risk::R0 | Risk::R1) {
            return Ok(Outcome::Free);
        }
        let hour_ago = now.saturating_sub(HOUR_NS).saturating_add(1);
        let renamed =
            matches!(&bound.touch, Touch::Confirms(p, _) if self.names.since(hour_ago, p));
        let warns = || {
            let theirs = mine.iter().flat_map(|p| p.matches(&request, &state));
            let factory = self.policy.matches(&request, &state);
            let rules = factory.chain(theirs).map(|r| r.warn);
            rules.chain(renamed.then_some(names::WARNING))
        };
        let build = |reader| summary::build(tool.nome, name, args, reader, warns);
        // O sim guarda o site, se a Faixa consegue dizer isso (ADR 0105).
        let site = new_site(tool.nome, args, user).filter(|_| decision != Decision::Allow);
        let keeping = site.zip(site.and_then(|_| build(summary::Reader::Keeping)));
        bound.adds = keeping.map(|(s, _)| s);
        let summary = keeping
            .map(|(_, text)| text)
            .or_else(|| build(summary::Reader::User));
        bound.log = build(summary::Reader::Log).unwrap_or(Summary::EMPTY);
        bound.summary = summary.unwrap_or(Summary::EMPTY);
        self.numbered(now, bound.auth)?;
        // As duas confirmações, na tela e física, são na Faixa (item 4).
        if decision == Decision::Allow {
            return Ok(Outcome::Granted(bound.auth));
        }
        self.room(now, step.caller, step.request)?;
        if summary.is_none() {
            return Err(Denial::NoDisplay);
        }
        Ok(Outcome::Confirm(bound.auth))
    }

    /// Há uma confirmação sem resposta?
    #[must_use]
    pub fn open(&self) -> bool {
        self.waiting.as_ref().is_some_and(|w| w.denied.is_none())
    }

    /// Há autorização que ainda pode ser resgatada?
    #[must_use]
    pub fn live(&self, now: u64) -> bool {
        self.grants.iter().flatten().any(|g| now < g.until)
    }

    /// O resumo da confirmação aberta.
    #[must_use]
    pub fn summary(&self) -> Option<&str> {
        let w = self.waiting.as_ref().filter(|w| w.denied.is_none())?;
        Some(w.step.summary.text())
    }

    /// A Faixa respondeu à confirmação aberta (ou se perdeu). Sem uma aberta,
    /// não faz nada.
    pub fn answered(&mut self, now: u64, answer: Result<(), Denial>, audit: &mut dyn Audit) {
        let Some(step) = self
            .waiting
            .as_ref()
            .filter(|w| w.denied.is_none())
            .map(|w| w.step)
        else {
            return;
        };
        let verdict = answer.map_or_else(Verdict::Denied, |()| Verdict::Granted);
        let recorded = step.record(verdict, audit);
        let done = answer.and_then(|()| {
            if !recorded {
                return Err(Denial::NoAudit);
            }
            // Uma regra não se resgata: é o próprio `policyd` que a grava.
            if step.tool != PROPOSE {
                self.grant(now, &step)?;
            }
            self.accepted = step.adds.map(|adds| Accepted {
                auth: step.auth,
                caller: step.caller,
                until: now.saturating_add(TTL_NS),
                adds,
            });
            Ok(())
        });
        self.waiting = done.err().map(|denial| Waiting {
            step,
            denied: Some(denial),
        });
    }

    /// A Faixa não chegou a mostrar a confirmação aberta: nega e devolve a
    /// pergunta aos tetos, que contam as que o usuário viu.
    pub fn not_shown(&mut self, now: u64, audit: &mut dyn Audit) {
        if self.open() {
            // Com uma aberta não entra outra: a última pergunta é a dela.
            self.next = (self.next + MAX_PER_HOUR - 1) % MAX_PER_HOUR;
            self.asked[self.next] = None;
            self.answered(now, Err(Denial::NoDisplay), audit);
        }
    }

    /// Quem pediu não recebeu o número `auth` e não tem como usá-lo: ele morre.
    /// `true` se a pergunta está aberta e tem de sair da Faixa.
    pub fn abandon(&mut self, now: u64, auth: u64, audit: &mut dyn Audit) -> bool {
        for g in &mut self.grants {
            if g.is_some_and(|g| g.auth == auth) {
                *g = None;
            }
        }
        if self.accepted.is_some_and(|a| a.auth == auth) {
            self.accepted = None;
        }
        let open = self.waiting.as_ref().filter(|w| w.denied.is_none());
        let mine = open.is_some_and(|w| w.step.auth == auth);
        if mine {
            self.answered(now, Err(Denial::BadRequest), audit);
            self.waiting = None;
        }
        mine
    }

    /// Uma chamada de `caller` prova que as gerações antigas do serviço dele
    /// morreram (ADR 0034). `true` se havia uma pergunta delas aberta: já não
    /// há a quem responder, e ela tem de sair da Faixa.
    pub fn reap(&mut self, now: u64, caller: u64, audit: &mut dyn Audit) -> bool {
        const SERVICE: u64 = 0xFFFF_FFFF;
        let dead = self
            .waiting
            .as_ref()
            .map(|w| w.step)
            .filter(|s| s.caller != caller && s.caller & SERVICE == caller & SERVICE);
        dead.is_some_and(|s| self.abandon(now, s.auth, audit))
    }

    /// Falta avisar o usuário de que um pedido passou do teto? No máximo um
    /// aviso por hora: ele também ocupa a Faixa.
    #[must_use]
    pub const fn alert_due(&self) -> bool {
        self.limited
    }

    /// O aviso apareceu em `now`.
    pub const fn alerted(&mut self, now: u64) {
        (self.limited, self.alerted) = (false, Some(now));
    }

    fn grant(&mut self, now: u64, step: &Bound) -> Result<(), Denial> {
        let free = self
            .grants
            .iter_mut()
            .find(|g| g.is_none_or(|g| now >= g.until));
        *free.ok_or(Denial::Busy)? = Some(Grant {
            auth: step.auth,
            caller: step.caller,
            request: step.request,
            tool: step.tool,
            hash: step.hash,
            labels: step.labels,
            touch: step.touch,
            until: now.saturating_add(TTL_NS),
        });
        Ok(())
    }

    /// Como está a autorização `auth` de `caller`: `true` enquanto o usuário
    /// não responde, `false` quando ela já vale.
    ///
    /// # Errors
    /// O motivo da negativa, uma vez, ou [`Denial::BadRequest`].
    pub fn status(&mut self, now: u64, caller: u64, auth: u64) -> Result<bool, Denial> {
        let mine = |w: &Waiting| (w.step.caller, w.step.auth) == (caller, auth);
        if let Some(w) = self.waiting.as_ref().filter(|w| mine(w)) {
            let Some(denial) = w.denied else {
                return Ok(true);
            };
            self.waiting = None;
            return Err(denial);
        }
        let mut grants = self.grants.iter().flatten();
        grants
            .any(|g| (g.caller, g.auth) == (caller, auth) && now < g.until)
            .then_some(false)
            .ok_or(Denial::BadRequest)
    }

    /// O serviço que executa `tool` recebeu a autorização `auth` de `caller`,
    /// com argumentos de hash `hash`: pode agir? `true` uma vez só. Quem erra
    /// qualquer coisa com o número certo também o gasta, e isso vai para o
    /// registro. Um caminho que a IA mudou depois da pergunta já não é o que o
    /// usuário confirmou.
    pub fn redeem(
        &mut self,
        now: u64,
        auth: u64,
        tool: &str,
        hash: &[u8],
        caller: u64,
        audit: &mut dyn Audit,
    ) -> bool {
        let slot = self
            .grants
            .iter_mut()
            .find(|g| g.is_some_and(|g| g.auth == auth));
        let Some(g) = slot.and_then(Option::take) else {
            return false;
        };
        let stale = matches!(&g.touch, Touch::Confirms(p, asked) if !self.names.stands(*asked, p));
        let ok = !stale && now < g.until && g.tool == tool && g.hash == *hash && g.caller == caller;
        match g.touch {
            Touch::Renames(paths) if ok => {
                for path in paths {
                    self.names.changed(now, path);
                }
            }
            Touch::Reverts if ok => self.names.reverted(now),
            _ => {}
        }
        if !ok {
            // Negado de todo jeito: o registro aqui não decide nada.
            audit.record(&Record {
                caller,
                request: g.request,
                tool,
                verdict: Verdict::Misused,
                labels: g.labels,
                hash: hash.try_into().unwrap_or_default(),
                summary: "",
            });
        }
        ok
    }
}

#[cfg(test)]
mod tests;
