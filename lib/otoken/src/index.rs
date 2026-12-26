//! Índices do vocabulário, já em bytes crus: o alfabeto de bytes do GPT-2 é
//! desfeito uma vez. A busca é binária, sem tabela de espalhamento que um
//! vocabulário malicioso faça colidir.
//!
//! Os índices são listas de bytes em little-endian, montadas na memória
//! ([`Index::new`]) ou prontas dentro do arquivo do modelo ([`Index::unpack`],
//! que não copia nada): um vocabulário de 180 mil tokens e 400 mil fusões não
//! cabe no heap do `oie`.
//!
//! **Formato empacotado:** `OTOK`, os tamanhos (`u32`) da `arena`, dos
//! trechos, da ordem e das fusões, o número de tokens de controle; depois as
//! quatro listas e, por controle, `id` (`u32`), tamanho (`u16`) e nome.

use alloc::borrow::Cow;
use alloc::string::String;
use alloc::vec::Vec;

use crate::{Error, MAX_TOKEN_BYTES, Vocab};

const MAX_ITEMS: usize = 1 << 20;
const MAGIC: &[u8; 4] = b"OTOK";
/// Por id: começo na `arena` (`u32`) e tamanho (`u16`); zero se o token não é
/// comum.
const SPAN: usize = 6;
/// Id de um token comum.
const ID: usize = 4;
/// Por fusão: começo na `arena`, onde estão os dois pedaços seguidos, o
/// tamanho de cada um (`u16`) e o posto (`u32`).
const MERGE: usize = 12;

/// `tokenizer.ggml.token_type`.
const NORMAL: i32 = 1;
const CONTROL: i32 = 3;
const USER_DEFINED: i32 = 4;

pub(crate) struct Index<'a> {
    arena: Cow<'a, [u8]>,
    spans: Cow<'a, [u8]>,
    /// Ids dos tokens comuns, em ordem dos bytes.
    sorted: Cow<'a, [u8]>,
    /// Em ordem do par de pedaços.
    merges: Cow<'a, [u8]>,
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

fn u16_at(b: &[u8], at: usize) -> u16 {
    let b = b.get(at..at + 2).and_then(|b| b.try_into().ok());
    u16::from_le_bytes(b.unwrap_or_default())
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let b = b.get(at..at + 4).and_then(|b| b.try_into().ok());
    u32::from_le_bytes(b.unwrap_or_default())
}

/// Os bytes do token do registro `at` de `spans`; vazio fora da faixa.
fn span<'a>(arena: &'a [u8], spans: &[u8], id: u32) -> &'a [u8] {
    let at = id as usize * SPAN;
    let start = u32_at(spans, at) as usize;
    let len = usize::from(u16_at(spans, at + 4));
    arena.get(start..start + len).unwrap_or_default()
}

/// Os dois pedaços e o posto da fusão `record`.
fn merge<'a>(arena: &'a [u8], record: &[u8]) -> ((&'a [u8], &'a [u8]), u32) {
    let start = u32_at(record, 0) as usize;
    let left = usize::from(u16_at(record, 4));
    let right = usize::from(u16_at(record, 6));
    let pair = arena.get(start..start + left + right).unwrap_or_default();
    let pair = pair.split_at_checked(left).unwrap_or_default();
    (pair, u32_at(record, 8))
}

impl<'a> Index<'a> {
    /// `every_byte`: recusa um vocabulário sem o token de algum byte. Os do
    /// `o200k` podado não têm todos.
    pub(crate) fn new(vocab: &Vocab<'_>, every_byte: bool) -> Result<Self, Error> {
        if vocab.tokens.len() != vocab.token_types.len() {
            return Err(Error::LengthMismatch);
        }
        if vocab.tokens.len() > MAX_ITEMS || vocab.merges.len() > MAX_ITEMS {
            return Err(Error::TooLarge);
        }
        // Do tamanho certo desde o começo: um vetor que dobra ocuparia três
        // vezes isso ao crescer, e o vocabulário tem uns 100 mil itens.
        let mut arena = Vec::with_capacity(arena_bytes(vocab));
        let mut spans = Vec::with_capacity(vocab.tokens.len() * SPAN);
        let mut sorted: Vec<u32> = Vec::with_capacity(vocab.tokens.len());
        let mut controls = Vec::new();
        for ((id, &text), &kind) in (0u32..).zip(vocab.tokens).zip(vocab.token_types) {
            let mut at = (0u32, 0u16);
            if kind == NORMAL {
                at = push_bytes(&mut arena, text).ok_or(Error::BadToken(id))?;
                sorted.push(id);
            } else if kind == CONTROL || kind == USER_DEFINED {
                if text.len() > MAX_TOKEN_BYTES {
                    return Err(Error::BadToken(id));
                }
                controls.push((id, String::from(text)));
            }
            spans.extend_from_slice(&at.0.to_le_bytes());
            spans.extend_from_slice(&at.1.to_le_bytes());
        }

        let mut merges: Vec<[u8; MERGE]> = Vec::with_capacity(vocab.merges.len());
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
            let mut record = [0; MERGE];
            record[..4].copy_from_slice(&start.to_le_bytes());
            record[4..6].copy_from_slice(&left.to_le_bytes());
            record[6..8].copy_from_slice(&right.to_le_bytes());
            record[8..].copy_from_slice(&rank.to_le_bytes());
            merges.push(record);
        }

        let token = |id: u32| span(&arena, &spans, id);
        // Como no `llama.cpp`: com tokens repetidos vale o último id, e com
        // merges repetidos, o primeiro posto.
        sorted.sort_unstable_by(|&a, &b| token(a).cmp(token(b)).then(b.cmp(&a)));
        sorted.dedup_by(|a, b| token(*a) == token(*b));
        merges.sort_unstable_by(|a, b| {
            let (a, b) = (merge(&arena, a), merge(&arena, b));
            a.0.cmp(&b.0).then(a.1.cmp(&b.1))
        });
        merges.dedup_by(|a, b| merge(&arena, a).0 == merge(&arena, b).0);

        let sorted: Vec<u8> = sorted.iter().flat_map(|id| id.to_le_bytes()).collect();
        let merges = merges.into_flattened();
        let index = Self {
            arena: arena.into(),
            spans: spans.into(),
            sorted: sorted.into(),
            merges: merges.into(),
            controls,
        };
        let mut bytes = (0..=255u8).filter(|_| every_byte);
        match bytes.find(|&b| index.token(&[b]).is_none()) {
            Some(b) => Err(Error::MissingByte(b)),
            None => Ok(index),
        }
    }

    /// Os índices no formato empacotado.
    pub(crate) fn pack(&self) -> Vec<u8> {
        let lists = [&self.arena, &self.spans, &self.sorted, &self.merges];
        let mut out = MAGIC.to_vec();
        // `new` limitou o número de itens e o tamanho de cada um.
        let size = |n: usize| u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes();
        for list in lists {
            out.extend_from_slice(&size(list.len()));
        }
        out.extend_from_slice(&size(self.controls.len()));
        for list in lists {
            out.extend_from_slice(list);
        }
        for (id, name) in &self.controls {
            out.extend_from_slice(&id.to_le_bytes());
            let len = u16::try_from(name.len()).unwrap_or(0);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
        }
        out
    }

    /// Os índices de um [`Index::pack`], sem copiar as listas. Tudo o que
    /// aponta para algum lugar é conferido; a ordem das listas, não: fora de
    /// ordem, só muda o resultado da busca.
    pub(crate) fn unpack(data: &'a [u8]) -> Result<Self, Error> {
        let bad = Error::BadIndex;
        let rest = data.strip_prefix(MAGIC).ok_or(bad)?;
        let (head, mut rest) = rest.split_at_checked(20).ok_or(bad)?;
        let mut take = |i: usize| {
            let (list, tail) = rest.split_at_checked(u32_at(head, i * 4) as usize)?;
            rest = tail;
            Some(list)
        };
        let (Some(arena), Some(spans), Some(sorted), Some(merges)) =
            (take(0), take(1), take(2), take(3))
        else {
            return Err(bad);
        };
        let tokens = spans.len() / SPAN;
        if spans.len() % SPAN != 0
            || sorted.len() % ID != 0
            || merges.len() % MERGE != 0
            || tokens > MAX_ITEMS
        {
            return Err(bad);
        }
        let inside = |start: u32, len: usize| {
            (start as usize)
                .checked_add(len)
                .is_some_and(|end| end <= arena.len())
        };
        let mut records = spans.chunks_exact(SPAN);
        if !records.all(|r| inside(u32_at(r, 0), usize::from(u16_at(r, 4))))
            || !sorted
                .chunks_exact(ID)
                .all(|r| (u32_at(r, 0) as usize) < tokens)
            || !merges.chunks_exact(MERGE).all(|r| {
                inside(
                    u32_at(r, 0),
                    usize::from(u16_at(r, 4)) + usize::from(u16_at(r, 6)),
                )
            })
        {
            return Err(bad);
        }
        let count = u32_at(head, 16);
        let mut controls = Vec::new();
        for _ in 0..count {
            let (record, tail) = rest.split_at_checked(6).ok_or(bad)?;
            let (name, tail) = tail
                .split_at_checked(usize::from(u16_at(record, 4)))
                .ok_or(bad)?;
            let name = core::str::from_utf8(name).map_err(|_| bad)?;
            controls.push((u32_at(record, 0), String::from(name)));
            rest = tail;
        }
        if !rest.is_empty() || !controls.is_sorted_by_key(|c| c.0) {
            return Err(bad);
        }
        Ok(Self {
            arena: arena.into(),
            spans: spans.into(),
            sorted: sorted.into(),
            merges: merges.into(),
            controls,
        })
    }

    /// Bytes ocupados e reservados na `arena`.
    #[cfg(test)]
    pub(crate) fn arena_room(&self) -> (usize, usize) {
        match &self.arena {
            Cow::Owned(a) => (a.len(), a.capacity()),
            Cow::Borrowed(a) => (a.len(), a.len()),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.spans.len() / SPAN
    }

    pub(crate) fn bytes(&self, id: u32) -> Option<&[u8]> {
        if id as usize >= self.len() {
            return None;
        }
        let bytes = span(&self.arena, &self.spans, id);
        (!bytes.is_empty()).then_some(bytes)
    }

    /// Token comum com exatamente estes bytes.
    pub(crate) fn token(&self, bytes: &[u8]) -> Option<u32> {
        let ids = self.sorted.as_chunks::<ID>().0;
        let found = ids.binary_search_by(|id| {
            span(&self.arena, &self.spans, u32::from_le_bytes(*id)).cmp(bytes)
        });
        found.ok().map(|i| u32::from_le_bytes(ids[i]))
    }

    pub(crate) fn rank(&self, left: &[u8], right: &[u8]) -> Option<u32> {
        let merges = self.merges.as_chunks::<MERGE>().0;
        let found = merges.binary_search_by(|m| merge(&self.arena, m).0.cmp(&(left, right)));
        found.ok().map(|i| merge(&self.arena, &merges[i]).1)
    }
}
