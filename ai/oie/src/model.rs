//! O modelo: parâmetros e pesos tirados de um GGUF, conferidos na carga.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use ogguf::{Gguf, Tensor, Value};

use crate::matrix::Matrix;
use crate::quant::{Q8_0_BYTES, Q8_0_LEN};

/// Como as chaves e os valores ficam guardados no [`crate::Cache`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KvType {
    /// 16 bits por valor: a referência com que [`Self::Q8`] é conferido.
    F16,
    /// Blocos `Q8_0` de 32 valores, pouco mais de 8 bits por valor (ADR
    /// 0084, item 10). Uma cabeça que não é múltipla de 32 é completada com
    /// zeros.
    Q8,
}

/// Por que um GGUF não serve ao decodificador.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelError {
    /// Parâmetro ausente, fora da faixa ou que pede uma conta que o `oie`
    /// não faz (mistura de especialistas, posições escaladas).
    Parameter(&'static str),
    /// Tensor ausente, com forma diferente da que os parâmetros pedem ou
    /// que o `oie` não usa: ignorá-lo mudaria o resultado calado.
    Tensor(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parameter(key) => write!(f, "parâmetro {key} ausente ou não aceito"),
            Self::Tensor(name) => write!(f, "tensor {name} ausente ou não aceito"),
        }
    }
}

impl core::error::Error for ModelError {}

/// Forma da atenção, de que o cache KV depende.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub layers: usize,
    /// Cabeças de chave e valor; cada uma serve a um grupo de cabeças de
    /// consulta (GQA).
    pub kv_heads: usize,
    /// Valores por cabeça.
    pub head: usize,
}

impl Shape {
    /// Blocos `Q8_0` de uma cabeça.
    pub fn blocks(&self) -> usize {
        self.head.div_ceil(Q8_0_LEN)
    }

    /// Bytes da chave (ou do valor) de uma cabeça numa posição.
    pub fn row_bytes(&self, kind: KvType) -> Option<usize> {
        match kind {
            KvType::F16 => self.head.checked_mul(2),
            KvType::Q8 => self.blocks().checked_mul(Q8_0_BYTES),
        }
    }

    /// Bytes do cache inteiro.
    pub fn cache_bytes(&self, kind: KvType, context: usize) -> Option<usize> {
        self.row_bytes(kind)?
            .checked_mul(context)?
            .checked_mul(2 * self.kv_heads)?
            .checked_mul(self.layers)
    }
}

/// Os pesos de uma camada.
#[derive(Clone, Debug)]
pub(crate) struct Layer<'a> {
    pub attention_norm: Vec<f32>,
    pub query: Matrix<'a>,
    pub key: Matrix<'a>,
    pub value: Matrix<'a>,
    pub attention_output: Matrix<'a>,
    pub hidden_norm: Vec<f32>,
    pub gate: Matrix<'a>,
    pub up: Matrix<'a>,
    pub down: Matrix<'a>,
}

/// Um modelo pronto para calcular. Os pesos ficam no arquivo mapeado; só as
/// normalizações, uns kilobytes, são copiadas.
#[derive(Clone, Debug)]
pub struct Model<'a> {
    pub(crate) shape: Shape,
    /// Valores do vetor que passa de camada em camada.
    pub(crate) width: usize,
    /// Cabeças de consulta.
    pub(crate) heads: usize,
    /// Valores no meio da rede de cada camada.
    pub(crate) hidden: usize,
    pub(crate) context: usize,
    pub(crate) vocab: usize,
    pub(crate) rope_base: f32,
    pub(crate) epsilon: f32,
    // Os multiplicadores do Granite.
    pub(crate) embedding_scale: f32,
    pub(crate) attention_scale: f32,
    pub(crate) residual_scale: f32,
    pub(crate) logit_scale: f32,
    pub(crate) embedding: Matrix<'a>,
    pub(crate) layers: Vec<Layer<'a>>,
    pub(crate) output_norm: Vec<f32>,
    /// A matriz de saída; quando o arquivo não a traz, é a de embeddings.
    pub(crate) output: Matrix<'a>,
}

const LAYERS: &str = "granite.block_count";
const CONTEXT: &str = "granite.context_length";
const WIDTH: &str = "granite.embedding_length";
const HIDDEN: &str = "granite.feed_forward_length";
const HEADS: &str = "granite.attention.head_count";
const KV_HEADS: &str = "granite.attention.head_count_kv";
const KEY: &str = "granite.attention.key_length";
const VALUE: &str = "granite.attention.value_length";
const EPSILON: &str = "granite.attention.layer_norm_rms_epsilon";
const ATTENTION_SCALE: &str = "granite.attention.scale";
const EMBEDDING_SCALE: &str = "granite.embedding_scale";
const RESIDUAL_SCALE: &str = "granite.residual_scale";
const LOGIT_SCALE: &str = "granite.logit_scale";
const EXPERTS: &str = "granite.expert_count";
const ROPE: &str = "granite.rope.";
const ROPE_BASE: &str = "granite.rope.freq_base";
const ROPE_DIMENSION: &str = "granite.rope.dimension_count";
const ROPE_ENABLED: &str = "granite.rope.scaling.finetuned";

const EMBEDDING: &str = "token_embd.weight";
const OUTPUT: &str = "output.weight";

impl<'a> Model<'a> {
    /// Lê os parâmetros e confere que o arquivo tem os tensores que eles
    /// pedem, com a forma certa, e nenhum outro.
    ///
    /// # Errors
    ///
    /// [`ModelError`] diz qual parâmetro ou tensor não serve.
    pub fn load(gguf: &Gguf<'a>) -> Result<Self, ModelError> {
        let layers = required(gguf, LAYERS, 1)?;
        let width = required(gguf, WIDTH, layers)?;
        let heads = required(gguf, HEADS, layers)?;
        let kv_heads = size(gguf, KV_HEADS, layers)?.unwrap_or(heads);
        if !heads.is_multiple_of(kv_heads) {
            return Err(ModelError::Parameter(KV_HEADS));
        }
        let head = match size(gguf, KEY, layers)? {
            Some(head) => head,
            None if width.is_multiple_of(heads) => width / heads,
            None => return Err(ModelError::Parameter(HEADS)),
        };
        if !head.is_multiple_of(2) {
            return Err(ModelError::Parameter(KEY));
        }
        for key in [VALUE, ROPE_DIMENSION] {
            if size(gguf, key, layers)?.is_some_and(|n| n != head) {
                return Err(ModelError::Parameter(key));
            }
        }
        if gguf.get(EXPERTS).is_some_and(|v| v.as_u32() != Some(0)) {
            return Err(ModelError::Parameter(EXPERTS));
        }
        let shape = Shape {
            layers,
            kv_heads,
            head,
        };
        let hidden = required(gguf, HIDDEN, layers)?;
        let Some(&[_, vocab]) = gguf.tensor(EMBEDDING).map(Tensor::dims) else {
            return Err(ModelError::Tensor(EMBEDDING.into()));
        };

        let mut weights = Weights::new(gguf);
        let embedding = weights.matrix(EMBEDDING, width, vocab)?;
        let output = match gguf.tensor(OUTPUT) {
            Some(_) => weights.matrix(OUTPUT, width, vocab)?,
            None => embedding,
        };
        // Sem reservar lugar: `layers` é do arquivo e só vale depois que os
        // tensores aparecem.
        let mut list = Vec::new();
        for i in 0..layers {
            list.push(weights.layer(i, &shape, width, heads, hidden)?);
        }
        let output_norm = weights.norm("output_norm.weight", width)?;
        weights.finish()?;

        Ok(Self {
            shape,
            width,
            heads,
            hidden,
            context: required(gguf, CONTEXT, 1)?,
            vocab,
            rope_base: rope_base(gguf)?,
            epsilon: scale(gguf, EPSILON)?.ok_or(ModelError::Parameter(EPSILON))?,
            // Como no `llama.cpp`, zero ou ausente é não multiplicar.
            embedding_scale: scale(gguf, EMBEDDING_SCALE)?.unwrap_or(1.0),
            attention_scale: scale(gguf, ATTENTION_SCALE)?
                .unwrap_or_else(|| inverse_square_root(head)),
            residual_scale: scale(gguf, RESIDUAL_SCALE)?.unwrap_or(1.0),
            logit_scale: scale(gguf, LOGIT_SCALE)?.ok_or(ModelError::Parameter(LOGIT_SCALE))?,
            embedding,
            layers: list,
            output_norm,
            output,
        })
    }

    /// Número de tokens do vocabulário, que é o de logits.
    #[must_use]
    pub fn vocab(&self) -> usize {
        self.vocab
    }

    /// Maior contexto para que o modelo foi treinado, em tokens.
    #[must_use]
    pub fn context(&self) -> usize {
        self.context
    }

    /// Bytes que o [`crate::Cache`] de `context` posições ocupa; `None` se o
    /// contexto é zero ou passa do modelo.
    #[must_use]
    pub fn cache_bytes(&self, kind: KvType, context: usize) -> Option<usize> {
        if (1..=self.context).contains(&context) {
            self.shape.cache_bytes(kind, context)
        } else {
            None
        }
    }
}

/// Um tamanho maior que zero. Alguns arquivos o trazem numa lista por
/// camada; aqui todas têm de ser iguais.
fn size(gguf: &Gguf, key: &'static str, layers: usize) -> Result<Option<usize>, ModelError> {
    let Some(value) = gguf.get(key) else {
        return Ok(None);
    };
    let number = match value.as_array() {
        None => value.as_u32(),
        Some(list) => {
            let mut values = list.iter().map(|v| v.as_u32());
            let first = values.next().flatten();
            first.filter(|_| list.len() == layers && values.all(|v| v == first))
        }
    };
    match number {
        Some(n) if n > 0 => Ok(Some(n as usize)),
        _ => Err(ModelError::Parameter(key)),
    }
}

pub(crate) fn required(gguf: &Gguf, key: &'static str, layers: usize) -> Result<usize, ModelError> {
    size(gguf, key, layers)?.ok_or(ModelError::Parameter(key))
}

/// Um multiplicador finito e positivo; zero conta como ausente.
pub(crate) fn scale(gguf: &Gguf, key: &'static str) -> Result<Option<f32>, ModelError> {
    match gguf.get(key).map(Value::as_f32) {
        None => Ok(None),
        Some(Some(v)) if v.is_finite() && v >= 0.0 => Ok((v > 0.0).then_some(v)),
        Some(_) => Err(ModelError::Parameter(key)),
    }
}

/// A base das posições. Qualquer outra chave de posições que não seja das
/// conhecidas muda a conta (posições escaladas), então é recusada.
fn rope_base(gguf: &Gguf) -> Result<f32, ModelError> {
    for (key, value) in gguf.metadata() {
        let known = match *key {
            ROPE_BASE | ROPE_DIMENSION => true,
            ROPE_ENABLED => value.as_bool() == Some(true),
            _ => !key.starts_with(ROPE),
        };
        if !known {
            return Err(ModelError::Parameter(ROPE));
        }
    }
    match gguf.get(ROPE_BASE).map(Value::as_f32) {
        None => Ok(10_000.0),
        Some(Some(base)) if base.is_finite() && base >= 1.0 => Ok(base),
        Some(_) => Err(ModelError::Parameter(ROPE_BASE)),
    }
}

/// `1 / raiz(n)`.
#[allow(clippy::cast_precision_loss, reason = "cabeças têm poucos valores")]
fn inverse_square_root(n: usize) -> f32 {
    1.0 / crate::quant::sqrt(n as f32)
}

/// Os tensores do arquivo, com os nomes dos que o modelo usa.
pub(crate) struct Weights<'g, 'a> {
    gguf: &'g Gguf<'a>,
    used: Vec<&'a str>,
}

impl<'g, 'a> Weights<'g, 'a> {
    pub(crate) fn new(gguf: &'g Gguf<'a>) -> Self {
        Self {
            gguf,
            used: Vec::new(),
        }
    }

    /// O tensor de um nome, como `shape` o lê.
    fn take(
        &mut self,
        name: &str,
        shape: impl FnOnce(&Tensor<'a>) -> Option<Matrix<'a>>,
    ) -> Result<Matrix<'a>, ModelError> {
        let missing = || ModelError::Tensor(name.into());
        let tensor = self.gguf.tensor(name).ok_or_else(missing)?;
        self.used.push(tensor.name());
        shape(tensor).ok_or_else(missing)
    }

    pub(crate) fn matrix(
        &mut self,
        name: &str,
        cols: usize,
        rows: usize,
    ) -> Result<Matrix<'a>, ModelError> {
        self.take(name, |t| Matrix::new(t, cols, rows))
    }

    pub(crate) fn norm(&mut self, name: &str, len: usize) -> Result<Vec<f32>, ModelError> {
        let weights = self.take(name, |t| Matrix::vector(t, len))?;
        let mut out = vec![0.0; len];
        match weights.row(0, &mut out) {
            Ok(()) => Ok(out),
            Err(_) => Err(ModelError::Tensor(name.into())),
        }
    }

    fn layer(
        &mut self,
        i: usize,
        shape: &Shape,
        width: usize,
        heads: usize,
        hidden: usize,
    ) -> Result<Layer<'a>, ModelError> {
        let name = |part: &str| alloc::format!("blk.{i}.{part}.weight");
        // Produtos de dois números de 32 bits: cabem em 64.
        let query = shape.head * heads;
        let kv = shape.head * shape.kv_heads;
        Ok(Layer {
            attention_norm: self.norm(&name("attn_norm"), width)?,
            query: self.matrix(&name("attn_q"), width, query)?,
            key: self.matrix(&name("attn_k"), width, kv)?,
            value: self.matrix(&name("attn_v"), width, kv)?,
            attention_output: self.matrix(&name("attn_output"), query, width)?,
            hidden_norm: self.norm(&name("ffn_norm"), width)?,
            gate: self.matrix(&name("ffn_gate"), width, hidden)?,
            up: self.matrix(&name("ffn_up"), width, hidden)?,
            down: self.matrix(&name("ffn_down"), hidden, width)?,
        })
    }

    /// Recusa o arquivo se sobrou tensor.
    pub(crate) fn finish(mut self) -> Result<(), ModelError> {
        self.used.sort_unstable();
        let mut names = self.gguf.tensors().iter().map(Tensor::name);
        match names.find(|n| self.used.binary_search(n).is_err()) {
            Some(extra) => Err(ModelError::Tensor(extra.into())),
            None => Ok(()),
        }
    }
}
