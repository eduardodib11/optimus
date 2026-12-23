//! Fio de `optimus.input.Sink@1` (T-406; ADR 0042, item 4): o que um driver
//! de entrada (o `i8042d` hoje, o `virtio-input` na T-413) manda ao
//! `inputd`. Um evento cabe nas palavras da mensagem, sem corpo.
//!
//! `event` (método 0) leva `[tipo, a, b, c]`: tecla (`tipo` 0) com o código
//! e apertada ou solta; ponteiro (`tipo` 1) com `dx`, `dy` e os botões. O
//! código da tecla é o do conjunto 1 de scancodes, com as extensões de
//! [`Event::Key`]. A resposta não tem palavras.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

/// Palavras de um pedido `event`.
pub const EVENT_WORDS: usize = 4;

/// Evento de entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Tecla: código do conjunto 1 (estendidas somam 0x100; Pause é 0x200).
    Key {
        /// Código da tecla.
        code: u16,
        /// Apertada (`true`) ou solta.
        pressed: bool,
    },
    /// Movimento relativo do ponteiro e estado dos botões.
    Pointer {
        /// Deslocamento horizontal (positivo à direita).
        dx: i16,
        /// Deslocamento vertical (positivo para cima).
        dy: i16,
        /// Bit 0 esquerdo, bit 1 direito, bit 2 do meio.
        buttons: u8,
    },
}

/// `interface_id` de `optimus.input.Sink@1` (ADR 0033).
#[must_use]
pub fn interface_id() -> u32 {
    let h = optcrypt::blake3::hash(b"optimus.input.Sink@1");
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Rótulo do pedido `event` (método 0, `minor_min` 0).
#[must_use]
pub fn label() -> u64 {
    u64::from(interface_id()) << 32
}

/// O rótulo é um pedido `event` desta interface.
#[must_use]
pub fn is_event(label: u64) -> bool {
    label == self::label()
}

/// Palavras do pedido `event`.
#[must_use]
pub fn encode(e: Event) -> [u64; EVENT_WORDS] {
    match e {
        Event::Key { code, pressed } => [0, u64::from(code), u64::from(pressed), 0],
        Event::Pointer { dx, dy, buttons } => [
            1,
            u64::from(dx.cast_unsigned()),
            u64::from(dy.cast_unsigned()),
            u64::from(buttons),
        ],
    }
}

/// Lê as palavras de um pedido `event`; `None` se o tipo ou algum campo não
/// couber (quem manda é um driver isolado, não se confia nele).
#[must_use]
pub fn decode(words: &[u64]) -> Option<Event> {
    let &[kind, a, b, c] = words else { return None };
    match kind {
        0 if b <= 1 && c == 0 => Some(Event::Key {
            code: u16::try_from(a).ok()?,
            pressed: b == 1,
        }),
        1 => Some(Event::Pointer {
            dx: u16::try_from(a).ok()?.cast_signed(),
            dy: u16::try_from(b).ok()?.cast_signed(),
            buttons: u8::try_from(c).ok().filter(|v| v & !7 == 0)?,
        }),
        _ => None,
    }
}

/// Rótulo do pedido `poll` (método 1, `minor_min` 1): o cliente do
/// `inputd` pede o próximo evento da fila (T-517). A resposta traz as
/// palavras de [`encode`] e, no fim, os eventos perdidos desde o último
/// `poll` (5 palavras); sem evento na fila traz só a contagem de perdas.
#[must_use]
pub fn poll_label() -> u64 {
    (u64::from(interface_id()) << 32) | (1 << 16) | 1
}

/// O rótulo é um pedido `poll` desta interface.
#[must_use]
pub fn is_poll(label: u64) -> bool {
    label == poll_label()
}

/// Scancode da tecla Esc.
pub const KEY_ESC: u16 = 0x01;
/// Scancodes das teclas Super (esquerda e direita).
pub const KEY_SUPER: [u16; 2] = [0x15b, 0x15c];

/// O que o consumidor do `inputd` (só o `displayd`) recebe no `poll`: um
/// evento de driver ou a sequência de atenção segura, que só o `inputd`
/// marca ([`Attention`]; ADR 0074, item 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polled {
    /// Evento de teclado ou ponteiro.
    Event(Event),
    /// Super+Esc.
    Attention,
}

/// Reconhece Super+Esc na passagem dos eventos. O Esc da sequência (aperto,
/// repetições e soltura) não segue adiante.
#[derive(Clone, Copy, Debug, Default)]
pub struct Attention {
    /// Bit por tecla Super apertada.
    held: u8,
    swallowing: bool,
}

impl Attention {
    /// Passa um evento pelo filtro; `None` se ele é engolido.
    pub fn feed(&mut self, e: Event) -> Option<Polled> {
        let Event::Key { code, pressed } = e else {
            return Some(Polled::Event(e));
        };
        if let Some(i) = KEY_SUPER.iter().position(|&k| k == code) {
            let bit = 1u8 << i;
            self.held = if pressed {
                self.held | bit
            } else {
                self.held & !bit
            };
        } else if code == KEY_ESC {
            if self.swallowing {
                self.swallowing = pressed;
                return None;
            }
            if pressed && self.held != 0 {
                self.swallowing = true;
                return Some(Polled::Attention);
            }
        }
        Some(Polled::Event(e))
    }
}

/// Palavras da resposta do `poll` (sem a contagem de perdas).
#[must_use]
pub fn encode_polled(p: Polled) -> [u64; EVENT_WORDS] {
    match p {
        Polled::Event(e) => encode(e),
        Polled::Attention => [2, 0, 0, 0],
    }
}

/// Inverso de [`encode_polled`]. O pedido `event` de um driver continua em
/// [`decode`], que recusa a marca de atenção.
#[must_use]
pub fn decode_polled(words: &[u64]) -> Option<Polled> {
    if words == [2, 0, 0, 0] {
        Some(Polled::Attention)
    } else {
        decode(words).map(Polled::Event)
    }
}

/// Os registros do anel de eventos de um cliente do `displayd`
/// (`attach_input`; o cliente consome e, por isso, o cria: ADR 0036). Todo
/// registro tem 8 bytes.
pub mod client {
    /// Bytes de dados do anel.
    pub const RING_BYTES: u32 = 4096;
    /// Bit que o `displayd` sinaliza na `Notification` do anel (os bits 0 e
    /// 1 são os do quadro).
    pub const SIGNAL: u64 = 0b100;
    /// `kind` do anel.
    pub const RING_KIND: u16 = 0x1503;

    const REC_KEY: u16 = 1;
    const REC_POINTER: u16 = 2;

    /// Entrada como o cliente a vê.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Input {
        /// Tecla (código do conjunto 1).
        Key {
            /// Código da tecla.
            code: u16,
            /// Apertada (`true`) ou solta.
            pressed: bool,
        },
        /// Ponteiro, em pixels da superfície.
        Pointer {
            /// Coluna.
            x: u16,
            /// Linha, de cima para baixo.
            y: u16,
            /// Bit 0 esquerdo, bit 1 direito, bit 2 do meio.
            buttons: u8,
        },
    }

    /// O `kind` e a carga do registro.
    #[must_use]
    pub fn encode(i: Input) -> (u16, [u8; 8]) {
        let mut b = [0u8; 8];
        match i {
            Input::Key { code, pressed } => {
                b[..2].copy_from_slice(&code.to_le_bytes());
                b[2] = u8::from(pressed);
                (REC_KEY, b)
            }
            Input::Pointer { x, y, buttons } => {
                b[..2].copy_from_slice(&x.to_le_bytes());
                b[2..4].copy_from_slice(&y.to_le_bytes());
                b[4] = buttons;
                (REC_POINTER, b)
            }
        }
    }

    /// Lê um registro; `None` se não é um dos dois.
    #[must_use]
    pub fn decode(kind: u16, body: &[u8]) -> Option<Input> {
        let &[b0, b1, b2, b3, b4, ..] = body else {
            return None;
        };
        let first = u16::from_le_bytes([b0, b1]);
        match kind {
            REC_KEY => Some(Input::Key {
                code: first,
                pressed: b2 != 0,
            }),
            REC_POINTER => Some(Input::Pointer {
                x: first,
                y: u16::from_le_bytes([b2, b3]),
                buttons: b4,
            }),
            _ => None,
        }
    }
}

/// Fila de eventos com limite (T-517): o produtor (o driver, por meio do
/// `inputd`) nunca espera o cliente. Cheia, descarta o evento novo e conta a
/// perda, que o cliente lê no próximo `poll`.
#[derive(Clone, Debug)]
pub struct EventQueue<const N: usize> {
    slots: [Event; N],
    head: usize,
    len: usize,
    lost: u64,
}

impl<const N: usize> Default for EventQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> EventQueue<N> {
    /// Fila vazia.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [Event::Key {
                code: 0,
                pressed: false,
            }; N],
            head: 0,
            len: 0,
            lost: 0,
        }
    }

    /// Enfileira `e`; `false` (e uma perda contada) se a fila está cheia.
    pub fn push(&mut self, e: Event) -> bool {
        if self.len == N {
            self.lost = self.lost.saturating_add(1);
            return false;
        }
        self.slots[(self.head + self.len) % N] = e;
        self.len += 1;
        true
    }

    /// Tira o evento mais antigo.
    pub fn pop(&mut self) -> Option<Event> {
        if self.len == 0 {
            return None;
        }
        let e = self.slots[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        Some(e)
    }

    /// Eventos na fila.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// A fila está vazia.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Perdas desde a última chamada (zera a contagem).
    pub fn take_lost(&mut self) -> u64 {
        core::mem::take(&mut self.lost)
    }
}

/// Tradução dos eventos `evdev` que o `virtio-input` entrega (`type`,
/// `code`, `value`) para [`Event`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Evdev {
    dx: i32,
    dy: i32,
    buttons: u8,
    changed: bool,
}

impl Evdev {
    const EV_SYN: u16 = 0;
    const EV_KEY: u16 = 1;
    const EV_REL: u16 = 2;
    const BTN_LEFT: u16 = 0x110;
    const BTN_MIDDLE: u16 = 0x112;

    /// Código do conjunto 1 de scancodes da tecla `evdev` `code`; `None` se
    /// não há equivalente.
    #[must_use]
    pub fn scancode(code: u16) -> Option<u16> {
        match code {
            1..=88 => Some(code),
            96 => Some(0x11c),
            97 => Some(0x11d),
            98 => Some(0x135),
            100 => Some(0x138),
            102 => Some(0x147),
            103 => Some(0x148),
            104 => Some(0x149),
            105 => Some(0x14b),
            106 => Some(0x14d),
            107 => Some(0x14f),
            108 => Some(0x150),
            109 => Some(0x151),
            110 => Some(0x152),
            111 => Some(0x153),
            125 => Some(0x15b),
            126 => Some(0x15c),
            _ => None,
        }
    }

    /// Consome um evento do dispositivo. Teclas saem na hora; o movimento do
    /// ponteiro e os botões saem no `EV_SYN` que fecha o grupo.
    pub fn feed(&mut self, kind: u16, code: u16, value: u32) -> Option<Event> {
        match kind {
            Self::EV_KEY if (Self::BTN_LEFT..=Self::BTN_MIDDLE).contains(&code) => {
                let bit = 1u8 << (code - Self::BTN_LEFT);
                if value == 0 {
                    self.buttons &= !bit;
                } else {
                    self.buttons |= bit;
                }
                self.changed = true;
                None
            }
            Self::EV_KEY => Some(Event::Key {
                code: Self::scancode(code)?,
                pressed: value != 0,
            }),
            Self::EV_REL => {
                // No evdev, Y positivo é para baixo; no `Sink`, para cima.
                match code {
                    0 => self.dx = self.dx.saturating_add(value.cast_signed()),
                    1 => self.dy = self.dy.saturating_sub(value.cast_signed()),
                    _ => return None,
                }
                self.changed = true;
                None
            }
            Self::EV_SYN if self.changed => {
                let clamp =
                    |v: i32| i16::try_from(v).unwrap_or(if v < 0 { i16::MIN } else { i16::MAX });
                let e = Event::Pointer {
                    dx: clamp(self.dx),
                    dy: clamp(self.dy),
                    buttons: self.buttons,
                };
                (self.dx, self.dy, self.changed) = (0, 0, false);
                Some(e)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(i: u64) -> Event {
        Event::Pointer {
            dx: i16::try_from(i).unwrap_or(0),
            dy: 0,
            buttons: 0,
        }
    }

    #[test]
    fn fila_sem_perda_abaixo_do_limite() {
        let mut q = EventQueue::<64>::new();
        // Estresse: enche e esvazia várias vezes, dando a volta no anel.
        for round in 0..50u64 {
            for i in 0..64 {
                assert!(q.push(ev(round * 64 + i)));
            }
            for i in 0..64 {
                assert_eq!(q.pop(), Some(ev(round * 64 + i)));
            }
        }
        assert!(q.is_empty());
        assert_eq!(q.take_lost(), 0);
    }

    #[test]
    fn fila_conta_perda_acima_do_limite() {
        let mut q = EventQueue::<64>::new();
        for i in 0..1000 {
            q.push(ev(i));
        }
        assert_eq!(q.len(), 64);
        assert_eq!(q.take_lost(), 1000 - 64);
        assert_eq!(q.take_lost(), 0);
        // Os 64 primeiros ficaram, em ordem; depois de esvaziar, volta a aceitar.
        for i in 0..64 {
            assert_eq!(q.pop(), Some(ev(i)));
        }
        assert_eq!(q.pop(), None);
        assert!(q.push(ev(7)));
    }

    #[test]
    fn rotulo_do_poll() {
        assert!(is_poll(poll_label()));
        assert!(!is_poll(label()));
        assert!(!is_event(poll_label()));
    }

    #[test]
    fn ida_e_volta() {
        for e in [
            Event::Key {
                code: 0x1E,
                pressed: true,
            },
            Event::Key {
                code: 0x200,
                pressed: false,
            },
            Event::Pointer {
                dx: -3,
                dy: 255,
                buttons: 5,
            },
            Event::Pointer {
                dx: i16::MIN,
                dy: i16::MAX,
                buttons: 0,
            },
        ] {
            assert_eq!(decode(&encode(e)), Some(e));
        }
    }

    #[test]
    fn recusa_o_que_nao_cabe() {
        assert_eq!(decode(&[0, 0x1E, 1]), None);
        assert_eq!(decode(&[2, 0, 0, 0]), None);
        assert_eq!(decode(&[0, 0x1_0000, 1, 0]), None);
        assert_eq!(decode(&[0, 0x1E, 2, 0]), None);
        assert_eq!(decode(&[0, 0x1E, 1, 9]), None);
        assert_eq!(decode(&[1, 0x1_0000, 0, 0]), None);
        assert_eq!(decode(&[1, 0, 0, 8]), None);
    }

    #[test]
    fn rotulo_so_do_metodo_zero() {
        assert!(is_event(label()));
        assert!(!is_event(label() | 1));
        assert!(!is_event(label() | 1 << 16));
        assert!(!is_event(0));
    }

    #[test]
    fn super_esc_vira_atencao_e_o_esc_some() {
        let key = |code, pressed| Event::Key { code, pressed };
        let mut a = Attention::default();
        // Esc sozinho passa.
        assert_eq!(a.feed(key(1, true)), Some(Polled::Event(key(1, true))));
        assert_eq!(a.feed(key(1, false)), Some(Polled::Event(key(1, false))));
        for sup in KEY_SUPER {
            assert!(a.feed(key(sup, true)).is_some());
            assert_eq!(a.feed(key(1, true)), Some(Polled::Attention));
            // Repetição automática e soltura, mesmo depois do Super.
            assert_eq!(a.feed(key(1, true)), None);
            assert!(a.feed(key(sup, false)).is_some());
            assert_eq!(a.feed(key(1, false)), None);
            assert_eq!(a.feed(key(1, true)), Some(Polled::Event(key(1, true))));
            assert!(a.feed(key(1, false)).is_some());
        }
    }

    #[test]
    fn so_o_poll_leva_a_atencao() {
        let words = encode_polled(Polled::Attention);
        assert_eq!(decode_polled(&words), Some(Polled::Attention));
        assert_eq!(decode(&words), None);
    }

    #[test]
    fn registro_do_cliente_ida_e_volta() {
        for i in [
            client::Input::Key {
                code: 0x15b,
                pressed: true,
            },
            client::Input::Pointer {
                x: 300,
                y: 7,
                buttons: 5,
            },
        ] {
            let (kind, body) = client::encode(i);
            assert_eq!(client::decode(kind, &body), Some(i));
        }
        assert_eq!(client::decode(3, &[0; 8]), None);
        assert_eq!(client::decode(1, &[0; 4]), None);
    }

    #[test]
    fn evdev_tecla_e_ponteiro() {
        let mut t = Evdev::default();
        assert_eq!(
            t.feed(1, 30, 1),
            Some(Event::Key {
                code: 0x1e,
                pressed: true
            })
        );
        assert_eq!(
            t.feed(1, 103, 0),
            Some(Event::Key {
                code: 0x148,
                pressed: false
            })
        );
        assert_eq!(t.feed(1, 0x300, 1), None);
        assert_eq!(t.feed(2, 0, 5), None);
        assert_eq!(t.feed(2, 1, 3), None);
        assert_eq!(t.feed(1, 0x110, 1), None);
        assert_eq!(
            t.feed(0, 0, 0),
            Some(Event::Pointer {
                dx: 5,
                dy: -3,
                buttons: 1
            })
        );
        assert_eq!(t.feed(0, 0, 0), None);
        assert_eq!(t.feed(2, 0, (-7i32).cast_unsigned()), None);
        assert_eq!(
            t.feed(0, 0, 0),
            Some(Event::Pointer {
                dx: -7,
                dy: 0,
                buttons: 1
            })
        );
    }
}
