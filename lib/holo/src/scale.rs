//! Escala da interface, de 100 a 300 % (ADR 0041, item 8).
//!
//! A árvore é descrita em px lógicos; [`Tree::scaled`] devolve a cópia em px
//! de tela, que é a que passa por [`crate::layout`] e [`crate::paint`]. A
//! árvore lógica (onde o [`crate::Animator`] mexe) não muda, então trocar a
//! escala não acumula arredondamento.

use crate::tree::{Dim, Edges, Kind, MAX_DIM, Node, Style, Tree};

/// Escala em por cento, sempre entre [`Scale::MIN`] e [`Scale::MAX`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scale(u16);

impl Scale {
    /// Menor escala.
    pub const MIN: u16 = 100;
    /// Maior escala.
    pub const MAX: u16 = 300;

    /// Escala de `percent` por cento, limitada à faixa.
    #[must_use]
    pub fn new(percent: u16) -> Self {
        Self(percent.clamp(Self::MIN, Self::MAX))
    }

    /// O valor em por cento.
    #[must_use]
    pub const fn percent(self) -> u16 {
        self.0
    }

    /// `v` px lógicos em px de tela, arredondando ao mais próximo (meio para
    /// longe do zero) e limitado a ±[`MAX_DIM`].
    #[must_use]
    pub fn px(self, v: i32) -> i32 {
        let n = i64::from(v) * i64::from(self.0);
        let r = (n + 50 * n.signum()) / 100;
        r.clamp(-i64::from(MAX_DIM), i64::from(MAX_DIM)) as i32
    }

    fn dim(self, d: Dim) -> Dim {
        match d {
            Dim::Auto => Dim::Auto,
            Dim::Px(v) => Dim::Px(self.px(v)),
        }
    }

    fn edges(self, e: Edges) -> Edges {
        Edges {
            l: self.px(e.l),
            t: self.px(e.t),
            r: self.px(e.r),
            b: self.px(e.b),
        }
    }

    fn style(self, s: &Style) -> Style {
        let mut o = s.clone();
        o.width = self.dim(s.width);
        o.height = self.dim(s.height);
        o.basis = self.dim(s.basis);
        o.margin = self.edges(s.margin);
        o.padding = self.edges(s.padding);
        o.gap = self.px(s.gap);
        o.radius = self.px(s.radius);
        o.border = s.border.map(|mut b| {
            b.width = self.px(b.width);
            b
        });
        o.offset = (self.px(s.offset.0), self.px(s.offset.1));
        o
    }
}

impl Default for Scale {
    fn default() -> Self {
        Self(Self::MIN)
    }
}

impl Tree {
    /// Cópia da árvore com todas as medidas em `scale`. Os [`crate::NodeId`]
    /// continuam valendo na cópia; os retângulos saem zerados, até o próximo
    /// layout.
    #[must_use]
    pub fn scaled(&self, scale: Scale) -> Self {
        let nodes = self.nodes.iter().map(|n| Node {
            kind: match &n.kind {
                Kind::Box => Kind::Box,
                Kind::Text { text, size, color } => Kind::Text {
                    text: text.clone(),
                    size: scale.px(*size),
                    color: *color,
                },
                Kind::Image {
                    pixels,
                    width,
                    height,
                } => Kind::Image {
                    pixels: pixels.clone(),
                    width: *width,
                    height: *height,
                },
                Kind::Bars {
                    heights,
                    width,
                    gap,
                    color,
                } => Kind::Bars {
                    heights: heights.iter().map(|&h| scale.px(h)).collect(),
                    width: scale.px(*width),
                    gap: scale.px(*gap),
                    color: *color,
                },
                Kind::Plot {
                    points,
                    base,
                    area,
                    stroke,
                    color,
                } => Kind::Plot {
                    points: points.clone(),
                    base: *base,
                    area: *area,
                    stroke: scale.px(*stroke),
                    color: *color,
                },
            },
            style: scale.style(&n.style),
            children: n.children.clone(),
            rect: forge::Rect::new(0, 0, 0, 0),
            depth: n.depth,
        });
        Self {
            nodes: nodes.collect(),
        }
    }
}
