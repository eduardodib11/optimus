//! `GPOS`: ajuste de pares (kerning, tipo 2) e marca sobre base (tipo 4).

use core::cmp::Ordering;

use crate::Font;
use crate::layout::{Layout, anchor, class_of, coverage_index};
use crate::reader::{i16_at, tail, u16_at, usz};

const EXT: u16 = 9;

/// Tamanho de um registro de valor com o formato `vf` (bits 0 a 7).
fn value_size(vf: u16) -> usize {
    2 * (vf & 0xFF).count_ones() as usize
}

/// `XAdvance` do registro em `at`, se o formato o tiver (0 senão).
fn x_advance(d: &[u8], at: usize, vf: u16) -> Option<i32> {
    if vf & 4 == 0 {
        return Some(0);
    }
    let skip = 2 * (vf & 3).count_ones() as usize;
    Some(i32::from(i16_at(d, at + skip)?))
}

fn pair_adjust(sub: &[u8], a: u16, b: u16) -> Option<i32> {
    let ci = coverage_index(tail(sub, usz(sub, 2)?)?, a)?;
    let (vf1, vf2) = (u16_at(sub, 4)?, u16_at(sub, 6)?);
    let rec = value_size(vf1) + value_size(vf2);
    match u16_at(sub, 0)? {
        1 => {
            if ci >= usz(sub, 8)? {
                return None;
            }
            let set = tail(sub, usz(sub, 10 + 2 * ci)?)?;
            let size = 2 + rec;
            let (mut lo, mut hi) = (0, usz(set, 0)?);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let at = 2 + size * mid;
                let second = u16_at(set, at)?;
                match second.cmp(&b) {
                    Ordering::Equal => return x_advance(set, at + 2, vf1),
                    Ordering::Less => lo = mid + 1,
                    Ordering::Greater => hi = mid,
                }
            }
            None
        }
        2 => {
            let c1 = class_of(tail(sub, usz(sub, 8)?)?, a);
            let c2 = class_of(tail(sub, usz(sub, 10)?)?, b);
            let (n1, n2) = (usz(sub, 12)?, usz(sub, 14)?);
            if usize::from(c1) >= n1 || usize::from(c2) >= n2 {
                return None;
            }
            x_advance(
                sub,
                16 + (usize::from(c1) * n2 + usize::from(c2)) * rec,
                vf1,
            )
        }
        _ => None,
    }
}

/// Deslocamento da âncora da marca até a da base, nas unidades da fonte.
fn mark_base(sub: &[u8], base: u16, mark: u16) -> Option<(i32, i32)> {
    if u16_at(sub, 0)? != 1 {
        return None;
    }
    let mi = coverage_index(tail(sub, usz(sub, 2)?)?, mark)?;
    let bi = coverage_index(tail(sub, usz(sub, 4)?)?, base)?;
    let classes = usz(sub, 6)?;
    let marks = tail(sub, usz(sub, 8)?)?;
    let bases = tail(sub, usz(sub, 10)?)?;
    if mi >= usz(marks, 0)? || bi >= usz(bases, 0)? {
        return None;
    }
    let class = usz(marks, 2 + 4 * mi)?;
    if class >= classes {
        return None;
    }
    let m = anchor(tail(marks, usz(marks, 4 + 4 * mi)?)?)?;
    let at = usz(bases, 2 + 2 * (bi * classes + class))?;
    if at == 0 {
        return None;
    }
    let b = anchor(tail(bases, at)?)?;
    Some((b.0 - m.0, b.1 - m.1))
}

impl Layout<'_> {
    /// Soma dos avanços do primeiro glifo dos lookups `kern`. Em cada lookup
    /// vale só a primeira subtabela que casa o par (OpenType).
    pub(crate) fn kerning(&self, a: u16, b: u16) -> i32 {
        let mut total = 0i32;
        self.find(*b"kern", |lk| {
            let adjust = lk
                .subtables(EXT)
                .filter(|&(ty, _)| ty == 2)
                .find_map(|(_, sub)| pair_adjust(sub, a, b));
            total = total.saturating_add(adjust.unwrap_or(0));
            None::<()>
        });
        total
    }

    pub(crate) fn mark_offset(&self, base: u16, mark: u16) -> Option<(i32, i32)> {
        self.find(*b"mark", |lk| {
            lk.subtables(EXT)
                .filter(|&(ty, _)| ty == 4)
                .find_map(|(_, sub)| mark_base(sub, base, mark))
        })
    }
}

impl Font<'_> {
    /// Ajuste horizontal, em unidades da fonte, entre dois glifos
    /// vizinhos: soma dos lookups `kern` do `GPOS`; sem `GPOS`, a tabela
    /// `kern` antiga (formato 0).
    #[must_use]
    pub fn kerning(&self, left: u16, right: u16) -> i32 {
        match (&self.gpos, self.kern) {
            (Some(g), _) => g.kerning(left, right),
            (None, Some(k)) => crate::kern::pair(k, left, right),
            (None, None) => 0,
        }
    }

    /// Onde pôr a origem de uma marca combinante sobre a origem da base
    /// (característica `mark`, lookup de tipo 4), em unidades da fonte.
    #[must_use]
    pub fn mark_offset(&self, base: u16, mark: u16) -> Option<(i32, i32)> {
        self.gpos.as_ref()?.mark_offset(base, mark)
    }
}
