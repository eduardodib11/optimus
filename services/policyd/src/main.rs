//! O serviço `policyd` (T-835; ADR 0086): serve `Policy@1` e `Redeem@1` e leva
//! as confirmações à Faixa de Confiança. As decisões estão na biblioteca
//! ([`policyd::Core`]); aqui ficam só o IPC, o sorteio do número e o relógio.
//!
//! Uma thread, sem heap. A resposta da Faixa é perguntada de tempos em tempos,
//! nunca esperada: um usuário que não responde não prende o serviço, e um
//! `displayd` que não atende o prende por [`CALL_NS`], no máximo.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[allow(
    clippy::type_complexity,
    reason = "gerado: a tupla dos parâmetros de `authorize`"
)]
mod policy_servidor;
mod trusted_cliente;

use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use policy_servidor::{
    self as wire, Contexto, Denial, Despacho, Entrada, ID_POLICY, ID_REDEEM, Origin, RedeemError,
    Ticket,
};
use policyd::{Audit, Core, Outcome, Record, Step, factory};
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

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O registro das decisões. O `auditd` chega na T-836; sem ele nada é gravado
/// e todo passo R2 ou R3 é negado (ADR 0086, item 10). Só na imagem de teste a
/// serial faz as vezes dele.
struct Log;

impl Audit for Log {
    fn record(&mut self, r: &Record<'_>) -> bool {
        if TESTE {
            ostd::debug::print_fmt(format_args!("policyd: {:?} {:?}", r.verdict, r.tool));
        }
        TESTE
    }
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

/// O serviço em funcionamento.
struct Service {
    session: Session,
    core: Core<'static>,
    /// O endpoint da Faixa, ligado na primeira confirmação.
    strip: Option<Handle>,
    /// O pedido aberto na Faixa.
    request: Option<u32>,
    /// Quando perguntar a resposta dele.
    ask_at: u64,
}

impl Service {
    /// Mostra na Faixa a confirmação aberta no [`Core`]. `None`: não há Faixa,
    /// ou ela não mostra o resumo.
    fn show(&mut self) -> Option<u32> {
        // A segunda volta é para um `displayd` que reiniciou.
        for _ in 0..2 {
            if self.strip.is_none() {
                self.strip = connect(&mut self.session);
            }
            let faixa = faixa(self.strip?);
            let summary = self.core.summary()?;
            match faixa.confirm(&mut self.session.buffer, Kind::Confirm, summary) {
                Ok(shown) => return shown.ok(),
                // O `displayd` está de pé e não atende: não há a quem religar.
                Err(Error::TimedOut) => return None,
                Err(_) => self.unplug(),
            }
        }
        None
    }

    fn unplug(&mut self) {
        if let Some(old) = self.strip.take() {
            let _ = ostd::cap::delete(old);
        }
    }

    /// Lê a resposta do usuário, se já é hora. Um pedido que a Faixa perdeu
    /// conta como negado: não se pergunta de novo por conta própria.
    fn poll(&mut self) {
        let now = ostd::time::now_ns();
        let Some(id) = self.request.filter(|_| now >= self.ask_at) else {
            return;
        };
        self.ask_at = now.saturating_add(ASK_NS);
        let answer = self
            .strip
            .map(|ep| faixa(ep).answer(&mut self.session.buffer, id));
        let answer = match answer {
            Some(Ok(Ok(Answer::Pending))) => return,
            // O `displayd` não atendeu: pergunta de novo, com folga para os
            // outros pedidos.
            Some(Err(Error::TimedOut)) => {
                self.ask_at = ostd::time::now_ns().saturating_add(CALL_NS);
                return;
            }
            Some(Ok(Ok(Answer::Accepted))) => Ok(()),
            Some(Ok(Ok(Answer::Refused))) => Err(policyd::Denial::User),
            Some(Err(_)) => {
                self.unplug();
                Err(policyd::Denial::NoDisplay)
            }
            _ => Err(policyd::Denial::NoDisplay),
        };
        self.request = None;
        self.core.answered(ostd::time::now_ns(), answer, &mut Log);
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
        let _ = ipc::send(reply, &answer, 0);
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
            Contract::Policy => wire::despacha_policy(self, 0, call, out, &mut []),
            Contract::Redeem => wire::despacha_redeem(self, 0, call, out, &mut []),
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
        let now = ostd::time::now_ns();
        let step = Step {
            caller: ctx.badge,
            request,
            tool,
            args,
            labels,
            context: context.0,
        };
        let outcome = self.core.authorize(now, &step, draw(), &mut Log);
        let (auth, waiting) = match outcome.map_err(denial)? {
            Outcome::Free => (0, false),
            Outcome::Granted(auth) => (auth, false),
            Outcome::Confirm(auth) => {
                self.request = self.show();
                self.ask_at = 0;
                if self.request.is_none() {
                    self.core.not_shown(now, &mut Log);
                }
                return self.status(ctx, auth);
            }
        };
        Ok(Ticket { auth, waiting })
    }

    fn status(&mut self, ctx: &Contexto, auth: u64) -> Result<Ticket, Denial> {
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
            .redeem(ostd::time::now_ns(), auth, tool, hash, caller, &mut Log)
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
    let mut svc = Service {
        session,
        core: Core::new(factory()),
        strip: None,
        request: None,
        ask_at: 0,
    };
    if svc.session.ready().is_ok()
        && let Err(e) = serve(&mut svc, policy, redeem, quota)
    {
        ostd::debug::print_fmt(format_args!("policyd: encerrado ({e:?})"));
    }
    ostd::thread::exit()
}
