//! Índices do vocabulário, já em bytes crus: o alfabeto de bytes do GPT-2 é
//! desfeito uma vez, na carga. A busca é binária, sem tabela de espalhamento
//! que um vocabulário malicioso faça colidir.

use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Range;

use crate::{Error, MAX_TOKEN_BYTES, Vocab};

const MAX_ITEMS: usize = 1 << 20;

/// `tokenizer.ggml.token_type`.
const NORMAL: i32 = 1;
const CONTROL: i32 = 3;
const USER_DEFINED: i32 = 4;

struct Merge {
    start: u32,
    left: u16,
    right: u16,
    rank: u32,
}

pub(crate) struct Index {
    arena: Vec<u8>,
    /// Faixa de cada id na `arena`; vazia se o token não é comum.
    spans: Vec<(u32, u16)>,
    /// Ids dos tokens comuns, em ordem dos bytes.
    sorted: Vec<u32>,
    merges: Vec<Merge>,
    /// Tokens de controle e definidos pelo usuário, em ordem de id. Ficam
    /// fora de `sorted`: nenhum texto chega a eles.
    pub(crate) controls: Vec<(u32, String)>,
}

/// Byte que o GPT-2 escreve como `c`: os imprimíveis são eles mesmos, e os
/// 68 restantes vão, em ordem, para U+0100 em diante.
fn byte_of(c: char) -> Option<u8> {
    let c = u32::from(c);
    let b = match c {
        0x21..=0x7e | 0xa1..=0xac | 0xae..=0xff => c,
        0x100..=0x120 => c - 0x100,
        0x121..=0x142 => c - 0x121 + 0x7f,
        0x143 => 0xad,
        _ => return None,
    };
    u8::try_from(b).ok()
}

/// Acrescenta a `arena` os bytes de `text` e devolve o começo e o tamanho.
fn push_bytes(arena: &mut Vec<u8>, text: &str) -> Option<(u32, u16)> {
    let start = arena.len();
    for c in text.chars() {
        arena.push(byte_of(c)?);
        if arena.len() - start > MAX_TOKEN_BYTES {
            return None;
        }
    }
    let len = u16::try_from(arena.len() - start).ok()?;
    (len > 0).then_some((u32::try_from(start).ok()?, len))
}

/// Teto dos bytes que os tokens comuns e os merges ocupam na `arena`: cada
/// caractere vira um byte, e o espaço que separa um merge, nenhum.
fn arena_bytes(vocab: &Vocab<'_>) -> usize {
    let tokens = vocab.tokens.iter().zip(vocab.token_types);
    let normal = tokens.filter(|&(_, &kind)| kind == NORMAL).map(|(t, _)| t);
    let normal: usize = normal.map(|t| t.chars().count()).sum();
    let merges = vocab.merges.iter().map(|t| t.chars().count());
    normal + merges.map(|n| n.saturating_sub(1)).sum::<usize>()
}

fn range(start: u32, len: u16) -> Range<usize> {
    start as usize..start as usize + usize::from(len)
}

impl Index {
    pub(crate) fn new(vocab: &Vocab<'_>) -> Result<Self, Error> {
        if vocab.tokens.len() != vocab.token_types.len() {
            return Err(Error::LengthMismatch);
        }
        if vocab.tokens.len() > MAX_ITEMS || vocab.merges.len() > MAX_ITEMS {
            return Err(Error::TooLarge);
        }
        // Do tamanho certo desde o começo: um vetor que dobra ocuparia três
        // vezes isso ao crescer, e o vocabulário tem uns 100 mil itens.
        let mut arena = Vec::with_capacity(arena_bytes(vocab));
        let mut spans = Vec::with_capacity(vocab.tokens.len());
        let mut sorted = Vec::with_capacity(vocab.tokens.len());
        let mut controls = Vec::new();
        for ((id, &text), &kind) in (0u32..).zip(vocab.tokens).zip(vocab.token_types) {
            let mut span = (0, 0);
            if kind == NORMAL {
                span = push_bytes(&mut arena, text).ok_or(Error::BadToken(id))?;
                sorted.push(id);
            } else if kind == CONTROL || kind == USER_DEFINED {
                if text.len() > MAX_TOKEN_BYTES {
                    return Err(Error::BadToken(id));
                }
                controls.push((id, String::from(text)));
            }
            spans.push(span);
        }

        let mut merges = Vec::with_capacity(vocab.merges.len());
        for (rank, &text) in (0u32..).zip(vocab.merges) {
            let bad = Error::BadMerge(rank);
            let Some((a, b)) = text.split_once(' ') else {
                return Err(bad);
            };
            let (Some((start, left)), Some((_, right))) =
                (push_bytes(&mut arena, a), push_bytes(&mut arena, b))
            else {
                return Err(bad);
            };
            merges.push(Merge {
                start,
                left,
                right,
                rank,
            });
        }

        let token = |id: u32| {
            let (start, len) = spans[id as usize];
            &arena[range(start, len)]
        };
        // Como no `llama.cpp`: com tokens repetidos vale o último id, e com
        // merges repetidos, o primeiro posto.
        sorted.sort_unstable_by(|&a, &b| token(a).cmp(token(b)).then(b.cmp(&a)));
        sorted.dedup_by(|a, b| token(*a) == token(*b));
        merges.sort_unstable_by(|a, b| {
            pair(&arena, a)
                .cmp(&pair(&arena, b))
                .then(a.rank.cmp(&b.rank))
        });
        merges.dedup_by(|a, b| pair(&arena, a) == pair(&arena, b));

        let index = Self {
            arena,
            spans,
            sorted,
            merges,
            controls,
        };
        match (0..=255u8).find(|&b| index.token(&[b]).is_none()) {
            Some(b) => Err(Error::MissingByte(b)),
            None => Ok(index),
        }
    }

    /// Bytes ocupados e reservados na `arena`.
    #[cfg(test)]
    pub(crate) fn arena_room(&self) -> (usize, usize) {
        (self.arena.len(), self.arena.capacity())
    }

    pub(crate) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(crate) fn bytes(&self, id: u32) -> Option<&[u8]> {
        let &(start, len) = self.spans.get(id as usize)?;
        (len > 0).then(|| &self.arena[range(start, len)])
    }

    /// Token comum com exatamente estes bytes.
    pub(crate) fn token(&self, bytes: &[u8]) -> Option<u32> {
        let found = self.sorted.binary_search_by(|&id| {
            let (start, len) = self.spans[id as usize];
            self.arena[range(start, len)].cmp(bytes)
        });
        found.ok().map(|i| self.sorted[i])
    }

    pub(crate) fn rank(&self, left: &[u8], right: &[u8]) -> Option<u32> {
        let found = self
            .merges
            .binary_search_by(|m| pair(&self.arena, m).cmp(&(left, right)));
        found.ok().map(|i| self.merges[i].rank)
    }
}

fn pair<'a>(arena: &'a [u8], m: &Merge) -> (&'a [u8], &'a [u8]) {
    let (left, rest) = arena[m.start as usize..].split_at(usize::from(m.left));
    (left, &rest[..usize::from(m.right)])
}
