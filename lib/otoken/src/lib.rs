//! `otoken`: tokenizador BPE do `oie` (ADR 0084; T-822).
//!
//! O vocabulário e as regras vêm do GGUF ([`Vocab`]); os ids são os mesmos
//! do `llama.cpp` para os modelos Granite da ADR 0088, com uma diferença
//! proposital: **o texto nunca vira token de controle**. Os marcadores, mesmo
//! os que o GGUF chama de "definidos pelo usuário" (`<tool_call>`,
//! `<think>`), só saem por [`Tokenizer::control_id`], que o `oie` usa para
//! montar a conversa.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod bpe;
mod index;
mod pre;
mod tables;
mod unicode;

use alloc::vec::Vec;

/// Maior token aceito, em bytes.
pub const MAX_TOKEN_BYTES: usize = 1024;

/// O que o GGUF diz do tokenizador (`tokenizer.ggml.*`).
pub struct Vocab<'a> {
    /// `tokenizer.ggml.model`.
    pub model: &'a str,
    /// `tokenizer.ggml.pre`.
    pub pre: &'a str,
    /// `tokenizer.ggml.tokens`.
    pub tokens: &'a [&'a str],
    /// `tokenizer.ggml.token_type`.
    pub token_types: &'a [i32],
    /// `tokenizer.ggml.merges`.
    pub merges: &'a [&'a str],
}

/// Vocabulário recusado ou texto grande demais.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// `model` diferente de `gpt2`.
    UnknownModel,
    /// Pré-tokenizador que este leitor não conhece.
    UnknownPre,
    /// Listas de tokens e de tipos com tamanhos diferentes.
    LengthMismatch,
    /// Vocabulário ou texto além dos limites.
    TooLarge,
    /// Token vazio, longo demais ou fora do alfabeto de bytes do GPT-2.
    BadToken(u32),
    /// Merge sem as duas partes ou fora do alfabeto de bytes.
    BadMerge(u32),
    /// Falta o token de um dos 256 bytes.
    MissingByte(u8),
    /// Índice empacotado cortado ou que aponta para fora dele.
    BadIndex,
}

/// Tokenizador pronto para uso. `'a` é o dos índices prontos que ele lê sem
/// copiar ([`Tokenizer::unpack`]); montado de um [`Vocab`], é `'static`.
pub struct Tokenizer<'a> {
    index: index::Index<'a>,
    pre: pre::Pre,
}

impl<'a> Tokenizer<'a> {
    /// Confere o vocabulário e monta os índices. Não guarda referência a ele.
    ///
    /// # Errors
    /// Vocabulário fora das regras.
    pub fn new(vocab: &Vocab<'_>) -> Result<Self, Error> {
        if vocab.model != "gpt2" {
            return Err(Error::UnknownModel);
        }
        let pre = pre::Pre::from_name(vocab.pre).ok_or(Error::UnknownPre)?;
        // Só o `tokenizer.json` com `ignore_merges` aceita faltar um byte.
        let index = index::Index::new(vocab, !pre.whole_words())?;
        Ok(Self { index, pre })
    }

    /// Os índices prontos, para quem os grava no arquivo do modelo (o
    /// `xtask`, na conversão).
    #[must_use]
    pub fn pack(&self) -> Vec<u8> {
        self.index.pack()
    }

    /// O tokenizador de um [`Tokenizer::pack`], com o `tokenizer.ggml.pre` do
    /// mesmo vocabulário. Não copia os índices.
    ///
    /// # Errors
    /// [`Error::UnknownPre`] ou [`Error::BadIndex`].
    pub fn unpack(pre: &str, index: &'a [u8]) -> Result<Self, Error> {
        let pre = pre::Pre::from_name(pre).ok_or(Error::UnknownPre)?;
        let index = index::Index::unpack(index)?;
        Ok(Self { index, pre })
    }

    /// Acrescenta a `out` os tokens de `text`. Sem BOS: o Granite não o usa.
    ///
    /// A memória de trabalho cresce com a maior palavra (algumas dezenas de
    /// bytes por byte dela). Quem recebe texto de fora limita o tamanho
    /// antes de chamar.
    ///
    /// # Errors
    /// Texto de 4 GiB ou mais.
    pub fn encode(&self, text: &str, out: &mut Vec<u32>) -> Result<(), Error> {
        if u32::try_from(text.len()).is_err() {
            return Err(Error::TooLarge);
        }
        let mut bpe = bpe::Bpe::default();
        let mut known = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let (word, tail) = rest.split_at(self.pre.word_len(rest));
            if self.pre.whole_words() {
                self.encode_word(word.as_bytes(), &mut bpe, &mut known, out);
            } else {
                bpe.encode(&self.index, word.as_bytes(), out);
            }
            rest = tail;
        }
        Ok(())
    }

    /// Uma palavra como o `tokenizers` a faz com `ignore_merges`: inteira, se
    /// é um token; senão, as fusões, sem os bytes que não têm token.
    fn encode_word(
        &self,
        word: &[u8],
        bpe: &mut bpe::Bpe,
        known: &mut Vec<u8>,
        out: &mut Vec<u32>,
    ) {
        if let Some(id) = self.index.token(word) {
            out.push(id);
            return;
        }
        known.clear();
        known.extend(word.iter().filter(|&&b| self.index.token(&[b]).is_some()));
        bpe.encode(&self.index, known, out);
    }

    /// Bytes de um token comum; `None` para controle ou id fora da faixa.
    #[must_use]
    pub fn token_bytes(&self, id: u32) -> Option<&[u8]> {
        self.index.bytes(id)
    }

    /// Id de um token de controle, pelo nome exato; repetido, vale o último.
    #[must_use]
    pub fn control_id(&self, name: &str) -> Option<u32> {
        let found = self.index.controls.iter().rev().find(|(_, n)| n == name);
        found.map(|&(id, _)| id)
    }

    /// Nome de um token de controle.
    #[must_use]
    pub fn control_name(&self, id: u32) -> Option<&str> {
        let found = self.index.controls.binary_search_by_key(&id, |c| c.0);
        found.ok().map(|i| self.index.controls[i].1.as_str())
    }

    /// Número de ids do vocabulário.
    #[must_use]
    pub fn len(&self) -> usize {
        self.index.len()
    }

    /// Sem nenhum id.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests;
