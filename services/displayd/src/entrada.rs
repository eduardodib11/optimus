//! Roteamento da entrada (ADR 0074, itens 7 e 8): a quem vai cada evento do
//! `inputd`. Só o dono da superfície com foco recebe. O foco muda pelo clique
//! do usuário ou pelo `cockpit` ([`Router::focus_role`]), nunca por pedido de
//! um app; sem escolha, é da camada `shell`. Com a Faixa capturando
//! ([`Router::set_capture`]), nada vai a cliente.

use oinput::client::Input;
use oinput::{Event, KEY_SUPER, Polled};

use crate::compositor::{Compositor, Role, Visible};

/// Destino de um evento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Routed {
    /// Para ninguém (sem foco, tecla reservada, ponteiro fora do foco).
    Nothing,
    /// Para o anel do cliente `owner`; o ponteiro em pixels da superfície.
    Client {
        /// Badge do dono da superfície com foco.
        owner: u64,
        /// O evento.
        input: Input,
    },
    /// Para a Faixa de Confiança; o ponteiro em pixels da tela.
    Strip(Input),
    /// Super+Esc: nunca vai a cliente.
    Attention,
}

/// Estado do roteamento: o ponteiro e o foco.
#[derive(Clone, Copy, Debug)]
pub struct Router {
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    buttons: u8,
    /// A superfície escolhida por clique ou pelo `cockpit`.
    focus: Option<u32>,
    /// O aperto em curso começou dentro do foco: a soltura vai junto.
    grab: bool,
    capture: bool,
    /// O ponteiro já se mexeu: há mouse, e o cursor aparece.
    moved: bool,
}

fn contains(v: &Visible, x: u32, y: u32) -> bool {
    let a = v.area;
    (a.x..a.x + a.w).contains(&x) && (a.y..a.y + a.h).contains(&y)
}

/// A mais alta: camada e, na mesma camada, a mais nova.
fn top(it: impl Iterator<Item = Visible>) -> Option<Visible> {
    it.max_by_key(|v| (v.role, v.id))
}

impl Router {
    /// Ponteiro no centro de uma tela de `width` x `height`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            x: width / 2,
            y: height / 2,
            buttons: 0,
            focus: None,
            grab: false,
            capture: false,
            moved: false,
        }
    }

    /// Onde desenhar o cursor; `None` até o primeiro evento do mouse.
    #[must_use]
    pub fn cursor(&self) -> Option<(u32, u32)> {
        self.moved.then_some((self.x, self.y))
    }

    /// Liga ou desliga a captura pela Faixa (há pedido aberto).
    pub fn set_capture(&mut self, on: bool) {
        if self.capture != on {
            self.capture = on;
            self.grab = false;
        }
    }

    /// Pedido do `cockpit`: foco na superfície visível mais alta de `role`.
    /// `false` se a camada não tem nenhuma.
    pub fn focus_role<P: AsRef<[u8]>>(&mut self, comp: &Compositor<P>, role: Role) -> bool {
        let Some(v) = top(comp.visible().filter(|v| v.role == role)) else {
            return false;
        };
        self.focus = Some(v.id);
        self.grab = false;
        true
    }

    /// A superfície com foco: a escolhida, enquanto existe; senão a `shell`.
    fn target<P: AsRef<[u8]>>(&self, comp: &Compositor<P>) -> Option<Visible> {
        self.focus
            .and_then(|id| comp.visible().find(|v| v.id == id))
            .or_else(|| top(comp.visible().filter(|v| v.role == Role::Shell)))
    }

    /// Decide o destino de um evento.
    pub fn route<P: AsRef<[u8]>>(&mut self, comp: &Compositor<P>, event: Polled) -> Routed {
        match event {
            Polled::Attention => Routed::Attention,
            Polled::Event(Event::Key { code, pressed }) => {
                let input = Input::Key { code, pressed };
                if self.capture {
                    Routed::Strip(input)
                } else if KEY_SUPER.contains(&code) {
                    // Reservada ao sistema: é metade da sequência de atenção.
                    Routed::Nothing
                } else {
                    self.target(comp)
                        .map_or(Routed::Nothing, |v| Routed::Client {
                            owner: v.owner,
                            input,
                        })
                }
            }
            Polled::Event(Event::Pointer { dx, dy, buttons }) => {
                self.pointer(comp, dx, dy, buttons)
            }
        }
    }

    fn pointer<P: AsRef<[u8]>>(
        &mut self,
        comp: &Compositor<P>,
        dx: i16,
        dy: i16,
        buttons: u8,
    ) -> Routed {
        let clamp = |v: i64, side: u32| {
            u32::try_from(v.clamp(0, i64::from(side.saturating_sub(1)))).unwrap_or(0)
        };
        let short = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        self.x = clamp(i64::from(self.x) + i64::from(dx), self.width);
        // No `Sink`, Y positivo é para cima; na tela, para baixo.
        self.y = clamp(i64::from(self.y) - i64::from(dy), self.height);
        let (x, y) = (self.x, self.y);
        self.moved = true;
        let pressed = self.buttons == 0 && buttons != 0;
        self.buttons = buttons;
        if self.capture {
            return Routed::Strip(Input::Pointer {
                x: short(x),
                y: short(y),
                buttons,
            });
        }
        if pressed {
            let hit = top(comp.visible().filter(|v| contains(v, x, y)));
            if let Some(v) = hit {
                self.focus = Some(v.id);
            }
            self.grab = hit.is_some();
        }
        let grab = self.grab;
        self.grab &= buttons != 0;
        let Some(v) = self.target(comp) else {
            return Routed::Nothing;
        };
        if !grab && !contains(&v, x, y) {
            return Routed::Nothing;
        }
        let local = |p: u32, origin: u32, side: u32| short(p.saturating_sub(origin).min(side - 1));
        Routed::Client {
            owner: v.owner,
            input: Input::Pointer {
                x: local(x, v.area.x, v.area.w),
                y: local(y, v.area.y, v.area.h),
                buttons,
            },
        }
    }
}

#[cfg(test)]
mod tests;
