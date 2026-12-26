//! O vocabulário em árvore de prefixos, guardada em pré-ordem num vetor: a
//! varredura é um laço, e um ramo recusado é saltado inteiro.

use alloc::vec::Vec;

pub(crate) struct Node {
    pub byte: u8,
    /// Posição do byte no token, a partir de 1.
    pub depth: u16,
    /// Primeiro nó depois da subárvore.
    pub skip: u32,
    /// Começo dos ids que acabam neste nó, em [`Vocabulary::ids`].
    ids: u32,
}

/// Tokens para que se reserva lugar antes de contá-los (o teto do `otoken`).
const MAX_HINT: usize = 1 << 20;

/// Os tokens de um modelo, prontos para a máscara.
pub struct Vocabulary {
    pub(crate) nodes: Vec<Node>,
    ids: Vec<u32>,
    /// Maior id, mais um.
    pub(crate) size: usize,
}

impl Vocabulary {
    /// Maior token considerado, em bytes (o mesmo teto do `otoken`).
    pub const MAX_TOKEN: usize = 1024;

    /// Monta a árvore com os tokens que têm texto. Token vazio, longo demais
    /// ou fora da lista (os de controle) nunca entra na máscara.
    #[must_use]
    pub fn new<'a>(tokens: impl IntoIterator<Item = (u32, &'a [u8])>) -> Self {
        let source = tokens.into_iter();
        let most = source.size_hint().1.unwrap_or(0).min(MAX_HINT);
        let mut tokens: Vec<(&[u8], u32)> = Vec::with_capacity(most);
        tokens.extend(
            source
                .filter(|(_, b)| !b.is_empty() && b.len() <= Self::MAX_TOKEN)
                .map(|(id, b)| (b, id)),
        );
        tokens.sort_unstable();
        // Os vetores nascem do tamanho certo: um nó por byte que o token não
        // divide com o anterior.
        let mut last: &[u8] = &[];
        let mut nodes = 0;
        for &(bytes, _) in &tokens {
            nodes += bytes.len() - shared(bytes, last);
            last = bytes;
        }
        let size = tokens.iter().map(|t| t.1 as usize + 1).max().unwrap_or(0);
        let mut vocabulary = Self {
            nodes: Vec::with_capacity(nodes),
            ids: Vec::with_capacity(tokens.len()),
            size,
        };
        // Os nós abertos, um por byte do token anterior.
        let mut open: Vec<usize> = Vec::new();
        let mut last: &[u8] = &[];
        for (bytes, id) in tokens {
            let shared = shared(bytes, last);
            vocabulary.close(&mut open, shared);
            for (depth, &byte) in (1u16..).zip(bytes).skip(shared) {
                open.push(vocabulary.nodes.len());
                vocabulary.nodes.push(Node {
                    byte,
                    depth,
                    skip: 0,
                    ids: small(vocabulary.ids.len()),
                });
            }
            vocabulary.ids.push(id);
            last = bytes;
        }
        vocabulary.close(&mut open, 0);
        vocabulary
    }

    fn close(&mut self, open: &mut Vec<usize>, keep: usize) {
        let end = small(self.nodes.len());
        for node in open.drain(keep..) {
            self.nodes[node].skip = end;
        }
    }

    /// Os ids que acabam no nó `i`: os ordenados antes dos filhos dele.
    pub(crate) fn ids(&self, i: usize) -> &[u32] {
        let from = self.nodes[i].ids as usize;
        let to = self
            .nodes
            .get(i + 1)
            .map_or(self.ids.len(), |n| n.ids as usize);
        &self.ids[from..to]
    }
}

/// Bytes do começo que `a` e `b` têm iguais.
fn shared(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

/// Os índices cabem: um vocabulário com 4 Gi de nós não cabe na memória.
fn small(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Um bit por id: os tokens permitidos no passo.
#[derive(Default)]
pub struct Mask {
    bits: Vec<u64>,
}

impl Mask {
    pub(crate) fn reset(&mut self, size: usize) {
        self.bits.clear();
        self.bits.resize(size.div_ceil(64), 0);
    }

    pub(crate) fn set(&mut self, id: u32) {
        self.bits[id as usize / 64] |= 1 << (id % 64);
    }

    /// Se o token `id` está permitido.
    #[must_use]
    pub fn allows(&self, id: u32) -> bool {
        let word = self.bits.get(id as usize / 64);
        word.is_some_and(|w| w & (1 << (id % 64)) != 0)
    }

    /// Os ids permitidos, em ordem.
    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        (0u32..).zip(&self.bits).flat_map(|(i, &word)| {
            let mut left = word;
            core::iter::from_fn(move || {
                let bit = (left != 0).then(|| left.trailing_zeros())?;
                left &= left - 1;
                Some(i * 64 + bit)
            })
        })
    }
}
