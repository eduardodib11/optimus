//! Faixa de Confiança (T-714; ADR 0074, itens 5 a 7): os pedidos dos serviços
//! autorizados, a resposta do usuário e o que a faixa mostra. Só o `displayd`
//! a desenha ([`desenho`]), por último e fora do alcance dos clientes
//! ([`crate::compositor`]).
//!
//! Enquanto há pedido aberto ([`Strip::capturing`]) a entrada é toda da faixa.
//! Uma resposta só vale por tecla ou clique novos, dados pelo menos
//! [`ARM_NS`] depois de o quadro com aquele pedido sair: quem estava
//! digitando noutro lugar não confirma nada sem ver.

mod desenho;
mod teclas;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use desenho::{Panel, View};
use gpu_hal::Rect;

pub use crate::compositor::STRIP_HEIGHT;
pub use desenho::BAND;

/// Tempo entre o pedido aparecer e a resposta valer.
pub const ARM_NS: u64 = 700_000_000;
/// Pedidos ao mesmo tempo, com os respondidos que ninguém leu.
pub const MAX_REQUESTS: usize = 8;
/// Pedidos ao mesmo tempo por pedinte.
pub const MAX_PER_OWNER: usize = 2;
/// Caracteres do resumo.
pub const MAX_SUMMARY: usize = 160;
/// Caracteres (ASCII) da senha.
pub const MAX_PASSWORD: usize = 64;

/// O que o pedinte quer do usuário.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Confirmação de uma ação R3.
    Confirm,
    /// Senha, que só o pedinte recebe.
    Password,
    /// Alerta, que o usuário reconhece.
    Alert,
}

/// Estado de um pedido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// O usuário não respondeu.
    Pending,
    /// Confirmado, senha digitada ou alerta reconhecido.
    Accepted,
    /// Recusado.
    Refused,
}

/// Os botões do pedido aberto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Button {
    /// Confirmar, enviar ou reconhecer.
    Accept,
    /// Recusar.
    Refuse,
}

/// Recusas da faixa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Pedido inexistente, de outro serviço ou sem texto.
    BadRequest,
    /// Passou de um limite (pedidos ou caracteres).
    Limit,
    /// O pedido não cabe inteiro na tela.
    NoDisplay,
}

/// O que tem de ser redesenhado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// Nada.
    None,
    /// Só a faixa.
    Strip,
    /// A tela: um pedido abriu ou fechou.
    Screen,
}

/// Uma senha; os bytes são apagados ao soltar. Ficam atrás de um ponteiro para
/// que mover o pedido não deixe cópias no heap.
pub struct Secret {
    bytes: Box<[u8; MAX_PASSWORD]>,
    len: usize,
}

impl Secret {
    fn new() -> Self {
        Self {
            bytes: Box::new([0; MAX_PASSWORD]),
            len: 0,
        }
    }

    /// Os bytes digitados.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn push(&mut self, c: u8) {
        if let Some(b) = self.bytes.get_mut(self.len) {
            *b = c;
            self.len += 1;
        }
    }

    fn pop(&mut self) {
        self.len = self.len.saturating_sub(1);
        self.bytes[self.len] = 0;
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.bytes.fill(0);
        core::hint::black_box(&mut self.bytes);
    }
}

struct Request {
    owner: u64,
    id: u32,
    kind: Kind,
    answer: Answer,
    panel: Panel,
    secret: Secret,
}

/// A faixa: fila de pedidos, estado em repouso e desenho.
pub struct Strip {
    view: View,
    /// Em ordem de chegada; o mostrado é o primeiro sem resposta.
    requests: Vec<Request>,
    next_id: u32,
    /// Quando o quadro com o pedido aberto saiu.
    shown_at: Option<u64>,
    /// Teclas apertadas desde que o pedido abriu.
    held: Vec<u16>,
    /// Botão do ponteiro apertado, ou ainda não visto solto.
    button: bool,
    /// O botão sob o ponteiro, destacado: o cursor não se desenha na faixa.
    hover: Option<Button>,
    minute: Option<u16>,
    change: Change,
}

/// Caracteres que não se veem e mudam ou escondem o texto em volta.
const fn invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// O texto do pedinte como a faixa o mostra: um espaço só entre palavras, sem
/// quebra de linha, e um sinal visível no lugar do que não se vê.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().map(|c| {
            if c.is_control() || invisible(c) {
                '\u{fffd}'
            } else {
                c
            }
        }));
    }
    out
}

const fn inside(r: Rect, x: u32, y: u32) -> bool {
    x >= r.x && y >= r.y && x - r.x < r.w && y - r.y < r.h
}

impl Strip {
    /// A faixa de uma tela de `width` x `height`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            view: View::new(width, height),
            requests: Vec::new(),
            next_id: 1,
            shown_at: None,
            held: Vec::new(),
            button: true,
            hover: None,
            minute: None,
            change: Change::None,
        }
    }

    /// Abre um pedido de `owner` (o badge), o serviço `name`, e devolve o
    /// número dele.
    ///
    /// # Errors
    /// [`Error::Limit`], [`Error::BadRequest`] para resumo vazio e
    /// [`Error::NoDisplay`] se o texto não couber inteiro.
    pub fn request(
        &mut self,
        owner: u64,
        name: &str,
        kind: Kind,
        summary: &str,
    ) -> Result<u32, Error> {
        let mine = self.requests.iter().filter(|r| r.owner == owner).count();
        if summary.chars().count() > MAX_SUMMARY
            || mine >= MAX_PER_OWNER
            || self.requests.len() >= MAX_REQUESTS
        {
            return Err(Error::Limit);
        }
        let summary = clean(summary);
        if summary.is_empty() {
            return Err(Error::BadRequest);
        }
        let panel = self
            .view
            .panel(kind, name, &summary)
            .ok_or(Error::NoDisplay)?;
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let opens = !self.capturing();
        self.requests.push(Request {
            owner,
            id,
            kind,
            answer: Answer::Pending,
            panel,
            secret: Secret::new(),
        });
        if opens {
            self.turn();
        }
        Ok(id)
    }

    /// O estado do pedido. Uma resposta encerra o pedido, menos a senha
    /// aceita, que espera por [`Strip::password`].
    ///
    /// # Errors
    /// [`Error::BadRequest`].
    pub fn answer(&mut self, owner: u64, id: u32) -> Result<Answer, Error> {
        let i = self.find(owner, id)?;
        let r = &self.requests[i];
        let answer = r.answer;
        let keeps = answer == Answer::Accepted && r.kind == Kind::Password;
        if answer != Answer::Pending && !keeps {
            self.requests.remove(i);
        }
        Ok(answer)
    }

    /// Entrega a senha aceita e encerra o pedido.
    ///
    /// # Errors
    /// [`Error::BadRequest`], também sem resposta ou com recusa.
    pub fn password(&mut self, owner: u64, id: u32) -> Result<Secret, Error> {
        let i = self.find(owner, id)?;
        let r = &self.requests[i];
        if r.kind != Kind::Password || r.answer != Answer::Accepted {
            return Err(Error::BadRequest);
        }
        Ok(self.requests.remove(i).secret)
    }

    /// Uma chamada de `owner` prova que as gerações antigas do serviço dele
    /// morreram (como em [`crate::compositor::Compositor::reap`]).
    pub fn reap(&mut self, owner: u64) {
        self.keep(|r| r.owner == owner || r.owner & 0xFFFF_FFFF != owner & 0xFFFF_FFFF);
    }

    /// Tira todos os pedidos `kind` de `owner`, também os que ele não sabe o
    /// número por ter desistido de esperar a resposta de [`Strip::request`].
    pub fn withdraw(&mut self, owner: u64, kind: Kind) {
        self.keep(|r| (r.owner, r.kind) != (owner, kind));
    }

    fn keep(&mut self, keep: impl Fn(&Request) -> bool) {
        let open = self.open().map(|r| r.id);
        self.requests.retain(keep);
        if self.open().map(|r| r.id) != open {
            self.turn();
        }
    }

    /// Há pedido aberto: toda a entrada é da faixa.
    #[must_use]
    pub fn capturing(&self) -> bool {
        self.open().is_some()
    }

    /// Um quadro com o estado atual saiu no instante `now`.
    pub fn shown(&mut self, now: u64) {
        if self.capturing() && self.shown_at.is_none() {
            self.shown_at = Some(now);
        }
    }

    /// Tecla (código do conjunto 1) durante a captura. Devolve o dono do
    /// pedido que ela respondeu.
    pub fn key(&mut self, code: u16, pressed: bool, now: u64) -> Option<u64> {
        if !pressed {
            self.held.retain(|&c| c != code);
            return None;
        }
        // Repetição de tecla presa não vale como tecla nova.
        if self.held.contains(&code) {
            return None;
        }
        self.held.push(code);
        if !self.armed(now) {
            return None;
        }
        let shift = teclas::SHIFTS.iter().any(|s| self.held.contains(s));
        let r = self.open_mut()?;
        if teclas::ENTERS.contains(&code) {
            let empty = r.kind == Kind::Password && r.secret.bytes().is_empty();
            return if empty {
                None
            } else {
                self.close(Answer::Accepted)
            };
        }
        if code == teclas::ESC {
            return self.close(Answer::Refused);
        }
        if r.kind == Kind::Password {
            if code == teclas::BACKSPACE {
                r.secret.pop();
            } else if let Some(c) = teclas::ascii(code, shift) {
                r.secret.push(c);
            }
            self.change = self.change.max(Change::Strip);
        }
        None
    }

    /// Ponteiro em `(x, y)` da tela, com o botão esquerdo apertado ou não,
    /// durante a captura. Devolve o dono do pedido que o clique respondeu.
    pub fn pointer(&mut self, x: u32, y: u32, pressed: bool, now: u64) -> Option<u64> {
        let click = pressed && !self.button;
        self.button = pressed;
        let hover = self.buttons().and_then(|(accept, refuse)| {
            if inside(accept, x, y) {
                Some(Button::Accept)
            } else {
                refuse
                    .is_some_and(|r| inside(r, x, y))
                    .then_some(Button::Refuse)
            }
        });
        if hover != self.hover {
            self.hover = hover;
            self.change = self.change.max(Change::Strip);
        }
        if !click || !self.armed(now) {
            return None;
        }
        let (accept, refuse) = self.buttons()?;
        if inside(accept, x, y) {
            self.close(Answer::Accepted)
        } else if refuse.is_some_and(|r| inside(r, x, y)) {
            self.close(Answer::Refused)
        } else {
            None
        }
    }

    /// Os botões do pedido aberto: o que aceita e, fora do alerta, o que
    /// recusa.
    #[must_use]
    pub fn buttons(&self) -> Option<(Rect, Option<Rect>)> {
        self.open().map(|r| (r.panel.accept, r.panel.refuse))
    }

    /// A hora em repouso, em minutos do dia (UTC), se se sabe.
    pub fn set_minute(&mut self, minute: Option<u16>) {
        if self.minute != minute {
            self.minute = minute;
            self.change = self.change.max(Change::Strip);
        }
    }

    /// Há o que redesenhar?
    #[must_use]
    pub fn changed(&self) -> bool {
        self.change != Change::None
    }

    /// O que redesenhar, uma vez.
    pub fn take_change(&mut self) -> Change {
        core::mem::replace(&mut self.change, Change::None)
    }

    /// Linhas da tela que são da faixa agora.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.open().map_or(STRIP_HEIGHT, |r| r.panel.height)
    }

    /// Os pixels opacos (`XRGB8888`, a tela de largura) das `rows` linhas a
    /// partir de `y`; `rows` até [`BAND`].
    pub fn band(&mut self, y: u32, rows: u32) -> &[u8] {
        let open = self.requests.iter().find(|r| r.answer == Answer::Pending);
        let open = open.map(|r| (&r.panel, r.secret.len));
        let open = open.map(|(panel, typed)| (panel, typed, self.hover));
        self.view.band(y, rows, self.minute, open)
    }

    fn open(&self) -> Option<&Request> {
        self.requests.iter().find(|r| r.answer == Answer::Pending)
    }

    fn open_mut(&mut self) -> Option<&mut Request> {
        self.requests
            .iter_mut()
            .find(|r| r.answer == Answer::Pending)
    }

    fn find(&self, owner: u64, id: u32) -> Result<usize, Error> {
        self.requests
            .iter()
            .position(|r| r.owner == owner && r.id == id)
            .ok_or(Error::BadRequest)
    }

    fn armed(&self, now: u64) -> bool {
        self.shown_at
            .is_some_and(|t| now >= t.saturating_add(ARM_NS))
    }

    fn close(&mut self, answer: Answer) -> Option<u64> {
        let r = self.open_mut()?;
        r.answer = match r.kind {
            Kind::Alert => Answer::Accepted,
            _ => answer,
        };
        if r.answer == Answer::Refused {
            r.secret = Secret::new();
        }
        let owner = r.owner;
        self.turn();
        Some(owner)
    }

    /// O pedido aberto passou a ser outro, ou nenhum.
    fn turn(&mut self) {
        self.shown_at = None;
        self.held.clear();
        self.button = true;
        self.hover = None;
        self.change = Change::Screen;
    }
}

#[cfg(test)]
#[allow(
    clippy::manual_assert_eq,
    reason = "comparar quadros inteiros: o assert_eq imprimiria os pixels"
)]
mod tests;
