//! `cmap`: formatos 4 (BMP) e 12 (Unicode completo). O subconjunto é
//! validado uma vez em [`Cmap::parse`]; a consulta nunca falha de forma
//! visível (glifo ausente é o glifo 0).

use crate::Error;
use crate::reader::{sub, u16_at, u32_at};

/// Maior número de grupos aceito no formato 12.
const MAX_GROUPS: usize = 1 << 16;
/// Maior número de registros de codificação lidos.
const MAX_RECORDS: usize = 64;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Cmap<'a> {
    sub: &'a [u8],
    format: u16,
}

impl<'a> Cmap<'a> {
    pub(crate) fn parse(d: &'a [u8]) -> Result<Self, Error> {
        let n = usize::from(u16_at(d, 2).ok_or(Error::Malformed)?).min(MAX_RECORDS);
        let mut best: Option<(u8, Cmap<'a>)> = None;
        for i in 0..n {
            let rec = 4 + 8 * i;
            let (Some(plat), Some(enc), Some(off)) =
                (u16_at(d, rec), u16_at(d, rec + 2), u32_at(d, rec + 4))
            else {
                return Err(Error::Malformed);
            };
            let rank = match (plat, enc) {
                (3, 10) => 0,
                (0, 4 | 6) => 1,
                (3, 1) => 2,
                (0, 3) => 3,
                (0, _) => 4,
                _ => continue,
            };
            if best.is_some_and(|(r, _)| r <= rank) {
                continue;
            }
            if let Some(c) = Self::validate(d, off as usize) {
                best = Some((rank, c));
            }
        }
        best.map(|(_, c)| c).ok_or(Error::UnsupportedFormat)
    }

    /// Subtabela em `off`, só se for formato 4 ou 12 bem formado e ordenado.
    fn validate(d: &'a [u8], off: usize) -> Option<Self> {
        match u16_at(d, off)? {
            4 => {
                let len = usize::from(u16_at(d, off + 2)?);
                let s = sub(d, off, len)?;
                let segx2 = usize::from(u16_at(s, 6)?);
                if segx2 == 0 || segx2 % 2 != 0 || s.len() < 16 + 4 * segx2 {
                    return None;
                }
                let mut prev: Option<u16> = None;
                for i in 0..segx2 / 2 {
                    let end = u16_at(s, 14 + 2 * i)?;
                    let start = u16_at(s, 16 + segx2 + 2 * i)?;
                    if start > end || prev.is_some_and(|p| end <= p) {
                        return None;
                    }
                    prev = Some(end);
                }
                Some(Cmap { sub: s, format: 4 })
            }
            12 => {
                let len = u32_at(d, off + 4)? as usize;
                let s = sub(d, off, len)?;
                let groups = u32_at(s, 12)? as usize;
                if groups == 0 || groups > MAX_GROUPS || s.len() < 16 + 12 * groups {
                    return None;
                }
                let mut prev: Option<u32> = None;
                for i in 0..groups {
                    let start = u32_at(s, 16 + 12 * i)?;
                    let end = u32_at(s, 20 + 12 * i)?;
                    if start > end || prev.is_some_and(|p| start <= p) {
                        return None;
                    }
                    prev = Some(end);
                }
                Some(Cmap { sub: s, format: 12 })
            }
            _ => None,
        }
    }

    /// Glifo do ponto de código, ou 0.
    pub(crate) fn glyph(&self, cp: u32) -> u16 {
        let g = if self.format == 12 {
            self.glyph12(cp)
        } else {
            self.glyph4(cp)
        };
        g.unwrap_or(0)
    }

    fn glyph12(&self, cp: u32) -> Option<u16> {
        let s = self.sub;
        let (mut lo, mut hi) = (0usize, u32_at(s, 12)? as usize);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let g = 16 + 12 * mid;
            if cp < u32_at(s, g)? {
                hi = mid;
            } else if cp > u32_at(s, g + 4)? {
                lo = mid + 1;
            } else {
                let gid = u32_at(s, g + 8)?.checked_add(cp - u32_at(s, g)?)?;
                return u16::try_from(gid).ok();
            }
        }
        None
    }

    fn glyph4(&self, cp: u32) -> Option<u16> {
        let s = self.sub;
        let cp = u16::try_from(cp).ok()?;
        let segx2 = usize::from(u16_at(s, 6)?);
        let (mut lo, mut hi) = (0usize, segx2 / 2);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if cp > u16_at(s, 14 + 2 * mid)? {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= segx2 / 2 {
            return None;
        }
        let start_at = 16 + segx2 + 2 * lo;
        let start = u16_at(s, start_at)?;
        if cp < start {
            return None;
        }
        let delta = u16_at(s, start_at + segx2)?;
        let range_at = start_at + 2 * segx2;
        let range = usize::from(u16_at(s, range_at)?);
        if range == 0 {
            return Some(cp.wrapping_add(delta));
        }
        let g = u16_at(s, range_at + range + 2 * usize::from(cp - start))?;
        (g != 0).then(|| g.wrapping_add(delta))
    }
}
