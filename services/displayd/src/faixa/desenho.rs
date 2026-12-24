//! Desenho da faixa (ADR 0075, itens 6 e 7): texto e retângulos do `forge`
//! com a fonte da imagem, em tiras de [`BAND`] linhas para o `displayd` não
//! guardar o painel inteiro.

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Face, FillRule, Fx, Paint, Path, Style, Target, from_px};
use gpu_hal::Rect;
use ofont::Font;

use super::{Button, Kind};
use crate::compositor::{STRIP_COLOR, STRIP_HEIGHT};

/// Linhas por tira.
pub const BAND: u32 = 32;

/// A fonte da interface, conferida por SHA-256 no `xtask check`.
const FONT: &[u8] = include_bytes!("../../../../data/fonts/Inter-Medium.ttf");
/// Teto do cache de glifos.
const GLYPHS: usize = 64 * 1024;

/// Largura máxima da coluna do pedido e margem dela na tela.
const COLUMN: u32 = 640;
const MARGIN: u32 = 16;
/// Espaço entre os blocos do pedido e dentro da caixa do resumo.
const GAP: u32 = 12;
const PAD: u32 = 10;
const BUTTON_W: u32 = 144;
const BUTTON_H: u32 = 32;
const FIELD_H: u32 = 32;
/// Folga para um ponto da senha: os que não cabem no campo não aparecem.
const DOT_W: u32 = 9;
/// Largura do aro do botão sob o ponteiro.
const RING: u32 = 3;
/// Fio colorido no fim da faixa aberta.
const EDGE: u32 = 3;
/// Largura mínima para os textos dos lados da barra.
const SIDES_W: u32 = 400;

/// (tamanho do texto, altura da linha), em pixels.
const BAR: (i32, u32) = (13, STRIP_HEIGHT);
const TITLE: (i32, u32) = (18, 24);
const NOTE: (i32, u32) = (12, 18);
const BODY: (i32, u32) = (15, 20);

const TEXT: Color = Color::rgb(0xe8, 0xee, 0xf2);
const MUTED: Color = Color::rgb(0x9f, 0xb0, 0xbd);
const DARK: Color = Color::rgb(0x12, 0x18, 0x1d);
const OUTLINE: Color = Color::rgb(0x3a, 0x46, 0x50);

const fn accent(kind: Kind) -> Color {
    match kind {
        Kind::Confirm => Color::rgb(0xe6, 0xa8, 0x3c),
        Kind::Password => Color::rgb(0x5a, 0xb4, 0xe6),
        Kind::Alert => Color::rgb(0xf0, 0x78, 0x6e),
    }
}

fn style(size: i32) -> Style {
    Style::new(from_px(size))
}

/// Um pedido já diagramado; os retângulos são da tela.
pub struct Panel {
    kind: Kind,
    title: Vec<String>,
    summary: Vec<String>,
    column: Rect,
    /// A caixa do texto do pedinte.
    quote: Rect,
    /// O campo da senha.
    field: Option<Rect>,
    pub accept: Rect,
    pub refuse: Option<Rect>,
    /// Linhas da tela que a faixa ocupa.
    pub height: u32,
}

/// A fonte e a tira em desenho.
pub struct View {
    /// `None` se a fonte embutida for recusada: sem texto não há pedido.
    face: Option<Face<'static>>,
    width: u32,
    height: u32,
    pixels: Vec<u32>,
    bytes: Vec<u8>,
}

/// Quebra `text` em linhas de até `max` de largura, nos espaços; palavra
/// maior que a linha é cortada onde couber.
fn wrap(face: &Face<'_>, text: &str, size: i32, max: Fx) -> Vec<String> {
    let fits = |s: &str| face.measure(s, style(size)) <= max;
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let joined = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        if fits(&joined) {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(core::mem::take(&mut line));
        }
        for c in word.chars() {
            line.push(c);
            if !fits(&line) && line.chars().nth(1).is_some() {
                line.pop();
                lines.push(core::mem::replace(&mut line, c.into()));
            }
        }
    }
    lines.push(line);
    lines
}

impl View {
    pub fn new(width: u32, height: u32) -> Self {
        // De uma vez: crescer aos poucos espalharia blocos pelo heap.
        let band = width as usize * BAND as usize;
        Self {
            face: Font::parse(FONT).ok().map(|f| Face::new(f, GLYPHS)),
            width,
            height,
            pixels: Vec::with_capacity(band),
            bytes: Vec::with_capacity(4 * band),
        }
    }

    /// Diagrama um pedido; `None` se não couber inteiro na tela.
    pub fn panel(&self, kind: Kind, name: &str, summary: &str) -> Option<Panel> {
        let face = self.face.as_ref()?;
        let w = self.width.saturating_sub(2 * MARGIN).min(COLUMN);
        // Os dois botões lado a lado.
        if w < 2 * BUTTON_W + GAP {
            return None;
        }
        let x = (self.width - w) / 2;
        let title = match kind {
            Kind::Confirm => format!("{name} pede a sua confirmação"),
            Kind::Password => format!("{name} pede a sua senha"),
            Kind::Alert => format!("Alerta de {name}"),
        };
        let px = |v: u32| from_px(v.cast_signed());
        let title = wrap(face, &title, TITLE.0, px(w));
        let summary = wrap(face, summary, BODY.0, px(w - 2 * PAD));
        let rows = |lines: &[String], h: u32| u32::try_from(lines.len()).unwrap_or(u32::MAX) * h;
        let top = STRIP_HEIGHT + GAP;
        let quote_y = top + rows(&title, TITLE.1) + NOTE.1 + GAP / 2;
        let quote = Rect::new(x, quote_y, w, rows(&summary, BODY.1) + 2 * PAD);
        let mut y = quote.y + quote.h + GAP;
        let field = (kind == Kind::Password).then(|| Rect::new(x, y, w, FIELD_H));
        if field.is_some() {
            y += FIELD_H + GAP;
        }
        let accept = Rect::new(x + w - BUTTON_W, y, BUTTON_W, BUTTON_H);
        let refuse = (kind != Kind::Alert).then(|| Rect::new(x, y, BUTTON_W, BUTTON_H));
        let height = y + BUTTON_H + GAP + EDGE;
        (height <= self.height).then_some(Panel {
            kind,
            title,
            summary,
            column: Rect::new(x, top, w, height - top),
            quote,
            field,
            accept,
            refuse,
            height,
        })
    }

    /// As linhas `y..y + rows` da faixa. `open` é o pedido aberto, quantos
    /// caracteres da senha já foram digitados e o botão sob o ponteiro.
    pub fn band(
        &mut self,
        y: u32,
        rows: u32,
        minute: Option<u16>,
        open: Option<(&Panel, usize, Option<Button>)>,
    ) -> &[u8] {
        let rows = rows.min(BAND);
        let len = self.width as usize * rows as usize;
        self.pixels.clear();
        self.pixels.resize(len, STRIP_COLOR);
        if let Some(face) = self.face.as_mut().filter(|_| len > 0) {
            let mut target = Target {
                pixels: &mut self.pixels,
                width: self.width.cast_signed(),
                height: rows.cast_signed(),
                stride: self.width as usize,
            };
            let mut pen = Pen {
                canvas: Canvas::new(&mut target),
                face,
                top: y.cast_signed(),
                rows: rows.cast_signed(),
            };
            let alert = open.is_some_and(|(p, ..)| p.kind == Kind::Alert);
            pen.bar(self.width, minute, alert);
            if let Some((panel, typed, hover)) = open {
                pen.panel(self.width, panel, typed, hover);
            }
        }
        self.bytes.clear();
        for p in &self.pixels {
            self.bytes.extend_from_slice(&p.to_le_bytes());
        }
        &self.bytes
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

/// Desenha em coordenadas da tela numa tira que começa na linha `top`.
struct Pen<'a, 'b, 'c> {
    canvas: Canvas<'a, 'b>,
    face: &'c mut Face<'static>,
    top: i32,
    rows: i32,
}

impl Pen<'_, '_, '_> {
    /// `text` numa linha de altura `size.1` com o topo em `r.y`, alinhado
    /// na largura de `r`.
    fn text(&mut self, r: Rect, size: (i32, u32), align: Align, text: &str, color: Color) {
        let y = r.y.cast_signed() - self.top;
        // Fora da tira, com folga para acentos e descendentes.
        if y > self.rows + size.0 || y + size.1.cast_signed() < -size.0 {
            return;
        }
        let style = style(size.0);
        let free = from_px(r.w.cast_signed()) - self.face.measure(text, style);
        let x = from_px(r.x.cast_signed())
            + match align {
                Align::Left => 0,
                Align::Center => free / 2,
                Align::Right => free,
            };
        let m = self.face.metrics(style);
        let slack = from_px(size.1.cast_signed()) - m.ascent - m.descent;
        let baseline = from_px(y) + slack / 2 + m.ascent;
        self.face.draw(
            &mut self.canvas,
            x,
            baseline,
            text,
            style,
            &Paint::Solid(color),
        );
    }

    /// Retângulo de cantos redondos.
    fn rounded(&mut self, r: Rect, color: Color) {
        let px = |v: u32| from_px(v.cast_signed());
        let y = px(r.y) - from_px(self.top);
        let path = Path::rounded_rect(px(r.x), y, px(r.w), px(r.h), from_px(6));
        self.canvas
            .fill_path(&path, FillRule::NonZero, &Paint::Solid(color));
    }

    /// A barra do topo: estado de segurança, hora e nuvem. Na v1 nada liga a
    /// nuvem (ADR 0041, item 9), então o texto dela é fixo.
    fn bar(&mut self, width: u32, minute: Option<u16>, alert: bool) {
        let bar = Rect::new(
            MARGIN,
            0,
            width.saturating_sub(2 * MARGIN).max(1),
            STRIP_HEIGHT,
        );
        let clock = minute.map_or_else(
            || "--:--".to_owned(),
            |m| format!("{:02}:{:02} UTC", m / 60, m % 60),
        );
        self.text(bar, BAR, Align::Center, &clock, TEXT);
        if width >= SIDES_W {
            let (state, color) = if alert {
                ("Alerta em aberto", accent(Kind::Alert))
            } else {
                ("Sem alertas", MUTED)
            };
            self.text(bar, BAR, Align::Left, state, color);
            self.text(bar, BAR, Align::Right, "Nuvem desligada", MUTED);
        }
    }

    fn panel(&mut self, width: u32, p: &Panel, typed: usize, hover: Option<Button>) {
        let row = |y: u32| Rect::new(p.column.x, y, p.column.w, 0);
        let mut y = p.column.y;
        for line in &p.title {
            self.text(row(y), TITLE, Align::Left, line, accent(p.kind));
            y += TITLE.1;
        }
        let note = "Texto escrito pelo serviço, não pelo sistema:";
        self.text(row(y), NOTE, Align::Left, note, MUTED);
        self.rounded(p.quote, DARK);
        let mut at = Rect::new(p.quote.x + PAD, p.quote.y + PAD, p.quote.w - 2 * PAD, 0);
        for line in &p.summary {
            self.text(at, BODY, Align::Left, line, TEXT);
            at.y += BODY.1;
        }
        if let Some(f) = p.field {
            self.rounded(f, OUTLINE);
            let (text, color) = if typed == 0 {
                ("Digite a senha".to_owned(), MUTED)
            } else {
                ("•".repeat(typed.min((f.w / DOT_W) as usize)), TEXT)
            };
            let at = Rect::new(f.x + PAD, f.y, f.w - 2 * PAD, 0);
            self.text(at, (BODY.0, FIELD_H), Align::Left, &text, color);
        }
        let label = match p.kind {
            Kind::Confirm => "Confirmar (Enter)",
            Kind::Password => "Enviar (Enter)",
            Kind::Alert => "Entendi (Enter)",
        };
        if hover == Some(Button::Accept) {
            self.ring(p.accept);
        }
        self.button(p.accept, label, accent(p.kind), DARK);
        if let Some(r) = p.refuse {
            if hover == Some(Button::Refuse) {
                self.ring(r);
            }
            self.button(r, "Recusar (Esc)", OUTLINE, TEXT);
        }
        let edge = Rect::new(0, p.height - EDGE, width, EDGE);
        let y0 = edge.y.cast_signed() - self.top;
        self.canvas.fill_rect(
            forge::Rect::new(0, y0, width.cast_signed(), y0 + EDGE.cast_signed()),
            &Paint::Solid(accent(p.kind)),
        );
    }

    /// O aro do botão sob o ponteiro, desenhado por baixo dele.
    fn ring(&mut self, r: Rect) {
        let out = Rect::new(r.x - RING, r.y - RING, r.w + 2 * RING, r.h + 2 * RING);
        self.rounded(out, TEXT);
    }

    fn button(&mut self, r: Rect, label: &str, fill: Color, text: Color) {
        self.rounded(r, fill);
        self.text(r, (BAR.0, BUTTON_H), Align::Center, label, text);
    }
}
