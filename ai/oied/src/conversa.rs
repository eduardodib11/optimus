//! O que o GGUF diz do tokenizador, e o modelo de conversa dos Granite (ADR
//! 0084, item 8): os marcadores são ids postos aqui, e o texto do cliente
//! passa só pelo BPE, que nunca produz um token de controle.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use oai::servidor::{AiError, Papel};
use ogbnf::Vocabulary;
use ogguf::{Gguf, Value};
use otoken::{Tokenizer, Vocab};

/// Por que o tokenizador de um GGUF não serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeloError {
    /// Metadado `tokenizer.ggml.*` ausente ou de outro tipo.
    Metadado,
    /// O `otoken` recusou o vocabulário.
    Vocabulario,
    /// Sem os marcadores de nenhum modelo de conversa conhecido.
    Conversa,
}

impl fmt::Display for ModeloError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Metadado => "metadado do tokenizador ausente",
            Self::Vocabulario => "vocabulário recusado",
            Self::Conversa => "modelo de conversa desconhecido",
        })
    }
}

/// Os marcadores de cada família.
#[derive(Clone, Copy, Debug)]
enum Estilo {
    /// Granite 4.0: `<|start_of_role|>`, `<|end_of_role|>`, `<|end_of_text|>`.
    Papeis { abre: u32, meio: u32, fim: u32 },
    /// Granite 4.2: `<|im_start|>` e `<|im_end|>`.
    Im { abre: u32, fim: u32 },
}

/// O vocabulário de um modelo, pronto para a conversa e a gramática.
pub struct Modelo {
    nome: String,
    tokenizer: Tokenizer,
    vocabulario: Vocabulary,
    estilo: Estilo,
}

/// Os elementos da lista `chave`, num vetor do tamanho certo: são uns 100 mil,
/// e um vetor que dobra ocuparia três vezes isso ao crescer.
fn lista<'a, T>(
    gguf: &Gguf<'a>,
    chave: &str,
    de: impl Fn(Value<'a>) -> Option<T>,
) -> Result<Vec<T>, ModeloError> {
    let valores = gguf.get(chave).and_then(Value::as_array);
    let valores = valores.ok_or(ModeloError::Metadado)?;
    let mut itens = Vec::with_capacity(valores.len());
    for v in valores.iter() {
        itens.push(de(v).ok_or(ModeloError::Metadado)?);
    }
    Ok(itens)
}

fn texto(v: Value<'_>) -> Option<&str> {
    v.as_str()
}

impl Modelo {
    /// Monta o tokenizador do GGUF; `nome` é o do pacote.
    ///
    /// # Errors
    ///
    /// [`ModeloError`].
    pub fn new(nome: &str, gguf: &Gguf) -> Result<Self, ModeloError> {
        let metadado = |chave| {
            let valor = gguf.get(chave).and_then(Value::as_str);
            valor.ok_or(ModeloError::Metadado)
        };
        let tokenizer = {
            // As listas saem da memória antes da árvore da gramática.
            let tokens = lista(gguf, "tokenizer.ggml.tokens", texto)?;
            let merges = lista(gguf, "tokenizer.ggml.merges", texto)?;
            let tipos = lista(gguf, "tokenizer.ggml.token_type", |v| match v {
                Value::I32(t) => Some(t),
                _ => None,
            })?;
            Tokenizer::new(&Vocab {
                model: metadado("tokenizer.ggml.model")?,
                pre: metadado("tokenizer.ggml.pre")?,
                tokens: &tokens,
                token_types: &tipos,
                merges: &merges,
            })
            .map_err(|_| ModeloError::Vocabulario)?
        };
        let id = |nome| tokenizer.control_id(nome);
        let estilo = if let (Some(abre), Some(meio), Some(fim)) = (
            id("<|start_of_role|>"),
            id("<|end_of_role|>"),
            id("<|end_of_text|>"),
        ) {
            Estilo::Papeis { abre, meio, fim }
        } else if let (Some(abre), Some(fim)) = (id("<|im_start|>"), id("<|im_end|>")) {
            Estilo::Im { abre, fim }
        } else {
            return Err(ModeloError::Conversa);
        };
        let ids = 0..u32::try_from(tokenizer.len()).map_err(|_| ModeloError::Vocabulario)?;
        let vocabulario =
            Vocabulary::new(ids.filter_map(|id| Some((id, tokenizer.token_bytes(id)?))));
        Ok(Self {
            nome: nome.to_string(),
            tokenizer,
            vocabulario,
            estilo,
        })
    }

    /// Quantos tokens `texto` dá (o `cargo xtask bench-ai` relata o prefixo).
    #[must_use]
    pub fn contar(&self, texto: &str) -> Option<usize> {
        let mut out = Vec::new();
        self.codifica(texto, &mut out).ok()?;
        Some(out.len())
    }

    /// O nome do pacote.
    #[must_use]
    pub fn nome(&self) -> &str {
        &self.nome
    }

    pub(crate) fn vocabulario(&self) -> &Vocabulary {
        &self.vocabulario
    }

    /// Os bytes de um token comum; `None` para os de controle.
    pub(crate) fn texto(&self, id: u32) -> Option<&[u8]> {
        self.tokenizer.token_bytes(id).filter(|b| !b.is_empty())
    }

    /// O token que encerra a vez do assistente.
    pub(crate) fn fim(&self) -> u32 {
        match self.estilo {
            Estilo::Papeis { fim, .. } | Estilo::Im { fim, .. } => fim,
        }
    }

    /// Texto comum em tokens.
    fn codifica(&self, texto: &str, out: &mut Vec<u32>) -> Result<(), AiError> {
        self.tokenizer
            .encode(texto, out)
            .map_err(|_| AiError::BadRequest)
    }

    /// O marcador que o próprio `oie` escreve: o token especial, se o modelo
    /// o tem, ou o texto.
    fn marca(&self, nome: &str, out: &mut Vec<u32>) -> Result<(), AiError> {
        match self.tokenizer.control_id(nome) {
            Some(id) => {
                out.push(id);
                Ok(())
            }
            None => self.codifica(nome, out),
        }
    }

    /// O conteúdo de uma mensagem; o dado de ferramenta vai marcado.
    fn conteudo(&self, papel: Papel, texto: &str, out: &mut Vec<u32>) -> Result<(), AiError> {
        if papel != Papel::Dado {
            return self.codifica(texto, out);
        }
        self.codifica("\n", out)?;
        self.marca("<tool_response>", out)?;
        self.codifica(&format!("\n{texto}\n"), out)?;
        self.marca("</tool_response>", out)
    }

    /// Os tokens de uma mensagem inteira.
    pub(crate) fn turno(
        &self,
        papel: Papel,
        texto: &str,
        out: &mut Vec<u32>,
    ) -> Result<(), AiError> {
        let nome = match papel {
            Papel::Sistema => "system",
            Papel::Assistente => "assistant",
            _ => "user",
        };
        match self.estilo {
            Estilo::Papeis { abre, meio, .. } => {
                out.push(abre);
                self.codifica(nome, out)?;
                out.push(meio);
            }
            Estilo::Im { abre, .. } => {
                out.push(abre);
                self.codifica(&format!("{nome}\n"), out)?;
            }
        }
        self.conteudo(papel, texto, out)?;
        out.extend(self.fechamento());
        Ok(())
    }

    /// O que abre a resposta do assistente.
    pub(crate) fn abertura(&self) -> Vec<u32> {
        let mut out = Vec::new();
        // Texto fixo, que sempre tokeniza.
        match self.estilo {
            Estilo::Papeis { abre, meio, .. } => {
                out.push(abre);
                let _ = self.codifica("assistant", &mut out);
                out.push(meio);
            }
            Estilo::Im { abre, .. } => {
                out.push(abre);
                let _ = self.codifica("assistant\n", &mut out);
                let _ = self.marca("<think>", &mut out);
                let _ = self.marca("</think>", &mut out);
            }
        }
        out
    }

    /// O que fecha uma mensagem.
    pub(crate) fn fechamento(&self) -> Vec<u32> {
        let mut out = Vec::from([self.fim()]);
        let _ = self.codifica("\n", &mut out);
        out
    }
}
