//! `ogguf`: leitor de GGUF v3 (ADR 0084, item 4; T-821).
//!
//! O arquivo é entrada hostil. [`Gguf::parse`] confere o arquivo inteiro de
//! uma vez (cada contagem, tamanho e deslocamento contra o que existe nele)
//! e só então devolve algo; nenhuma leitura posterior entra em pânico. Nada
//! é copiado: chaves, textos e dados dos tensores são fatias da entrada.
//!
//! O leitor é mais estrito que o formato, no que o `llama.cpp` já garante
//! nos arquivos que escreve: os tensores vêm contíguos, na ordem das
//! entradas, cada um no próximo múltiplo do alinhamento, e o arquivo acaba
//! no último (com, no máximo, o preenchimento). Array de array é recusado.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod meta;
mod reader;
mod tensor;
#[cfg(test)]
mod tests;

use alloc::vec::Vec;

pub use meta::{Array, Value};
pub use tensor::{Tensor, TensorType};

use reader::Reader;

/// Maior número de chaves de metadados.
pub const MAX_KV: u64 = 4096;
/// Maior número de tensores.
pub const MAX_TENSORS: u64 = 4096;
/// Maior número de elementos de um array de metadados (o vocabulário e as
/// fusões do Granite têm uns 100 mil).
pub const MAX_ARRAY_LEN: u64 = 1 << 20;
/// Maior array de `u8`: bytes crus, como o índice do tokenizador que o
/// `xtask` grava na conversão (T-828), lidos sem percorrer.
pub const MAX_BYTE_ARRAY_LEN: u64 = 1 << 26;
/// Maior texto, em bytes (chaves param em 65535, como diz o formato).
pub const MAX_STRING_LEN: u64 = 1 << 20;
/// Maior nome de tensor, em bytes (`GGML_MAX_NAME` conta o NUL final).
pub const MAX_NAME_LEN: u64 = 63;
/// Maior alinhamento aceito.
pub const MAX_ALIGNMENT: u32 = 1 << 16;

const DEFAULT_ALIGNMENT: u32 = 32;

/// Motivo de um arquivo ser recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Acaba antes do que ele mesmo declara.
    Truncated,
    /// Não começa com `GGUF`.
    BadMagic,
    /// Versão diferente de 3 (inclui arquivo big-endian).
    UnsupportedVersion,
    /// Contagem ou tamanho acima do limite.
    TooLarge,
    /// Texto que não é UTF-8, tipo de valor desconhecido, booleano fora de
    /// 0 e 1, array de array ou chave vazia.
    BadValue,
    /// Chave ou nome de tensor repetido.
    Duplicate,
    /// `general.alignment` que não é `u32` potência de 2 entre 8 e
    /// [`MAX_ALIGNMENT`].
    BadAlignment,
    /// Tensor com dimensões inválidas ou que não fecham o bloco do tipo.
    BadShape,
    /// Tipo de tensor fora da lista da ADR 0084 (o número do GGUF).
    UnsupportedType(u32),
    /// Dados de tensor fora do lugar, ou bytes sobrando no fim.
    BadOffset,
    /// Falta o `general.architecture`, em texto.
    MissingArchitecture,
    /// Arquitetura que o `oie` não conhece.
    UnknownArchitecture,
}

/// Arquiteturas do M8 (ADR 0084, item 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Architecture {
    /// Decodificador Granite 4 sem camadas de espaço de estados.
    Granite,
    /// Codificador de embeddings (`modern-bert`): o Granite Embedding.
    ModernBert,
}

/// Um GGUF lido e conferido.
#[derive(Clone, Debug)]
pub struct Gguf<'a> {
    architecture: Architecture,
    alignment: u32,
    /// Ordenados pela chave.
    metadata: Vec<(&'a str, Value<'a>)>,
    /// Ordenados pelo nome.
    tensors: Vec<Tensor<'a>>,
}

impl<'a> Gguf<'a> {
    /// Lê e confere o arquivo inteiro.
    ///
    /// # Errors
    ///
    /// Qualquer incoerência, limite estourado ou recurso fora do que o `oie`
    /// aceita; veja [`Error`].
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        let mut r = Reader::new(data);
        if r.take(4)? != b"GGUF" {
            return Err(Error::BadMagic);
        }
        if r.u32()? != 3 {
            return Err(Error::UnsupportedVersion);
        }
        let tensor_count = r.count(MAX_TENSORS)?;
        let kv_count = r.count(MAX_KV)?;

        let mut metadata = Vec::new();
        for _ in 0..kv_count {
            let key = r.string(u64::from(u16::MAX))?;
            if key.is_empty() {
                return Err(Error::BadValue);
            }
            metadata.push((key, Value::read(&mut r)?));
        }
        metadata.sort_unstable_by_key(|&(k, _)| k);
        if metadata.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(Error::Duplicate);
        }

        let alignment = match lookup(&metadata, "general.alignment") {
            None => DEFAULT_ALIGNMENT,
            Some(&Value::U32(a)) if a.is_power_of_two() && (8..=MAX_ALIGNMENT).contains(&a) => a,
            Some(_) => return Err(Error::BadAlignment),
        };
        let architecture = match lookup(&metadata, "general.architecture") {
            Some(Value::Str("granite")) => Architecture::Granite,
            Some(Value::Str("modern-bert")) => Architecture::ModernBert,
            Some(Value::Str(_)) => return Err(Error::UnknownArchitecture),
            _ => return Err(Error::MissingArchitecture),
        };

        let tensors = tensor::read_all(&mut r, tensor_count, alignment as usize)?;
        Ok(Self {
            architecture,
            alignment,
            metadata,
            tensors,
        })
    }

    /// Arquitetura do modelo.
    #[must_use]
    pub fn architecture(&self) -> Architecture {
        self.architecture
    }

    /// Alinhamento dos dados dos tensores.
    #[must_use]
    pub fn alignment(&self) -> u32 {
        self.alignment
    }

    /// Valor de uma chave de metadados.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value<'a>> {
        lookup(&self.metadata, key)
    }

    /// Todos os metadados, em ordem de chave.
    #[must_use]
    pub fn metadata(&self) -> &[(&'a str, Value<'a>)] {
        &self.metadata
    }

    /// Tensor pelo nome.
    #[must_use]
    pub fn tensor(&self, name: &str) -> Option<&Tensor<'a>> {
        let i = self
            .tensors
            .binary_search_by_key(&name, |t| t.name())
            .ok()?;
        self.tensors.get(i)
    }

    /// Todos os tensores, em ordem de nome.
    #[must_use]
    pub fn tensors(&self) -> &[Tensor<'a>] {
        &self.tensors
    }
}

fn lookup<'m, 'a>(metadata: &'m [(&'a str, Value<'a>)], key: &str) -> Option<&'m Value<'a>> {
    let i = metadata.binary_search_by_key(&key, |&(k, _)| k).ok()?;
    metadata.get(i).map(|(_, v)| v)
}
