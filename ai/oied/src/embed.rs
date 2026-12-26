//! `optimus.ai.Embed@1` (T-828; ADR 0087, item 7): o texto vira os tokens do
//! Granite Embedding, entre os de início e de fim, e o [`oie::Embedder`] dá o
//! vetor em 8 bits. O texto nunca vira token de controle (ADR 0084, item 8).

use alloc::vec::Vec;

use oai::servidor::AiError;
use ogguf::{Gguf, Value};
use oie::{EMBED_TOKENS, EmbedModel, Embedder, Kernels, Workers};
use otoken::Tokenizer;

use crate::conversa::{ModeloError, tokenizador};

/// O índice do tokenizador já montado, que o `xtask` grava na conversão: o
/// vocabulário do Granite Embedding não cabe no heap do `oie`.
const INDICE: &str = "optimus.tokenizer.index";

/// Maior texto de um pedido, em bytes: o de um item da memória (ADR 0087,
/// item 2).
pub const EMBED_TEXTO: usize = 4096;
/// Valores de um vetor do `Embed@1`.
pub const EMBED_DIM: usize = 384;

/// O tokenizador de um codificador, com os tokens de início e de fim.
pub struct Texto<'a> {
    tokenizer: Tokenizer<'a>,
    bos: u32,
    eos: u32,
}

impl<'a> Texto<'a> {
    /// Monta o tokenizador do GGUF. Com o índice pronto, não copia o
    /// vocabulário.
    ///
    /// # Errors
    ///
    /// [`ModeloError`].
    pub fn new(gguf: &Gguf<'a>) -> Result<Self, ModeloError> {
        let indice = gguf.get(INDICE).and_then(Value::as_array);
        let tokenizer = match indice.and_then(|a| a.as_bytes()) {
            Some(indice) => {
                let pre = gguf.get("tokenizer.ggml.pre").and_then(Value::as_str);
                Tokenizer::unpack(pre.ok_or(ModeloError::Metadado)?, indice)
                    .map_err(|_| ModeloError::Vocabulario)?
            }
            None => tokenizador(gguf)?,
        };
        let id = |chave| {
            let id = gguf.get(chave).and_then(Value::as_u32);
            id.filter(|&id| (id as usize) < tokenizer.len())
                .ok_or(ModeloError::Metadado)
        };
        Ok(Self {
            bos: id("tokenizer.ggml.bos_token_id")?,
            eos: id("tokenizer.ggml.eos_token_id")?,
            tokenizer,
        })
    }

    /// Os tokens de `texto` entre os de início e de fim, cortados em
    /// [`EMBED_TOKENS`].
    ///
    /// # Errors
    ///
    /// [`AiError::Limit`] para texto maior que [`EMBED_TEXTO`].
    pub fn tokens(&self, texto: &str) -> Result<Vec<u32>, AiError> {
        if texto.len() > EMBED_TEXTO {
            return Err(AiError::Limit);
        }
        let mut out = Vec::new();
        out.push(self.bos);
        self.tokenizer
            .encode(texto, &mut out)
            .map_err(|_| AiError::Limit)?;
        out.truncate(EMBED_TOKENS - 1);
        out.push(self.eos);
        Ok(out)
    }
}

/// O codificador pronto: pesos, tokenizador e cálculo.
pub struct Codificador<'m, W> {
    texto: Texto<'m>,
    embedder: Embedder<'m, W>,
    vetor: Vec<i8>,
}

impl<'m, W: Workers> Codificador<'m, W> {
    /// Sobre os pesos `model` e o tokenizador `texto` do mesmo GGUF. `None`
    /// se o modelo dá vetores maiores que o `Embed@1` leva.
    #[must_use]
    pub fn new(
        model: &'m EmbedModel<'m>,
        texto: Texto<'m>,
        kernels: Kernels,
        workers: W,
    ) -> Option<Self> {
        (model.width() <= EMBED_DIM).then(|| Self {
            texto,
            embedder: Embedder::new(model, kernels, workers),
            vetor: alloc::vec![0; model.width()],
        })
    }

    /// O vetor de `bytes`, em `i8` escritos como bytes.
    ///
    /// # Errors
    ///
    /// [`AiError::BadRequest`] para texto que não é UTF-8,
    /// [`AiError::Limit`] para texto longo demais.
    pub fn embed(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Result<(), AiError> {
        let texto = core::str::from_utf8(bytes).map_err(|_| AiError::BadRequest)?;
        let tokens = self.texto.tokens(texto)?;
        self.embedder
            .embed(&tokens, &mut self.vetor)
            .map_err(|_| AiError::Unavailable)?;
        out.clear();
        out.extend(self.vetor.iter().map(|v| v.to_le_bytes()[0]));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! O tokenizador contra o da IBM (`tokenizers`), com o Granite Embedding
    //! convertido: os ids de `ai/oie/testdata/granite-embedding-97m.txt`.
    //! Rode com `OIE_MODELOS=<pasta com os .gguf> cargo test --release -p oied`.

    use std::path::PathBuf;
    use std::string::String;
    use std::vec::Vec;

    use super::*;

    /// O texto JSON de uma linha `T`, com os escapes que o `json.dumps` usa.
    fn text(json: &str) -> String {
        let mut chars = json
            .strip_prefix('"')
            .unwrap()
            .strip_suffix('"')
            .unwrap()
            .chars();
        let mut out = String::new();
        while let Some(c) = chars.next() {
            out.push(match c {
                '\\' => match chars.next().unwrap() {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                },
                c => c,
            });
        }
        out
    }

    #[test]
    fn tokens_iguais_aos_da_referencia() {
        let Some(dir) = std::env::var_os("OIE_MODELOS") else {
            return;
        };
        let file = std::fs::read(PathBuf::from(dir).join("granite-embedding-97m.gguf")).unwrap();
        let texto = Texto::new(&Gguf::parse(&file).unwrap()).unwrap();
        let vectors = include_str!("../../oie/testdata/granite-embedding-97m.txt");
        let mut checked = 0;
        for line in vectors.lines().filter_map(|l| l.strip_prefix("T ")) {
            let at = line.find('"').unwrap();
            let want: Vec<u32> = line[..at]
                .split_whitespace()
                .map(|t| t.parse().unwrap())
                .collect();
            let phrase = text(&line[at..]);
            assert_eq!(texto.tokens(&phrase).unwrap(), want, "{phrase:?}");
            checked += 1;
        }
        assert!(checked >= 30, "{checked}");
    }
}
