//! Classes de caracteres: faixas de code points, viradas em sequências de
//! faixas de bytes UTF-8. A saída da gramática é sempre UTF-8 válido.

use alloc::vec::Vec;

/// Faixas de code points, ordenadas, sem se tocar e sem substitutos.
pub(crate) type Ranges = Vec<(u32, u32)>;

/// Uma sequência de faixas de bytes, de 1 a 4.
pub(crate) type Utf8 = Vec<(u8, u8)>;

const LAST: u32 = 0x0010_FFFF;
const SURROGATES: (u32, u32) = (0xD800, 0xDFFF);

pub(crate) fn any() -> Ranges {
    normalize(Vec::new(), true)
}

/// Ordena, junta e, com `negated`, complementa; tira os substitutos.
pub(crate) fn normalize(mut ranges: Vec<(u32, u32)>, negated: bool) -> Ranges {
    ranges.sort_unstable();
    let mut joined: Ranges = Vec::new();
    for (low, high) in ranges {
        match joined.last_mut() {
            Some(last) if low <= last.1 + 1 => last.1 = last.1.max(high),
            _ => joined.push((low, high)),
        }
    }
    if negated {
        let mut rest = Vec::new();
        let mut from = 0;
        for &(low, high) in &joined {
            if low > from {
                rest.push((from, low - 1));
            }
            from = high + 1;
        }
        if from <= LAST {
            rest.push((from, LAST));
        }
        joined = rest;
    }
    let mut out = Vec::new();
    for (low, high) in joined {
        if low < SURROGATES.0 {
            out.push((low, high.min(SURROGATES.0 - 1)));
        }
        if high > SURROGATES.1 {
            out.push((low.max(SURROGATES.1 + 1), high));
        }
    }
    out
}

/// Parte uma faixa sem substitutos até cada pedaço ser uma sequência de
/// faixas de bytes independentes entre si.
pub(crate) fn utf8(low: u32, high: u32, out: &mut Vec<Utf8>) {
    let mut todo = Vec::new();
    todo.push((low, high));
    'ranges: while let Some((low, mut high)) = todo.pop() {
        // Cada tamanho de codificação à parte.
        for max in [0x7F, 0x7FF, 0xFFFF] {
            if low <= max && max < high {
                todo.push((max + 1, high));
                high = max;
            }
        }
        // Só o primeiro byte varia livre quando os de continuação cobrem o
        // bloco inteiro.
        if high > 0x7F {
            for i in 1..4 {
                let mask = (1 << (6 * i)) - 1;
                if low & !mask != high & !mask {
                    if low & mask != 0 {
                        todo.push(((low | mask) + 1, high));
                        todo.push((low, low | mask));
                        continue 'ranges;
                    }
                    if high & mask != mask {
                        todo.push((high & !mask, high));
                        todo.push((low, (high & !mask) - 1));
                        continue 'ranges;
                    }
                }
            }
        }
        let (mut a, mut b) = ([0; 4], [0; 4]);
        let (Some(low), Some(high)) = (char::from_u32(low), char::from_u32(high)) else {
            continue;
        };
        let a = low.encode_utf8(&mut a).as_bytes();
        let b = high.encode_utf8(&mut b).as_bytes();
        out.push(a.iter().copied().zip(b.iter().copied()).collect());
    }
}
