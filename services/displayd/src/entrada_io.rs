//! A entrada no serviço (T-715): o `inputd` por `poll` e os anéis dos
//! clientes (`attach_input`). Quem decide o destino é
//! [`displayd::entrada::Router`].

use displayd::compositor::{Compositor, MAX_CLIENTS};
use displayd::entrada::{Routed, Router};
use displayd::faixa::Strip;
use oinput::client;
use ostd::ipc::{self, Message};
use ostd::kabi::Handle;
use ostd::ring::{Producer, PushError};
use ostd::svc::Session;

use crate::{ANSWERED, Notify, Pixels};

/// Onde os anéis dos clientes ficam mapeados.
const RING_VA: u64 = 0x32_0000_0000;
const RING_STEP: u64 = 0x1_0000;
/// Intervalo entre sondagens do `inputd` enquanto há quem receba.
pub const POLL_NS: u64 = 10_000_000;
/// Prazo de uma chamada ao `inputd` e intervalo entre tentativas de ligar.
const CALL_NS: u64 = 200_000_000;
const RETRY_NS: u64 = 1_000_000_000;
/// Eventos tratados por sondagem.
const BATCH: usize = 64;
/// Botão esquerdo no `Sink`.
const LEFT: u8 = 1;

struct Ring {
    owner: u64,
    producer: Producer,
    signal: Handle,
}

/// O estado da entrada.
pub struct Inputs {
    /// Foco e ponteiro.
    pub router: Router,
    rings: [Option<Ring>; MAX_CLIENTS],
    inputd: Option<Handle>,
    retry_at: u64,
    /// O `pump` anterior já sondava? Senão, a fila tem eventos de antes de
    /// haver quem recebesse.
    polling: bool,
    /// Quando a fila foi vista vazia pela última vez: nenhum evento dela é
    /// mais antigo.
    empty_at: u64,
}

impl Inputs {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            router: Router::new(width, height),
            rings: [const { None }; MAX_CLIENTS],
            inputd: None,
            retry_at: 0,
            polling: false,
            empty_at: 0,
        }
    }

    fn attached(&self) -> bool {
        self.rings.iter().any(Option::is_some)
    }

    /// Há quem receba, um cliente ou a Faixa? Senão, o `inputd` nem é sondado.
    pub fn active(&mut self, strip: &Strip) -> bool {
        let active = self.attached() || strip.capturing();
        self.polling &= active;
        active
    }

    fn remove(&mut self, slot: usize) {
        if let Some(Ring {
            producer, signal, ..
        }) = self.rings[slot].take()
        {
            drop(producer);
            let _ = ostd::cap::delete(signal);
        }
    }

    /// Liga (ou troca) o anel de `owner`. Em erro, `signal` fica com o
    /// chamador.
    pub fn attach(&mut self, s: &mut Session, owner: u64, ring: Handle, signal: Handle) -> bool {
        let Some(slot) = self
            .rings
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.owner == owner))
            .or_else(|| self.rings.iter().position(Option::is_none))
        else {
            return false;
        };
        self.remove(slot);
        let va = RING_VA + slot as u64 * RING_STEP;
        let Ok(producer) = Producer::open(ring, va, client::RING_BYTES, signal, client::SIGNAL)
        else {
            return false;
        };
        self.rings[slot] = Some(Ring {
            owner,
            producer,
            signal,
        });
        self.start(s);
        true
    }

    /// Os anéis de gerações antigas do serviço de `badge` são de um cliente
    /// morto (o modelo da ADR 0072).
    pub fn reap(&mut self, badge: u64) {
        for slot in 0..MAX_CLIENTS {
            let dead = self.rings[slot]
                .as_ref()
                .is_some_and(|r| r.owner != badge && r.owner & 0xFFFF_FFFF == badge & 0xFFFF_FFFF);
            if dead {
                self.remove(slot);
            }
        }
    }

    /// Esvazia a fila do `inputd`, de 256 eventos, sem entregar.
    fn drain(&mut self) {
        for _ in 0..=256 {
            if self.poll().is_none() {
                break;
            }
        }
    }

    /// Liga ao `inputd`. O que foi digitado enquanto ninguém recebia não vai a
    /// quem chega.
    fn start(&mut self, s: &mut Session) {
        self.connect(s);
        if !self.polling {
            self.drain();
            self.polling = true;
        }
    }

    /// Liga ao `inputd`.
    fn connect(&mut self, s: &mut Session) {
        let now = ostd::time::now_ns();
        if self.inputd.is_some() || now < self.retry_at {
            return;
        }
        self.retry_at = now.saturating_add(RETRY_NS);
        let until = now.saturating_add(CALL_NS);
        if let Ok(Ok(ep)) = s.connect_svc_until(oinput::interface_id(), 1, until) {
            self.inputd = Some(ep);
            self.drain();
        }
    }

    /// Um evento da fila do `inputd`.
    fn poll(&mut self) -> Option<oinput::Polled> {
        let ep = self.inputd?;
        let now = ostd::time::now_ns();
        let until = now.saturating_add(CALL_NS);
        match ipc::call(ep, &Message::new(oinput::poll_label(), &[]), until) {
            Ok(r) if r.msg.label == osvc::REPLY_OK => {
                let event = r.msg.payload().get(..4).and_then(oinput::decode_polled);
                if event.is_none() {
                    self.empty_at = now;
                }
                event
            }
            _ => {
                // O `inputd` caiu ou recusou: tenta de novo depois.
                let _ = ostd::cap::delete(ep);
                self.inputd = None;
                None
            }
        }
    }

    /// Entrega o que o `inputd` guardou. Com pedido aberto, tudo vai à Faixa,
    /// e o pedinte respondido é avisado em `askers`.
    pub fn pump(
        &mut self,
        s: &mut Session,
        comp: &Compositor<Pixels>,
        strip: &mut Strip,
        askers: &Notify,
    ) {
        self.start(s);
        for _ in 0..BATCH {
            self.router.set_capture(strip.capturing());
            let Some(event) = self.poll() else {
                break;
            };
            match self.router.route(comp, event) {
                Routed::Client { owner, input } => self.deliver(owner, input),
                Routed::Attention => ostd::debug::print("displayd: sequência de atenção"),
                Routed::Strip(input) => {
                    if let Some(asker) = self.answer(strip, input)
                        && let Some((_, ntfy)) = askers.iter().flatten().find(|(b, _)| *b == asker)
                    {
                        let _ = ostd::cap::ntfy_signal(*ntfy, ANSWERED);
                    }
                }
                Routed::Nothing => {}
            }
        }
    }

    /// Um evento para a Faixa; devolve o pedinte que ele respondeu. A hora é a
    /// mais antiga possível: um `displayd` atrasado não faz valer uma tecla
    /// dada antes de o pedido aparecer.
    fn answer(&self, strip: &mut Strip, input: client::Input) -> Option<u64> {
        match input {
            client::Input::Key { code, pressed } => strip.key(code, pressed, self.empty_at),
            client::Input::Pointer { x, y, buttons } => {
                let pressed = buttons & LEFT != 0;
                strip.pointer(u32::from(x), u32::from(y), pressed, self.empty_at)
            }
        }
    }

    fn deliver(&mut self, owner: u64, input: client::Input) {
        let Some(slot) = self
            .rings
            .iter()
            .position(|r| r.as_ref().is_some_and(|r| r.owner == owner))
        else {
            return;
        };
        let (kind, body) = client::encode(input);
        let pushed = self.rings[slot]
            .as_mut()
            .map(|r| r.producer.push(kind, &body));
        // Cheio: o anel conta a perda. Corrompido: o cliente liga outro.
        if matches!(pushed, Some(Err(PushError::Corrupt))) {
            self.remove(slot);
        }
    }
}
