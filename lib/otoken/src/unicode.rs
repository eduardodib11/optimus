//! As três classes de caracteres que o pré-tokenizador usa.

use crate::tables::{LETTERS, NUMBERS};

fn contains(table: &[(u32, u32)], c: char) -> bool {
    let c = u32::from(c);
    table
        .binary_search_by(|&(a, b)| {
            if b < c {
                core::cmp::Ordering::Less
            } else if a > c {
                core::cmp::Ordering::Greater
            } else {
                core::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

pub(crate) fn is_letter(c: char) -> bool {
    contains(LETTERS, c)
}

pub(crate) fn is_number(c: char) -> bool {
    contains(NUMBERS, c)
}

/// Propriedade `White_Space` do Unicode, que é o `char::is_whitespace`.
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace()
}
