//! Tabela `kern` antiga, só o formato 0 horizontal. Serve de reserva
//! quando a fonte não tem `GPOS`.

use core::cmp::Ordering;

use crate::reader::{i16_at, u16_at, u32_at};

/// Subtabelas lidas.
const MAX_SUBTABLES: usize = 16;

pub(crate) fn valid(d: &[u8]) -> bool {
    u16_at(d, 0) == Some(0) && u16_at(d, 2).is_some()
}

/// Ajuste do par `(a, b)` somado das subtabelas de formato 0 horizontais
/// que não sejam de eixo cruzado nem de mínimo.
pub(crate) fn pair(d: &[u8], a: u16, b: u16) -> i32 {
    let key = (u32::from(a) << 16) | u32::from(b);
    let mut total = 0i32;
    let mut at = 4;
    let n = usize::from(u16_at(d, 2).unwrap_or(0)).min(MAX_SUBTABLES);
    for _ in 0..n {
        let (Some(len), Some(cov)) = (u16_at(d, at + 2), u16_at(d, at + 4)) else {
            break;
        };
        let len = usize::from(len);
        if len < 14 {
            break;
        }
        if cov >> 8 == 0 && cov & 0b111 == 0b001 {
            total = total.saturating_add(search(d, at + 6, key));
        }
        at += len;
    }
    total
}

fn search(d: &[u8], at: usize, key: u32) -> i32 {
    let Some(n) = u16_at(d, at) else { return 0 };
    let pairs = at + 8;
    let (mut lo, mut hi) = (0usize, usize::from(n));
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let Some(k) = u32_at(d, pairs + 6 * mid) else {
            return 0;
        };
        match k.cmp(&key) {
            Ordering::Equal => return i16_at(d, pairs + 6 * mid + 4).map_or(0, i32::from),
            Ordering::Less => lo = mid + 1,
            Ordering::Greater => hi = mid,
        }
    }
    0
}
