//! De onde vem a senha do volume (ADR 0083, item 6): da Faixa de Confiança
//! quando há tela, do console quando não há. Nos dois casos ela não passa
//! pelo cliente do `Keyring` e não vai ao log.

use oidl_rt::Bytes;
use ostd::ipc;
use ostd::kabi::{Handle, ObjectType, Rights};

use crate::trusted_cliente::{Answer, Kind, TrustedCliente, TrustedError};
use crate::{Keyd, KeydError, LINE, Line, connect};

/// Bit do `Timer`; o `displayd` sinaliza o bit 0 quando há resposta.
const TICK: u64 = 2;
/// De quanto em quanto tempo conferir o pedido sem sinal: um `displayd` que
/// reinicia o esquece e nunca sinaliza.
const TICK_NS: u64 = 500_000_000;
/// Pedidos refeitos se o `displayd` cair no meio (ADR 0074, item 10).
const TRIES: u32 = 3;
/// Corpo da resposta de `password`.
const ANSWER_BYTES: usize = 72;

/// Onde o `keyd` espera a resposta. O `ostd::time::sleep` não serve: pede
/// heap, que o `keyd` não tem.
#[derive(Clone, Copy)]
pub(crate) struct Bell {
    ntfy: Handle,
    /// A cópia só de sinalizar que vai ao `displayd`.
    signal: Handle,
    timer: Handle,
}

impl Bell {
    fn new(quota: Handle) -> Option<Self> {
        let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
        let signal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
        let timer = ostd::cap::create(quota, ObjectType::Timer, 0).ok()?;
        Some(Self {
            ntfy,
            signal,
            timer,
        })
    }

    fn wait(self) {
        let at = ostd::time::now_ns().saturating_add(TICK_NS);
        if ostd::cap::arm_timer(self.timer, self.ntfy, TICK, at, 0, 0).is_err() {
            ostd::thread::yield_now();
            return;
        }
        // Qualquer bit serve: o laço pergunta o estado do pedido.
        let _ = ostd::cap::ntfy_wait(self.ntfy);
    }
}

impl Keyd<'_> {
    /// Uma senha: pela Faixa, com `summary`; sem tela, pelo console, com
    /// `prompt`.
    pub(crate) fn ask(&mut self, summary: &str, prompt: &str) -> Result<Line, KeydError> {
        if let Some(line) = self.ask_strip(summary)? {
            return Ok(line);
        }
        self.say(prompt)?;
        let line = self.read_line()?;
        self.say("\n")?;
        Ok(line)
    }

    /// `Ok(None)`: não há tela ou Faixa ao alcance; vale o console. Esc na
    /// faixa é `Cancelled`.
    fn ask_strip(&mut self, summary: &str) -> Result<Option<Line>, KeydError> {
        if self.bell.is_none() {
            self.bell = self
                .session
                .boot
                .quota()
                .and_then(|q| Bell::new(Handle::from_raw(q)));
        }
        let Some(bell) = self.bell else {
            return Ok(None);
        };
        for _ in 0..TRIES {
            if self.strip.is_none() {
                self.strip = connect(self.session, b"optimus.display.Trusted");
                if let Some(ep) = self.strip {
                    // Sem o sinal, o `Timer` ainda confere o pedido.
                    let _ =
                        TrustedCliente::new(ep).set_notify(&mut self.session.buffer, bell.signal);
                }
            }
            let Some(ep) = self.strip else { break };
            let faixa = TrustedCliente::new(ep);
            let buf = &mut self.session.buffer;
            match faixa.confirm(buf, Kind::Password, summary) {
                Ok(Ok(id)) => {
                    ostd::debug::print("keyd: senha pedida na faixa");
                    if let Some(line) = wait(&faixa, buf, bell, id)? {
                        return Ok(Some(line));
                    }
                }
                Ok(Err(TrustedError::NoDisplay)) => return Ok(None),
                Ok(Err(_)) => return Err(KeydError::Cancelled),
                Err(_) => {}
            }
            // O `displayd` caiu ou perdeu o pedido: religa e pede de novo.
            if let Some(old) = self.strip.take() {
                let _ = ostd::cap::delete(old);
            }
        }
        Ok(None)
    }
}

/// Espera a resposta do pedido `id`. `Ok(None)`: o pedido se perdeu.
fn wait(
    faixa: &TrustedCliente,
    buf: &mut ipc::Buffer,
    bell: Bell,
    id: u32,
) -> Result<Option<Line>, KeydError> {
    loop {
        match faixa.answer(buf, id) {
            Ok(Ok(Answer::Pending)) => bell.wait(),
            Ok(Ok(Answer::Accepted)) => break,
            Ok(Ok(_)) => return Err(KeydError::Cancelled),
            Ok(Err(_)) | Err(_) => return Ok(None),
        }
    }
    let got = faixa.password(buf, id);
    // A resposta levou a senha: apaga o buffer de IPC e a cópia.
    let _ = ipc::monta(buf, 0, &[0; ANSWER_BYTES]);
    let Ok(Ok(mut secret)) = got else {
        return Ok(None);
    };
    let mut line = Line {
        bytes: [0; LINE],
        len: secret.as_slice().len(),
    };
    line.bytes[..line.len].copy_from_slice(secret.as_slice());
    secret = Bytes::from_slice(&[0; 64]).map_err(|_| KeydError::Cancelled)?;
    core::hint::black_box(&secret);
    Ok(Some(line))
}
