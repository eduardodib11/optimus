//! O serviço `policyd` (T-835; ADR 0086): serve `Policy@1` e `Redeem@1` e leva
//! as confirmações à Faixa de Confiança. As decisões estão na biblioteca
//! ([`policyd::Core`]); aqui ficam só o IPC, o sorteio do número e o relógio.
//!
//! Uma thread, sem heap. A resposta da Faixa é perguntada de tempos em tempos,
//! nunca esperada: um usuário que não responde não prende o serviço, e um
//! `displayd` que não atende o prende por [`CALL_NS`], no máximo.
//!
//! Cada decisão vai para o `auditd` antes da resposta (ADR 0086, item 10); o
//! que não autoriza nada e não pôde ser gravado espera na [`Journal`].
//!
//! As regras e listas do usuário são lidas de `/data/policy` a cada
//! `authorize` (ADR 0099), e gravadas no `status` do que o usuário aceitou
//! (ADR 0105). Só em chamadas do `ai-exec`: o `optfs` também chama o
//! `policyd`, para resgatar, e um esperando o outro nessa hora venceriam os
//! prazos.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod audit_cliente;
mod folder;
#[path = "../../fscli/src/fs_cliente.rs"]
mod fs_cliente;
#[allow(
    clippy::type_complexity,
    reason = "gerado: a tupla dos parâmetros de `authorize`"
)]
mod policy_servidor;
mod trusted_cliente;

use audit_cliente::AuditCliente;
use folder::PolicyDir;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::sync::Mutex;
use policy_servidor::{
    self as wire, Contexto, Denial, Despacho, Entrada, ID_POLICY, ID_REDEEM, Origin, RedeemError,
    Ticket,
};
use policyd::journal::{Journal, Sink};
use policyd::user::{Buffers, Fault, LISTS, RULES, User};
use policyd::{Addition, Audit, Core, Outcome, Proposal, Record, Step, Verdict, What, factory};
use trusted_cliente::{Answer, Kind, TrustedCliente};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Imagem de teste (`xtask test`, `OPTIMUS_KTEST_DEBUG`).
const TESTE: bool = option_env!("OPTIMUS_KTEST_DEBUG").is_some();
/// Corpo do maior pedido (`authorize`, 3696 bytes) com folga.
const BODY: usize = 3712;
/// Corpo da maior resposta (`Ticket`).
const ANSWER: usize = 16;
/// Prazo já vencido: o `recv` só pega o que está na fila.
const POLL: u64 = 1;
/// Quanto esperar no `Policy` antes de olhar o `Redeem`: sem autorização viva
/// um resgate só pode ser negado, e com uma viva ele não deve esperar.
const IDLE_NS: u64 = 100_000_000;
const LIVE_NS: u64 = 5_000_000;
/// De quanto em quanto tempo perguntar a resposta à Faixa.
const ASK_NS: u64 = 50_000_000;
/// Quanto esperar o `svcmgr` dar o endpoint da Faixa e o `displayd` atender: um
/// `displayd` parado não prende quem só quer resgatar.
const CONNECT_NS: u64 = 1_000_000_000;
const CALL_NS: u64 = 2_000_000_000;
/// De quanto em quanto tempo tentar um aviso que a Faixa não pôde mostrar.
const ALERT_NS: u64 = 30_000_000_000;
/// Quanto esperar o `auditd` confirmar um registro.
const AUDIT_NS: u64 = 3_000_000_000;
/// De quanto em quanto tempo tentar gravar o que está na fila, e quantos de
/// cada vez, para não atrasar quem pede.
const FLUSH_NS: u64 = 1_000_000_000;
const FLUSH_AT_ONCE: usize = 4;
/// Quanto esperar o `optfs` pelos dois arquivos do usuário.
const LOAD_NS: u64 = 2_000_000_000;
/// A versão menor de `optimus.policy` servida.
const MINOR: u16 = 1;

/// Os registros à espera: no estático, e não na pilha.
static JOURNAL: Mutex<Journal> = Mutex::new(Journal::new());
/// Os arquivos do usuário, pelo mesmo motivo.
static USER_FILES: Mutex<Buffers> = Mutex::new(Buffers::new());

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O endpoint do `auditd`, se está de pé.
fn auditor(s: &mut Session, ep: &mut Option<Handle>) -> Option<Handle> {
    if ep.is_none() {
        let until = ostd::time::now_ns().saturating_add(CONNECT_NS);
        let id = hash(b"optimus.audit.Audit@1");
        *ep = s.connect_svc_until(id, 0, until).ok().and_then(Result::ok);
    }
    *ep
}

/// O caminho até o `auditd`.
struct Wire<'a> {
    session: &'a mut Session,
    ep: &'a mut Option<Handle>,
}

impl Sink for Wire<'_> {
    fn append(&mut self, r: &Record<'_>, at: u64) -> bool {
        // A segunda volta é para um `auditd` que reiniciou: a ligação velha
        // foi revogada e o registro não saiu (T-862).
        for _ in 0..2 {
            let Some(ep) = auditor(self.session, self.ep) else {
                // Só na imagem de teste sem o `auditd` a serial faz as vezes dele.
                if TESTE {
                    ostd::debug::print_fmt(format_args!("policyd: {:?} {:?}", r.verdict, r.tool));
                }
                return TESTE;
            };
            let (verdict, reason) = match r.verdict {
                Verdict::Free => (audit_cliente::Verdict::Free, 0),
                Verdict::Asked => (audit_cliente::Verdict::Asked, 0),
                Verdict::Granted => (audit_cliente::Verdict::Granted, 0),
                Verdict::Denied(d) => (audit_cliente::Verdict::Denied, d as u8),
                Verdict::Misused => (audit_cliente::Verdict::Misused, 0),
            };
            let mut end = r.tool.len().min(63);
            while !r.tool.is_char_boundary(end) {
                end -= 1;
            }
            let client = AuditCliente {
                ep,
                prazo: ostd::time::now_ns().saturating_add(AUDIT_NS),
            };
            let answer = client.append(
                &mut self.session.buffer,
                at,
                r.caller,
                r.request,
                &r.tool[..end],
                verdict,
                reason,
                r.labels.bits(),
                &r.hash,
                r.summary,
            );
            match answer {
                Ok(done) => return done.is_ok(),
                // `auditd` vivo e lento: não se sabe se gravou.
                Err(Error::TimedOut) => return false,
                // O endpoint pode ser de uma instância morta.
                Err(_) => {
                    if let Some(old) = self.ep.take() {
                        let _ = ostd::cap::delete(old);
                    }
                }
            }
        }
        false
    }
}

/// O registro das decisões: o `auditd`, com a fila do que pode esperar.
struct Log<'a> {
    session: &'a mut Session,
    ep: &'a mut Option<Handle>,
}

impl Audit for Log<'_> {
    fn record(&mut self, r: &Record<'_>) -> bool {
        let mut wire = Wire {
            session: self.session,
            ep: self.ep,
        };
        JOURNAL.lock().record(r, ostd::time::now_ns(), &mut wire)
    }
}

/// `&mut Log` sobre os campos do serviço, sem prender o `core`.
macro_rules! log {
    ($svc:expr) => {
        &mut Log {
            session: &mut $svc.session,
            ep: &mut $svc.auditd,
        }
    };
}

/// Um número de autorização, ou zero, que nega, se o kernel não tem entropia.
fn draw() -> u64 {
    let mut bytes = [0; 8];
    match ostd::rand::secure_fill(&mut bytes) {
        Ok(()) => u64::from_le_bytes(bytes),
        Err(_) => 0,
    }
}

/// O motivo no contrato: os valores são os mesmos.
const fn denial(d: policyd::Denial) -> Denial {
    Denial(d as u8)
}

/// O endpoint da Faixa, se o `displayd` está de pé. Uma tentativa só: esperar
/// em laço, com a prioridade do `policyd`, não deixaria o `displayd` subir.
fn connect(s: &mut Session) -> Option<Handle> {
    let until = ostd::time::now_ns().saturating_add(CONNECT_NS);
    let id = hash(b"optimus.display.Trusted@1");
    s.connect_svc_until(id, 0, until).ok()?.ok()
}

/// O cliente da Faixa em `ep` para uma chamada.
fn faixa(ep: Handle) -> TrustedCliente {
    let prazo = ostd::time::now_ns().saturating_add(CALL_NS);
    TrustedCliente { ep, prazo }
}

/// O contrato de cada endpoint.
#[derive(Clone, Copy)]
enum Contract {
    Policy,
    Redeem,
}

/// O que a Faixa fez com um pedido.
enum Raised {
    /// Está mostrando, com este número.
    Shown(u32),
    /// Não vai mostrar: não há Faixa, ou ela recusou.
    Refused,
    /// O `displayd` não respondeu a tempo: pode mostrar ainda, sem que se saiba
    /// o número.
    Lost,
}

/// Abre um pedido na Faixa, ligando a ela se preciso.
fn raise(s: &mut Session, strip: &mut Option<Handle>, kind: Kind, text: &str) -> Raised {
    // A segunda volta é para um `displayd` que reiniciou.
    for _ in 0..2 {
        if strip.is_none() {
            *strip = connect(s);
        }
        let Some(ep) = *strip else {
            return Raised::Refused;
        };
        match faixa(ep).confirm(&mut s.buffer, kind, text) {
            Ok(shown) => return shown.map_or(Raised::Refused, Raised::Shown),
            Err(Error::TimedOut) => return Raised::Lost,
            Err(_) => unplug(strip),
        }
    }
    Raised::Refused
}

fn unplug(strip: &mut Option<Handle>) {
    if let Some(old) = strip.take() {
        let _ = ostd::cap::delete(old);
    }
}

/// O serviço em funcionamento.
struct Service {
    session: Session,
    core: Core<'static>,
    /// O endpoint da Faixa, ligado na primeira confirmação.
    strip: Option<Handle>,
    /// O do `auditd`, ligado no primeiro registro.
    auditd: Option<Handle>,
    /// A pasta das regras e listas do usuário.
    folder: Option<PolicyDir>,
    /// O defeito delas já dito na serial.
    fault: Option<Fault>,
    /// Quando tentar de novo gravar a fila.
    flush_at: u64,
    /// A pergunta aberta na Faixa.
    request: Option<u32>,
    /// A Faixa pode ter uma pergunta que já não vale: é preciso tirá-la antes
    /// de abrir outra.
    stale: bool,
    /// Quando falar de novo com a Faixa.
    ask_at: u64,
    /// Quando tentar de novo o aviso de que um pedido passou do teto.
    alert_at: u64,
    /// O número criado pelo pedido que está sendo atendido.
    fresh: Option<u64>,
}

impl Service {
    /// Mostra na Faixa a confirmação aberta no [`Core`]; se não dá, nega.
    fn show(&mut self) {
        if self.stale {
            self.withdraw();
        }
        let raised = match self.core.summary() {
            Some(text) if !self.stale => {
                raise(&mut self.session, &mut self.strip, Kind::Confirm, text)
            }
            _ => Raised::Refused,
        };
        let now = ostd::time::now_ns();
        match raised {
            Raised::Shown(id) => self.request = Some(id),
            Raised::Refused => self.core.not_shown(now, log!(self)),
            // O usuário ainda pode vê-la: conta para os tetos.
            Raised::Lost => {
                self.stale = true;
                let denied = Err(policyd::Denial::NoDisplay);
                self.core.answered(now, denied, log!(self));
                self.rest();
            }
        }
    }

    /// Tira da Faixa a pergunta deste serviço. Se o `displayd` não atende,
    /// [`Service::poll`] insiste.
    fn withdraw(&mut self) {
        self.request = None;
        self.stale = !self.clear(Kind::Confirm);
    }

    /// Tira da Faixa os pedidos `kind` deste serviço. `false`: o `displayd` não
    /// atendeu, e eles podem estar lá.
    fn clear(&mut self, kind: Kind) -> bool {
        let done = self
            .strip
            .map(|ep| faixa(ep).withdraw(&mut self.session.buffer, kind));
        match done {
            None | Some(Ok(_)) => true,
            Some(Err(Error::TimedOut)) => {
                self.rest();
                false
            }
            // Os pedidos morreram com o `displayd`.
            Some(Err(_)) => {
                unplug(&mut self.strip);
                true
            }
        }
    }

    /// Avisa o usuário de que um pedido passou do teto. A resposta não importa:
    /// o aviso anterior, lido ou não, sai antes de o novo entrar.
    fn warn(&mut self, now: u64) {
        self.alert_at = now.saturating_add(ALERT_NS);
        if !self.clear(Kind::Alert) {
            return;
        }
        let kind = Kind::Alert;
        match raise(&mut self.session, &mut self.strip, kind, policyd::ALERT) {
            Raised::Shown(_) => self.core.alerted(now),
            Raised::Refused => {}
            // Se aparecer depois, a próxima tentativa o tira antes.
            Raised::Lost => self.rest(),
        }
    }

    /// O `displayd` não atendeu: folga para os outros pedidos.
    fn rest(&mut self) {
        self.ask_at = ostd::time::now_ns().saturating_add(CALL_NS);
    }

    /// Grava um pouco do que está na fila.
    fn flush(&mut self, now: u64) {
        let mut journal = JOURNAL.lock();
        if journal.pending() {
            let mut wire = Wire {
                session: &mut self.session,
                ep: &mut self.auditd,
            };
            journal.flush(now, FLUSH_AT_ONCE, &mut wire);
        }
    }

    /// Fala com a Faixa, se já é hora: tira o que não vale, lê a resposta do
    /// usuário e avisa do teto.
    fn poll(&mut self) {
        let now = ostd::time::now_ns();
        if now >= self.flush_at {
            self.flush_at = now.saturating_add(FLUSH_NS);
            self.flush(now);
        }
        if now < self.ask_at {
            return;
        }
        self.ask_at = now.saturating_add(ASK_NS);
        if self.stale {
            self.withdraw();
        } else if self.core.alert_due() && now >= self.alert_at {
            // Antes da resposta: quem mantém uma pergunta aberta não adia o
            // aviso.
            self.warn(now);
        } else if let Some(id) = self.request {
            self.poll_answer(id);
        }
    }

    /// A resposta do pedido `id`. `None`: a Faixa o perdeu.
    fn answer(&mut self, id: u32) -> Option<Answer> {
        match faixa(self.strip?).answer(&mut self.session.buffer, id) {
            Ok(answer) => answer.ok(),
            Err(Error::TimedOut) => {
                self.rest();
                Some(Answer::Pending)
            }
            Err(_) => {
                unplug(&mut self.strip);
                None
            }
        }
    }

    /// Lê a resposta da confirmação. Uma que a Faixa perdeu conta como negada:
    /// não se pergunta de novo por conta própria.
    fn poll_answer(&mut self, id: u32) {
        let answer = match self.answer(id) {
            Some(Answer::Pending) => return,
            Some(Answer::Accepted) => Ok(()),
            Some(Answer::Refused) => Err(policyd::Denial::User),
            _ => Err(policyd::Denial::NoDisplay),
        };
        self.request = None;
        self.core.answered(ostd::time::now_ns(), answer, log!(self));
    }

    /// Atende um pedido de `ep`, se houver até `until`.
    fn turn(
        &mut self,
        contract: Contract,
        ep: Handle,
        reply: Handle,
        until: u64,
    ) -> Result<bool, Error> {
        let rec = match ipc::recv(ep, reply, until) {
            Ok(rec) => rec,
            Err(Error::TimedOut | Error::PeerClosed) => return Ok(false),
            Err(e) => return Err(e),
        };
        // Nenhum método recebe capabilities: as que vierem são soltas.
        let caps = self.session.buffer.get().caps;
        for h in caps.into_iter().take(usize::from(rec.msg.info.caps)) {
            let _ = ostd::cap::delete(Handle::from_raw(h));
        }
        let mut body = [0; BODY];
        let mut out = [0; ANSWER];
        let done = match ipc::copia(&mut self.session.buffer, &rec.msg, &mut body) {
            Ok(n) => {
                let call = Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &body[..n],
                    caps: &[],
                };
                self.dispatch(contract, &call, &mut out)
            }
            Err(_) => None,
        };
        let answer = match done {
            Some(d) => ipc::monta(&mut self.session.buffer, d.rotulo, &out[..d.corpo])?,
            None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
        };
        let sent = ipc::send(reply, &answer, 0);
        // Quem desistiu de esperar não sabe o número: nem a pergunta nem a
        // autorização servem a alguém.
        if let (Err(_), Some(auth)) = (sent, self.fresh.take())
            && self.core.abandon(ostd::time::now_ns(), auth, log!(self))
        {
            self.withdraw();
        }
        Ok(true)
    }

    /// Cada endpoint só atende o contrato dele: quem recebeu `Policy@1` não
    /// resgata.
    fn dispatch(
        &mut self,
        contract: Contract,
        call: &Entrada<'_>,
        out: &mut [u8],
    ) -> Option<Despacho> {
        match contract {
            Contract::Policy => wire::despacha_policy(self, MINOR, call, out, &mut []),
            Contract::Redeem => wire::despacha_redeem(self, MINOR, call, out, &mut []),
        }
    }
}

impl Service {
    /// O que é do usuário, lido agora para `buffers`.
    fn user<'a>(&mut self, buffers: &'a mut Buffers) -> User<'a> {
        let until = ostd::time::now_ns().saturating_add(LOAD_NS);
        let (user, fault) = match &mut self.folder {
            Some(dir) => buffers.load(&mut dir.reading(&mut self.session, until)),
            // Só a imagem de teste sem volume parte sem a pasta.
            None if TESTE => (User::NONE, None),
            None => {
                let reason = "sem a pasta /data/policy";
                (
                    User::BROKEN,
                    Some(Fault {
                        file: RULES,
                        line: 0,
                        reason,
                    }),
                )
            }
        };
        // Uma linha por defeito novo, e não uma por pedido.
        if fault != self.fault {
            self.fault = fault;
            if let Some(f) = fault {
                let effect = if f.file == LISTS {
                    "vale talvez"
                } else {
                    "R2 e R3 negados"
                };
                ostd::debug::print_fmt(format_args!("policyd: {}:{}: {effect}", f.file, f.line));
                ostd::debug::print_fmt(format_args!("policyd: {}", f.reason));
            }
        }
        user
    }
}

impl Service {
    /// A regra `rule` pode entrar nas do usuário?
    fn accepts(&mut self, rule: &str) -> bool {
        let until = ostd::time::now_ns().saturating_add(LOAD_NS);
        let Some(dir) = &mut self.folder else {
            return false;
        };
        let mut folder = dir.reading(&mut self.session, until);
        USER_FILES.lock().accepts(&mut folder, rule)
    }

    /// Grava em `/data/policy` o que o usuário aceitou.
    fn save(&mut self, add: &Addition) -> bool {
        let until = ostd::time::now_ns().saturating_add(LOAD_NS);
        let saved = self.folder.as_mut().is_some_and(|dir| {
            let mut folder = dir.reading(&mut self.session, until);
            USER_FILES.lock().add(&mut folder, add)
        });
        if !saved {
            ostd::debug::print("policyd: o que o usuario aceitou nao foi gravado");
        }
        saved
    }

    /// Depois de abrir um pedido: pergunta na Faixa, se ele pede.
    fn opened(&mut self, ctx: &Contexto, auth: u64) -> Result<Ticket, Denial> {
        self.fresh = Some(auth);
        self.show();
        wire::Policy::status(self, ctx, auth)
    }

    /// A pergunta de uma instância morta não prende a que veio depois.
    fn reap(&mut self, caller: u64) {
        if self.core.reap(ostd::time::now_ns(), caller, log!(self)) {
            self.withdraw();
        }
    }
}

impl wire::Policy for Service {
    fn authorize(
        &mut self,
        ctx: &Contexto,
        request: u64,
        tool: &str,
        args: &[u8],
        labels: &[u8],
        context: Origin,
    ) -> Result<Ticket, Denial> {
        self.reap(ctx.badge);
        let step = Step {
            caller: ctx.badge,
            request,
            tool,
            args,
            labels,
            context: context.0,
        };
        let mut buffers = USER_FILES.lock();
        let user = self.user(&mut buffers);
        let now = ostd::time::now_ns();
        let outcome = self.core.authorize(now, &step, draw(), &user, log!(self));
        drop(buffers);
        match outcome.map_err(denial)? {
            Outcome::Free => Ok(Ticket {
                auth: 0,
                waiting: false,
            }),
            Outcome::Granted(auth) => {
                self.fresh = Some(auth);
                Ok(Ticket {
                    auth,
                    waiting: false,
                })
            }
            Outcome::Confirm(auth) => self.opened(ctx, auth),
        }
    }

    fn propose(
        &mut self,
        ctx: &Contexto,
        request: u64,
        rule: &str,
        context: Origin,
    ) -> Result<Ticket, Denial> {
        self.reap(ctx.badge);
        let accepts = self.accepts(rule);
        let proposal = Proposal {
            caller: ctx.badge,
            request,
            rule,
            origin: context.0,
        };
        let (now, auth) = (ostd::time::now_ns(), draw());
        self.core
            .propose(now, &proposal, auth, accepts, log!(self))
            .map_err(denial)?;
        self.opened(ctx, auth)
    }

    fn status(&mut self, ctx: &Contexto, auth: u64) -> Result<Ticket, Denial> {
        let now = ostd::time::now_ns();
        if let Some(add) = self.core.accepted(now, ctx.badge, auth) {
            let saved = self.save(&add);
            if add.what == What::Rule {
                let waiting = false;
                return saved
                    .then_some(Ticket { auth, waiting })
                    .ok_or(denial(policyd::Denial::NotSaved));
            }
            // Um site que não foi guardado só pergunta de novo: a busca segue.
        }
        let waiting = self
            .core
            .status(ostd::time::now_ns(), ctx.badge, auth)
            .map_err(denial)?;
        Ok(Ticket { auth, waiting })
    }
}

impl wire::Redeem for Service {
    fn redeem(
        &mut self,
        _: &Contexto,
        auth: u64,
        tool: &str,
        hash: &[u8],
        caller: u64,
    ) -> Result<(), RedeemError> {
        self.core
            .redeem(ostd::time::now_ns(), auth, tool, hash, caller, log!(self))
            .then_some(())
            .ok_or(RedeemError::Denied)
    }
}

/// Uma thread espera num endpoint só: cada volta olha a fila do `Redeem` e
/// espera um pouco no `Policy`. Um de cada por volta, para que nenhum dos dois
/// lados deixe o outro sem resposta.
fn serve(svc: &mut Service, policy: Handle, redeem: Handle, quota: Handle) -> Result<(), Error> {
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
    loop {
        svc.poll();
        let busy = svc.turn(Contract::Redeem, redeem, reply, POLL)?;
        let now = ostd::time::now_ns();
        let wait = if svc.request.is_some() || svc.core.live(now) {
            LIVE_NS
        } else {
            IDLE_NS
        };
        let until = if busy { POLL } else { now.saturating_add(wait) };
        svc.turn(Contract::Policy, policy, reply, until)?;
        if svc.folder.as_ref().is_some_and(|d| d.gone) {
            svc.poll();
            ostd::debug::print("policyd: o optfs reiniciou: partindo de novo");
            let _ = ostd::thread::exit_group(1);
        }
    }
}

fn main(start: Start) -> ! {
    let Ok(session) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let caps = session.boot.caps();
    if let Some(c) = caps
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(session.boot.quota().unwrap_or(0));
    let provided = |id| session.boot.provided(id).map(Handle::from_raw);
    let (Some(policy), Some(redeem)) = (provided(ID_POLICY), provided(ID_REDEEM)) else {
        ostd::debug::print("policyd: falhou: descritor sem os endpoints");
        ostd::thread::exit()
    };
    // O `svcmgr` só parte o `policyd` depois do `optfs`.
    let folder = session
        .boot
        .folder(hash(b"/data/policy"))
        .and_then(|dir| PolicyDir::new(Handle::from_raw(dir), quota));
    let mut svc = Service {
        session,
        core: Core::new(factory()),
        strip: None,
        auditd: None,
        folder,
        fault: None,
        flush_at: 0,
        request: None,
        alert_at: 0,
        stale: false,
        ask_at: 0,
        fresh: None,
    };
    if svc.session.ready().is_ok()
        && let Err(e) = serve(&mut svc, policy, redeem, quota)
    {
        ostd::debug::print_fmt(format_args!("policyd: encerrado ({e:?})"));
    }
    ostd::thread::exit()
}
