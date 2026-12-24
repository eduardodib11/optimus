//! Composição das superfícies (ADR 0074, itens 2 a 5 e 11): três camadas
//! fixas abaixo da Faixa de Confiança. A área dos clientes é a tela menos a
//! faixa, e toda superfície é recortada nela antes da cópia: nenhum pixel de
//! cliente chega à faixa.

use crate::cursor;
use crate::faixa::{BAND, Change, Strip};
use gpu_hal::{Command, Device, Error as HalError, Queue, Rect, Source};

/// Altura da Faixa de Confiança, em pixels (escala 1).
pub const STRIP_HEIGHT: u32 = 28;
/// Fundo da faixa (`0xAARRGGBB`).
pub const STRIP_COLOR: u32 = 0xff20_2830;
/// Preto com alfa, em ladrilhos: escurece os clientes enquanto a faixa espera
/// uma resposta.
const SHADE_SIDE: u32 = 64;
static SHADE: [[u8; 4]; (SHADE_SIDE * SHADE_SIDE) as usize] =
    [[0, 0, 0, 0xa0]; (SHADE_SIDE * SHADE_SIDE) as usize];
/// Fundo da área dos clientes onde não há superfície.
pub const BACKGROUND: u32 = 0xff10_1014;
/// Clientes com superfície ao mesmo tempo.
pub const MAX_CLIENTS: usize = 8;
/// Superfícies por cliente.
pub const MAX_PER_CLIENT: usize = 4;
/// Superfícies ao mesmo tempo.
pub const MAX_SURFACES: usize = MAX_CLIENTS * MAX_PER_CLIENT;
/// Lado máximo de uma superfície.
pub const MAX_SIDE: u32 = 4096;
/// Retângulos de dano por `present`.
pub const MAX_DAMAGE: usize = 16;
/// Retângulos de dano acumulados antes de virarem um só.
const PENDING: usize = 16;

/// Camada da superfície, de baixo para cima.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    /// Só o `cockpit`.
    Shell,
    /// O app em tela cheia.
    App,
    /// O mini-HUD do `cockpit` sobre o app, no canto inferior direito.
    Overlay,
}

/// Geometria pedida para uma superfície `ARGB8888` pré-multiplicada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    /// Camada.
    pub role: Role,
    /// Largura em pixels.
    pub width: u32,
    /// Altura em pixels.
    pub height: u32,
    /// Bytes por linha, múltiplo de 16.
    pub stride: u32,
}

/// Recusas do compositor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Geometria inválida.
    BadBuffer,
    /// Superfície inexistente ou de outro cliente.
    BadSurface,
    /// Passou de um limite (clientes, superfícies ou retângulos).
    Limit,
}

/// Uma superfície na tela, para o roteamento da entrada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visible {
    /// Id da superfície.
    pub id: u32,
    /// Badge do dono.
    pub owner: u64,
    /// Camada.
    pub role: Role,
    /// A parte visível, em pixels da tela (o canto é o da superfície).
    pub area: Rect,
}

/// Os donos de superfícies apresentadas num quadro composto.
#[derive(Clone, Copy, Debug, Default)]
pub struct Signals {
    owners: [u64; MAX_CLIENTS],
    count: usize,
}

impl Signals {
    /// Os donos (badges), sem repetição e em ordem crescente.
    #[must_use]
    pub fn owners(&self) -> &[u64] {
        &self.owners[..self.count]
    }

    fn add(&mut self, owner: u64) {
        if self.count < MAX_CLIENTS && !self.owners().contains(&owner) {
            self.owners[self.count] = owner;
            self.count += 1;
            self.owners[..self.count].sort_unstable();
        }
    }
}

struct Surface<P> {
    owner: u64,
    id: u32,
    spec: Spec,
    pixels: P,
    /// Só é composta depois do primeiro `present`.
    visible: bool,
    /// `present` ainda não composto.
    presented: bool,
}

/// O estado da composição. `P` são os pixels de uma superfície (no serviço,
/// o mapeamento só de leitura do `MemoryObject` do cliente).
pub struct Compositor<P> {
    width: u32,
    height: u32,
    slots: [Option<Surface<P>>; MAX_SURFACES],
    next_id: u32,
    /// Posição da ponta do cursor na tela.
    cursor: Option<(u32, u32)>,
    damage: [Rect; PENDING],
    damaged: usize,
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = a.x.saturating_add(a.w).min(b.x.saturating_add(b.w));
    let bottom = a.y.saturating_add(a.h).min(b.y.saturating_add(b.h));
    (right > x && bottom > y).then(|| Rect::new(x, y, right - x, bottom - y))
}

fn union(a: Rect, b: Rect) -> Rect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Rect::new(x, y, right - x, bottom - y)
}

/// Escurece `area` do quadro.
fn shade<D: Device>(queue: &mut Queue<'_, D>, area: Rect) -> Result<(), HalError> {
    let step = SHADE_SIDE as usize;
    for y in (0..area.h).step_by(step) {
        for x in (0..area.w).step_by(step) {
            let (w, h) = (SHADE_SIDE.min(area.w - x), SHADE_SIDE.min(area.h - y));
            queue.submit(&[Command::Blend {
                src: Source {
                    pixels: SHADE.as_flattened(),
                    width: SHADE_SIDE,
                    height: SHADE_SIDE,
                    stride: SHADE_SIDE * 4,
                },
                src_rect: Rect::new(0, 0, w, h),
                dx: area.x + x,
                dy: area.y + y,
            }])?;
        }
    }
    Ok(())
}

fn cursor_rect((x, y): (u32, u32)) -> Rect {
    Rect::new(x, y, cursor::WIDTH, cursor::HEIGHT)
}

/// Desenha a parte do cursor que cai em `area`.
fn paint_cursor<D: Device>(
    queue: &mut Queue<'_, D>,
    (x, y): (u32, u32),
    area: Rect,
) -> Result<(), HalError> {
    let Some(rect) = intersect(cursor_rect((x, y)), area) else {
        return Ok(());
    };
    queue.submit(&[Command::Blend {
        src: Source {
            pixels: cursor::PIXELS.as_flattened(),
            width: cursor::WIDTH,
            height: cursor::HEIGHT,
            stride: cursor::WIDTH * 4,
        },
        src_rect: Rect::new(rect.x - x, rect.y - y, rect.w, rect.h),
        dx: rect.x,
        dy: rect.y,
    }])?;
    Ok(())
}

/// Copia a parte `rect` da faixa, tira a tira, sem mistura com o que está
/// embaixo.
fn paint_strip<D: Device>(
    queue: &mut Queue<'_, D>,
    strip: &mut Strip,
    width: u32,
    rect: Rect,
) -> Result<(), HalError> {
    let end = rect.y + rect.h;
    for y in (rect.y..end).step_by(BAND as usize) {
        let rows = BAND.min(end - y);
        queue.submit(&[Command::Copy {
            src: Source {
                pixels: strip.band(y, rows),
                width,
                height: rows,
                stride: width * 4,
            },
            src_rect: Rect::new(rect.x, 0, rect.w, rows),
            dx: rect.x,
            dy: y,
        }])?;
    }
    Ok(())
}

impl<P: AsRef<[u8]>> Compositor<P> {
    /// Compositor para uma tela de `width` x `height`. Nasce com a tela toda
    /// por desenhar, para a faixa aparecer no primeiro quadro.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let mut c = Self {
            width,
            height,
            slots: core::array::from_fn(|_| None),
            next_id: 1,
            cursor: None,
            damage: [Rect::new(0, 0, 0, 0); PENDING],
            damaged: 0,
        };
        c.invalidate();
        c
    }

    /// Confere a geometria e os limites e devolve a vaga (menor que
    /// [`MAX_SURFACES`]) onde [`Compositor::insert`] vai pôr a superfície.
    ///
    /// # Errors
    /// [`Error::BadBuffer`] para geometria inválida e [`Error::Limit`].
    pub fn reserve(&self, owner: u64, spec: &Spec) -> Result<usize, Error> {
        let sides = 1..=MAX_SIDE;
        if !sides.contains(&spec.width)
            || !sides.contains(&spec.height)
            || !spec.stride.is_multiple_of(16)
            || spec.stride < spec.width * 4
            || spec.stride > MAX_SIDE * 4
        {
            return Err(Error::BadBuffer);
        }
        let mine = self.iter().filter(|s| s.owner == owner).count();
        let mut clients = Signals::default();
        self.iter().for_each(|s| clients.add(s.owner));
        if mine >= MAX_PER_CLIENT || (mine == 0 && clients.owners().len() >= MAX_CLIENTS) {
            return Err(Error::Limit);
        }
        self.slots
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Limit)
    }

    /// Põe a superfície na vaga de [`Compositor::reserve`] e devolve o id
    /// dela. `pixels` tem pelo menos `stride * height` bytes.
    pub fn insert(&mut self, slot: usize, owner: u64, spec: Spec, pixels: P) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.slots[slot] = Some(Surface {
            owner,
            id,
            spec,
            pixels,
            visible: false,
            presented: false,
        });
        id
    }

    /// `present`: os danos são em coordenadas da superfície; lista vazia é a
    /// superfície inteira, como o primeiro `present`.
    ///
    /// # Errors
    /// [`Error::Limit`] com mais de [`MAX_DAMAGE`] retângulos e
    /// [`Error::BadSurface`].
    pub fn present(&mut self, owner: u64, id: u32, damage: &[Rect]) -> Result<(), Error> {
        if damage.len() > MAX_DAMAGE {
            return Err(Error::Limit);
        }
        let s = self
            .slots
            .iter_mut()
            .flatten()
            .find(|s| s.id == id && s.owner == owner)
            .ok_or(Error::BadSurface)?;
        let first = !s.visible;
        s.visible = true;
        s.presented = true;
        let spec = s.spec;
        let area = self.placement(&spec);
        let whole = Rect::new(0, 0, spec.width, spec.height);
        if first || damage.is_empty() {
            self.damage_screen(area);
            return Ok(());
        }
        for r in damage {
            if let Some(r) = intersect(*r, whole) {
                let (x, y) = self.origin(&spec);
                let at = Rect::new(x + r.x, y + r.y, r.w, r.h);
                self.damage_screen(area.and_then(|a| intersect(at, a)));
            }
        }
        Ok(())
    }

    /// Tira a superfície e redesenha o que ela cobria.
    ///
    /// # Errors
    /// [`Error::BadSurface`].
    pub fn destroy(&mut self, owner: u64, id: u32) -> Result<(), Error> {
        let i = self
            .slots
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.id == id && s.owner == owner))
            .ok_or(Error::BadSurface)?;
        self.remove(i);
        Ok(())
    }

    /// Uma chamada de `owner` prova que o serviço dele está numa geração nova
    /// (a metade alta do badge): as superfícies das gerações antigas são de
    /// um cliente morto (o modelo da ADR 0072). Devolve quantas saíram.
    pub fn reap(&mut self, owner: u64) -> usize {
        let mut gone = 0;
        for i in 0..MAX_SURFACES {
            let dead = self.slots[i]
                .as_ref()
                .is_some_and(|s| s.owner != owner && s.owner & 0xFFFF_FFFF == owner & 0xFFFF_FFFF);
            if dead {
                self.remove(i);
                gone += 1;
            }
        }
        gone
    }

    /// As superfícies já apresentadas e com parte na tela.
    pub fn visible(&self) -> impl Iterator<Item = Visible> + '_ {
        self.iter().filter(|s| s.visible).filter_map(|s| {
            Some(Visible {
                id: s.id,
                owner: s.owner,
                role: s.spec.role,
                area: self.placement(&s.spec)?,
            })
        })
    }

    /// Move, mostra ou esconde o cursor do mouse.
    pub fn set_cursor(&mut self, at: Option<(u32, u32)>) {
        if at == self.cursor {
            return;
        }
        for at in [self.cursor, at] {
            let rect = at.and_then(|at| intersect(cursor_rect(at), self.client_area()));
            self.damage_screen(rect);
        }
        self.cursor = at;
    }

    /// Marca a tela inteira para redesenho.
    pub fn invalidate(&mut self) {
        let all = Rect::new(0, 0, self.width, self.height);
        self.damage_screen(Some(all));
    }

    /// Há o que compor, ou um `present` por responder?
    #[must_use]
    pub fn pending(&self) -> bool {
        self.damaged > 0 || self.iter().any(|s| s.presented)
    }

    /// Compõe só os retângulos com dano e os mostra pelo dispositivo, com a
    /// faixa por último, sobre todas as camadas. Devolve os clientes cujos
    /// `present` entraram no quadro (o buffer deles está livre).
    ///
    /// # Errors
    /// Os da fila; o dano continua pendente.
    pub fn compose<D: Device>(
        &mut self,
        queue: &mut Queue<'_, D>,
        strip: &mut Strip,
    ) -> Result<Signals, HalError> {
        let mut signals = Signals::default();
        let trusted = Rect::new(0, 0, self.width, strip.height());
        match strip.take_change() {
            Change::None => {}
            Change::Strip => self.damage_screen(Some(trusted)),
            Change::Screen => self.invalidate(),
        }
        if !self.pending() {
            return Ok(signals);
        }
        let mut order: [usize; MAX_SURFACES] = core::array::from_fn(|i| i);
        order.sort_unstable_by_key(|&i| self.slots[i].as_ref().map(|s| (s.spec.role, s.id)));
        let screen = Rect::new(0, 0, self.width, self.height);
        for d in &self.damage[..self.damaged] {
            if let Some(area) = intersect(*d, self.client_area()) {
                queue.submit(&[Command::Fill {
                    rect: area,
                    color: BACKGROUND,
                }])?;
                for s in order.iter().filter_map(|&i| self.slots[i].as_ref()) {
                    let Some(rect) = self.placement(&s.spec).and_then(|p| intersect(p, area))
                    else {
                        continue;
                    };
                    if !s.visible {
                        continue;
                    }
                    let (x, y) = self.origin(&s.spec);
                    queue.submit(&[Command::Blend {
                        src: Source {
                            pixels: s.pixels.as_ref(),
                            width: s.spec.width,
                            height: s.spec.height,
                            stride: s.spec.stride,
                        },
                        src_rect: Rect::new(rect.x - x, rect.y - y, rect.w, rect.h),
                        dx: rect.x,
                        dy: rect.y,
                    }])?;
                }
                if strip.capturing() {
                    shade(queue, area)?;
                }
                // Antes da faixa, que o cobre onde os dois se encontram.
                if let Some(at) = self.cursor {
                    paint_cursor(queue, at, area)?;
                }
            }
            if let Some(rect) = intersect(*d, trusted).and_then(|r| intersect(r, screen)) {
                paint_strip(queue, strip, self.width, rect)?;
            }
            if let Some(rect) = intersect(*d, screen) {
                queue.submit(&[Command::Present(rect)])?;
            }
        }
        self.damaged = 0;
        for s in self.slots.iter_mut().flatten() {
            if core::mem::take(&mut s.presented) {
                signals.add(s.owner);
            }
        }
        Ok(signals)
    }

    fn iter(&self) -> impl Iterator<Item = &Surface<P>> {
        self.slots.iter().flatten()
    }

    fn client_area(&self) -> Rect {
        Rect::new(
            0,
            STRIP_HEIGHT,
            self.width,
            self.height.saturating_sub(STRIP_HEIGHT),
        )
    }

    /// Canto da superfície na tela: o compositor decide, pela camada.
    fn origin(&self, spec: &Spec) -> (u32, u32) {
        match spec.role {
            Role::Shell | Role::App => (0, STRIP_HEIGHT),
            Role::Overlay => (
                self.width.saturating_sub(spec.width),
                self.height.saturating_sub(spec.height).max(STRIP_HEIGHT),
            ),
        }
    }

    /// A parte visível da superfície, já dentro da área dos clientes.
    fn placement(&self, spec: &Spec) -> Option<Rect> {
        let (x, y) = self.origin(spec);
        intersect(Rect::new(x, y, spec.width, spec.height), self.client_area())
    }

    fn remove(&mut self, i: usize) {
        if let Some(s) = self.slots[i].take()
            && s.visible
        {
            let area = self.placement(&s.spec);
            self.damage_screen(area);
        }
    }

    fn damage_screen(&mut self, rect: Option<Rect>) {
        let Some(rect) = rect.filter(|r| r.w > 0 && r.h > 0) else {
            return;
        };
        let inside = |a: Rect, b: Rect| intersect(a, b) == Some(a);
        if self.damage[..self.damaged].iter().any(|&d| inside(rect, d)) {
            return;
        }
        // O que o novo retângulo cobre sai da lista.
        let mut kept = 0;
        for i in 0..self.damaged {
            if !inside(self.damage[i], rect) {
                self.damage[kept] = self.damage[i];
                kept += 1;
            }
        }
        self.damaged = kept;
        if self.damaged == PENDING {
            self.damage[0] = self.damage.iter().copied().fold(rect, union);
            self.damaged = 1;
        } else {
            self.damage[self.damaged] = rect;
            self.damaged += 1;
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::manual_assert_eq,
    reason = "comparar quadros inteiros: o assert_eq imprimiria os pixels"
)]
mod tests;
