//! `GSUB`: substituição simples (tipo 1), múltipla (2) e ligadura (4).

use crate::Font;
use crate::layout::{Layout, coverage_index};
use crate::reader::{i16_at, tail, u16_at, usz};

const EXT: u16 = 7;

/// Maior número de glifos produzidos por uma substituição.
pub const MAX_OUT: usize = 8;

/// Resultado de [`Font::substitute`]: `consumed` glifos da entrada viraram
/// os `produced` primeiros de `out`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Substitution {
    /// Glifos consumidos da entrada.
    pub consumed: usize,
    /// Glifos escritos em `out`.
    pub produced: usize,
}

fn single(sub: &[u8], g: u16) -> Option<u16> {
    let ci = coverage_index(tail(sub, usz(sub, 2)?)?, g)?;
    match u16_at(sub, 0)? {
        1 => Some(g.wrapping_add_signed(i16_at(sub, 4)?)),
        2 if ci < usz(sub, 4)? => u16_at(sub, 6 + 2 * ci),
        _ => None,
    }
}

fn multiple(sub: &[u8], g: u16, out: &mut [u16; MAX_OUT]) -> Option<usize> {
    if u16_at(sub, 0)? != 1 {
        return None;
    }
    let ci = coverage_index(tail(sub, usz(sub, 2)?)?, g)?;
    if ci >= usz(sub, 4)? {
        return None;
    }
    let seq = tail(sub, usz(sub, 6 + 2 * ci)?)?;
    let n = usz(seq, 0)?;
    if n == 0 || n > MAX_OUT {
        return None;
    }
    for (i, o) in out.iter_mut().take(n).enumerate() {
        *o = u16_at(seq, 2 + 2 * i)?;
    }
    Some(n)
}

fn ligature(sub: &[u8], glyphs: &[u16]) -> Option<(u16, usize)> {
    if u16_at(sub, 0)? != 1 {
        return None;
    }
    let ci = coverage_index(tail(sub, usz(sub, 2)?)?, *glyphs.first()?)?;
    if ci >= usz(sub, 4)? {
        return None;
    }
    let set = tail(sub, usz(sub, 6 + 2 * ci)?)?;
    for k in 0..usz(set, 0)? {
        let lig = tail(set, usz(set, 2 + 2 * k)?)?;
        let comps = usz(lig, 2)?;
        if comps == 0 || comps > glyphs.len() {
            continue;
        }
        let ok = (1..comps).all(|i| u16_at(lig, 2 + 2 * i) == Some(glyphs[i]));
        if ok {
            return Some((u16_at(lig, 0)?, comps));
        }
    }
    None
}

impl Layout<'_> {
    pub(crate) fn substitute(
        &self,
        tag: [u8; 4],
        glyphs: &[u16],
        out: &mut [u16; MAX_OUT],
    ) -> Option<Substitution> {
        let first = *glyphs.first()?;
        self.find(tag, |lk| {
            lk.subtables(EXT).find_map(|(ty, sub)| match ty {
                1 => single(sub, first).map(|g| {
                    out[0] = g;
                    Substitution {
                        consumed: 1,
                        produced: 1,
                    }
                }),
                2 => multiple(sub, first, out).map(|n| Substitution {
                    consumed: 1,
                    produced: n,
                }),
                4 => ligature(sub, glyphs).map(|(g, n)| {
                    out[0] = g;
                    Substitution {
                        consumed: n,
                        produced: 1,
                    }
                }),
                _ => None,
            })
        })
    }
}

impl Font<'_> {
    /// Aplica a primeira substituição da característica `tag` (`liga`,
    /// `ccmp`, `locl`...) que casar com o início de `glyphs`. Devolve
    /// quantos glifos consumiu e quantos pôs em `out`. Cabe a quem chama
    /// andar pela sequência e escolher as características.
    #[must_use]
    pub fn substitute(
        &self,
        tag: [u8; 4],
        glyphs: &[u16],
        out: &mut [u16; MAX_OUT],
    ) -> Option<Substitution> {
        let s = self.gsub.as_ref()?.substitute(tag, glyphs, out)?;
        // Glifo fora da fonte não passa adiante.
        out[..s.produced]
            .iter()
            .all(|&g| g < self.num_glyphs)
            .then_some(s)
    }
}
