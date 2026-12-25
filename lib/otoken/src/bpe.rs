//! Junta os bytes de uma palavra pela tabela de merges: primeiro o de menor
//! posto e, no empate, o mais à esquerda. A fila evita custo quadrático em
//! palavras longas, que um texto hostil pode trazer.

use alloc::collections::BinaryHeap;
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::index::Index;

const NONE: u32 = u32::MAX;

struct Symbol {
    start: u32,
    /// Zero depois de absorvido pelo vizinho da esquerda.
    len: u32,
    prev: u32,
    next: u32,
}

/// `(posto, esquerda, direita, bytes juntos)`.
type Pair = Reverse<(u32, u32, u32, u32)>;

/// Memória de trabalho, reaproveitada entre palavras.
#[derive(Default)]
pub(crate) struct Bpe {
    symbols: Vec<Symbol>,
    queue: BinaryHeap<Pair>,
}

impl Bpe {
    pub(crate) fn encode(&mut self, index: &Index, word: &[u8], out: &mut Vec<u32>) {
        self.symbols.clear();
        // `encode` já limitou o texto a menos que `u32::MAX` bytes.
        let n = u32::try_from(word.len()).unwrap_or(NONE);
        self.symbols.extend((0..n).map(|i| Symbol {
            start: i,
            len: 1,
            prev: i.checked_sub(1).unwrap_or(NONE),
            next: if i + 1 < n { i + 1 } else { NONE },
        }));
        for i in 1..n {
            self.push(index, word, i - 1, i);
        }
        while let Some(Reverse((_, l, r, len))) = self.queue.pop() {
            let (left, right) = (&self.symbols[l as usize], &self.symbols[r as usize]);
            // Os pedaços só crescem: mesmo total quer dizer par intacto.
            if left.len == 0 || right.len == 0 || left.len + right.len != len {
                continue;
            }
            let after = right.next;
            self.symbols[r as usize].len = 0;
            self.symbols[l as usize].len = len;
            self.symbols[l as usize].next = after;
            if after != NONE {
                self.symbols[after as usize].prev = l;
            }
            self.push(index, word, self.symbols[l as usize].prev, l);
            self.push(index, word, l, after);
        }
        let mut i = 0;
        while (i as usize) < self.symbols.len() {
            let s = &self.symbols[i as usize];
            let bytes = &word[s.start as usize..(s.start + s.len) as usize];
            match index.token(bytes) {
                Some(id) => out.push(id),
                // `new` garantiu os 256 bytes.
                None => out.extend(bytes.iter().filter_map(|&b| index.token(&[b]))),
            }
            i = s.next;
        }
    }

    fn push(&mut self, index: &Index, word: &[u8], l: u32, r: u32) {
        if l == NONE || r == NONE {
            return;
        }
        let (left, right) = (&self.symbols[l as usize], &self.symbols[r as usize]);
        let mid = right.start as usize;
        let end = mid + right.len as usize;
        if let Some(rank) = index.rank(&word[left.start as usize..mid], &word[mid..end]) {
            self.queue.push(Reverse((rank, l, r, left.len + right.len)));
        }
    }
}
