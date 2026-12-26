//! As classes de caracteres que os pré-tokenizadores usam.

use crate::tables::{LETTERS, LOWER, MARKS, NUMBERS, UPPER};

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

/// `[\p{Lu}\p{Lt}\p{Lm}\p{Lo}\p{M}]`: toda letra menos a minúscula, ou marca.
pub(crate) fn is_upper_like(c: char) -> bool {
    contains(MARKS, c) || (is_letter(c) && !contains(LOWER, c))
}

/// `[\p{Ll}\p{Lm}\p{Lo}\p{M}]`: toda letra menos a maiúscula, ou marca.
pub(crate) fn is_lower_like(c: char) -> bool {
    contains(MARKS, c) || (is_letter(c) && !contains(UPPER, c))
}
