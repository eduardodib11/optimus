//! Shaping de latim, grego e cirílico: caractere → glifo, substituições
//! `GSUB` (`ccmp`, `liga`, `clig`, `tnum`), kerning do `GPOS` e marcas
//! combinantes sobre a base.
//!
//! Sem seleção de script ou idioma: as mesmas características valem para
//! os três alfabetos da v1. Texto de uma linha só; caracteres de controle
//! são ignorados.

use super::scale;
use crate::fixed::Fx;
use alloc::vec::Vec;
use ofont::{Font, MAX_OUT};

/// Maior número de caracteres de um trecho (o resto é descartado).
pub const MAX_CHARS: usize = 4096;

/// Glifo sentinela do ZWNJ (nunca casa com uma ligadura).
const BREAK: u16 = u16::MAX;

/// Características opcionais do shaping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features {
    /// Ligaduras (`liga` e `clig`).
    pub ligatures: bool,
    /// Kerning de pares.
    pub kerning: bool,
    /// Algarismos tabulares (`tnum`), para colunas de números.
    pub tabular: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            ligatures: true,
            kerning: true,
            tabular: false,
        }
    }
}

/// Glifo posicionado, em relação à origem do trecho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// Glifo da fonte.
    pub gid: u16,
    /// Deslocamento horizontal da origem do glifo.
    pub x: Fx,
    /// Deslocamento vertical (para baixo é positivo; marcas sobem).
    pub y: Fx,
}

/// Trecho formatado.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shaped {
    /// Glifos na ordem de desenho.
    pub glyphs: Vec<Placed>,
    /// Avanço total do trecho.
    pub advance: Fx,
}

fn is_combining(c: char) -> bool {
    matches!(u32::from(c), 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF
        | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

fn ignored(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}' | '\u{200b}' | '\u{200d}'..='\u{200f}' | '\u{feff}'
        )
}

/// Aplica a primeira substituição de `tags` em cada posição.
fn pass(font: &Font<'_>, gids: &[u16], tags: &[[u8; 4]]) -> Vec<u16> {
    let mut out = Vec::with_capacity(gids.len());
    let mut buf = [0u16; MAX_OUT];
    let mut i = 0;
    while i < gids.len() {
        let hit = tags
            .iter()
            .find_map(|&t| font.substitute(t, &gids[i..], &mut buf))
            .filter(|s| s.consumed >= 1 && s.produced <= MAX_OUT);
        if let Some(s) = hit {
            out.extend_from_slice(&buf[..s.produced]);
            i += s.consumed;
        } else {
            out.push(gids[i]);
            i += 1;
        }
    }
    out
}

/// Formata `text` no tamanho `size` (px por em, [`Fx`]).
#[must_use]
pub fn shape(font: &Font<'_>, text: &str, size: Fx, feat: Features) -> Shaped {
    let upem = font.units_per_em();
    let mut gids: Vec<u16> = Vec::new();
    let mut marks: Vec<u16> = Vec::new();
    for c in text.chars().take(MAX_CHARS) {
        if c == '\u{200c}' {
            gids.push(BREAK);
            continue;
        }
        if ignored(c) {
            continue;
        }
        let g = font.glyph_id(c);
        if g != 0 && is_combining(c) && !marks.contains(&g) {
            marks.push(g);
        }
        gids.push(g);
    }
    gids = pass(font, &gids, &[*b"ccmp"]);
    if feat.ligatures {
        gids = pass(font, &gids, &[*b"liga", *b"clig"]);
    }
    if feat.tabular {
        gids = pass(font, &gids, &[*b"tnum"]);
    }
    gids.retain(|&g| g != BREAK);

    let sc = |v: i64| scale(v, size, upem);
    let mut glyphs = Vec::with_capacity(gids.len());
    let mut pen: i64 = 0;
    // Última base: glifo e posição da caneta (unidades) onde foi posta.
    let mut base: Option<(u16, i64)> = None;
    for &g in &gids {
        if let (true, Some((bg, bpen))) = (marks.contains(&g), base) {
            let (dx, dy) = font.mark_offset(bg, g).unwrap_or((0, 0));
            glyphs.push(Placed {
                gid: g,
                x: sc(bpen + i64::from(dx)),
                y: -sc(i64::from(dy)),
            });
            continue;
        }
        if feat.kerning
            && let Some((bg, _)) = base
        {
            pen += i64::from(font.kerning(bg, g));
        }
        glyphs.push(Placed {
            gid: g,
            x: sc(pen),
            y: 0,
        });
        base = Some((g, pen));
        pen += i64::from(font.advance(g));
    }
    Shaped {
        glyphs,
        advance: sc(pen),
    }
}
