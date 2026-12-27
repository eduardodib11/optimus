//! O codificador de embeddings (ADR 0084, item 5, e ADR 0087, item 7): o
//! `ModernBERT` do Granite Embedding, do texto inteiro a um vetor em 8 bits.
//!
//! ```text
//! h = norm(embedding(token))
//! camada i:  h += saída(atenção(norm_i(h)))        (a camada 0 não normaliza)
//!            h += down(silu(e) * g),  (e, g) = up(norm(h))
//! v = norm(h[0]) / |norm(h[0])|                     (CLS, o primeiro token)
//! ```
//!
//! `norm` é a `LayerNorm` sem viés. A atenção vê o texto inteiro nas camadas
//! múltiplas de `sliding_window_pattern` e só os vizinhos nas outras, com
//! outra base no `RoPE`. O `ModernBERT` gira o par `(x[i], x[i + n/2])` de uma
//! cabeça, e o kernel gira vizinhos: consultas e chaves são reordenadas do
//! mesmo jeito, o que não muda o produto entre elas.
//!
//! As threads dividem o texto em faixas de tokens; cada token é calculado
//! inteiro por uma delas, então o resultado não depende da divisão.

use alloc::vec;
use alloc::vec::Vec;

use ogguf::{Architecture, Gguf};

use crate::decoder::DecodeError;
use crate::matrix::{Matrix, Quantized};
use crate::model::{ModelError, Weights, required, scale};
use crate::quant::sqrt;
use crate::rope::Rope;
use crate::workers::{share, spread};
use crate::{Kernels, ShapeError, Workers, store_f16};

/// Maior texto, em tokens, contando os de início e de fim. O que passa é
/// cortado, como no `sentence-transformers`.
pub const EMBED_TOKENS: usize = 512;
/// Fator do vetor normalizado antes de arredondar a `i8`: o produto escalar
/// de dois vetores vale o cosseno vezes o quadrado disto. O modelo tem uma
/// dimensão que chega a 0,75 em todo vetor, então mais que 169 cortaria.
pub const EMBED_SCALE: f32 = 160.0;

const PATTERN: &str = "modern-bert.attention.sliding_window_pattern";
const WINDOW: &str = "modern-bert.attention.sliding_window";
const LAYERS: &str = "modern-bert.block_count";
const WIDTH: &str = "modern-bert.embedding_length";
const HIDDEN: &str = "modern-bert.feed_forward_length";
const HEADS: &str = "modern-bert.attention.head_count";
const EPSILON: &str = "modern-bert.attention.layer_norm_epsilon";
const BASE: &str = "modern-bert.rope.freq_base";
const LOCAL_BASE: &str = "modern-bert.rope.freq_base_swa";
const ACTIVATION: &str = "modern-bert.hidden_activation";
const POOLING: &str = "modern-bert.pooling_type";
/// `LLAMA_POOLING_TYPE_CLS`.
const CLS: u32 = 2;

#[derive(Debug)]
struct Layer<'a> {
    attention_norm: Option<Vec<f32>>,
    /// Linhas: consultas, depois chaves, depois valores.
    qkv: Matrix<'a>,
    attention_output: Matrix<'a>,
    hidden_norm: Vec<f32>,
    /// Linhas: a entrada da ativação, depois a porta.
    up: Matrix<'a>,
    down: Matrix<'a>,
}

/// Os pesos do codificador, conferidos.
#[derive(Debug)]
pub struct EmbedModel<'a> {
    width: usize,
    heads: usize,
    hidden: usize,
    vocab: usize,
    epsilon: f32,
    pattern: usize,
    /// Vizinhos de cada lado nas camadas locais.
    reach: usize,
    base: f32,
    local_base: f32,
    embedding: Matrix<'a>,
    embedding_norm: Vec<f32>,
    layers: Vec<Layer<'a>>,
    output_norm: Vec<f32>,
}

impl<'a> EmbedModel<'a> {
    /// Lê os parâmetros e confere os tensores que eles pedem, e nenhum outro.
    ///
    /// # Errors
    ///
    /// [`ModelError`] diz qual parâmetro ou tensor não serve.
    pub fn load(gguf: &Gguf<'a>) -> Result<Self, ModelError> {
        if gguf.architecture() != Architecture::ModernBert {
            return Err(ModelError::Parameter("general.architecture"));
        }
        if gguf.get(ACTIVATION).and_then(ogguf::Value::as_str) != Some("silu") {
            return Err(ModelError::Parameter(ACTIVATION));
        }
        if gguf.get(POOLING).and_then(ogguf::Value::as_u32) != Some(CLS) {
            return Err(ModelError::Parameter(POOLING));
        }
        let layers = required(gguf, LAYERS, 1)?;
        let width = required(gguf, WIDTH, layers)?;
        let heads = required(gguf, HEADS, layers)?;
        // Blocos inteiros de `Q8_0` e pares de `RoPE` em cada cabeça.
        if !width.is_multiple_of(32) || !width.is_multiple_of(heads) {
            return Err(ModelError::Parameter(WIDTH));
        }
        if !(width / heads).is_multiple_of(2) {
            return Err(ModelError::Parameter(HEADS));
        }
        let hidden = required(gguf, HIDDEN, layers)?;
        let base = |key| match scale(gguf, key)? {
            Some(base) if base >= 1.0 => Ok(base),
            _ => Err(ModelError::Parameter(key)),
        };
        let mut weights = Weights::new(gguf);
        let embedding_name = "token_embd.weight";
        let Some(&[_, vocab]) = gguf.tensor(embedding_name).map(ogguf::Tensor::dims) else {
            return Err(ModelError::Tensor(embedding_name.into()));
        };
        let embedding = weights.matrix(embedding_name, width, vocab)?;
        let embedding_norm = weights.norm("token_embd_norm.weight", width)?;
        let triple = width.checked_mul(3).ok_or(ModelError::Parameter(WIDTH))?;
        let double = hidden.checked_mul(2).ok_or(ModelError::Parameter(HIDDEN))?;
        let mut list = Vec::new();
        for i in 0..layers {
            let name = |part: &str| alloc::format!("blk.{i}.{part}.weight");
            let attention_norm = match i {
                0 => None,
                _ => Some(weights.norm(&name("attn_norm"), width)?),
            };
            list.push(Layer {
                attention_norm,
                qkv: weights.matrix(&name("attn_qkv"), width, triple)?,
                attention_output: weights.matrix(&name("attn_output"), width, width)?,
                hidden_norm: weights.norm(&name("ffn_norm"), width)?,
                up: weights.matrix(&name("ffn_up"), width, double)?,
                down: weights.matrix(&name("ffn_down"), hidden, width)?,
            });
        }
        let output_norm = weights.norm("output_norm.weight", width)?;
        weights.finish()?;
        Ok(Self {
            width,
            heads,
            hidden,
            vocab,
            epsilon: scale(gguf, EPSILON)?.ok_or(ModelError::Parameter(EPSILON))?,
            pattern: required(gguf, PATTERN, 1)?,
            reach: required(gguf, WINDOW, 1)? / 2,
            base: base(BASE)?,
            local_base: base(LOCAL_BASE)?,
            embedding,
            embedding_norm,
            layers: list,
            output_norm,
        })
    }

    /// Valores do vetor de saída.
    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }
}

/// Os vetores de trabalho de uma thread.
#[derive(Debug)]
struct Scratch {
    /// Entrada de uma operação, normalizada.
    norm: Vec<f32>,
    /// Chaves e valores de um token, ainda sem girar.
    kv: Vec<f32>,
    query: Vec<f32>,
    /// Uma cabeça reordenada para o `RoPE`.
    turned: Vec<f32>,
    /// Saída das cabeças, seguida.
    joined: Vec<f32>,
    scores: Vec<f32>,
    up: Vec<f32>,
    out: Vec<f32>,
    quantized: Quantized,
}

/// Calcula os embeddings de um modelo, um texto de cada vez.
///
/// Os kernels deixam valores nos registradores SIMD; quem chama devolve o
/// estado inicial depois, como no [`crate::Decoder`].
#[derive(Debug)]
pub struct Embedder<'m, W> {
    model: &'m EmbedModel<'m>,
    kernels: Kernels,
    workers: W,
    /// Os giros de cada posição, com a base das camadas globais e das locais.
    turns: [Vec<f32>; 2],
    scratch: Vec<Scratch>,
    /// Um vetor por token.
    h: Vec<f32>,
    /// Chaves e valores de um token em `F16`, um token depois do outro.
    by_token: Vec<u8>,
    /// Os mesmos, um cabeçote depois do outro: chaves e valores de cada um.
    by_head: Vec<u8>,
    ones: Vec<f32>,
}

impl<'m, W: Workers> Embedder<'m, W> {
    /// Aloca o trabalho de textos de até [`EMBED_TOKENS`] tokens.
    #[must_use]
    pub fn new(model: &'m EmbedModel<'m>, kernels: Kernels, workers: W) -> Self {
        let head = model.width / model.heads;
        let zeros = |n: usize| vec![0.0; n];
        let turns = [model.base, model.local_base].map(|base| {
            let rope = Rope::new(base, head, EMBED_TOKENS);
            let mut table = zeros(head * EMBED_TOKENS);
            for (at, out) in table.chunks_exact_mut(head).enumerate() {
                // O `rope` foi feito para esta cabeça e este contexto.
                let _ = rope.turns(at, out);
            }
            table
        });
        let widest = (3 * model.width).max(2 * model.hidden);
        let scratch = (0..workers.count().max(1))
            .map(|_| Scratch {
                norm: zeros(model.width),
                kv: zeros(2 * model.width),
                query: zeros(model.width),
                turned: zeros(head),
                joined: zeros(model.width),
                scores: zeros(EMBED_TOKENS),
                up: zeros(2 * model.hidden),
                out: zeros(model.width),
                quantized: Quantized::new(widest),
            })
            .collect();
        Self {
            model,
            kernels,
            workers,
            turns,
            scratch,
            h: zeros(EMBED_TOKENS * model.width),
            by_token: vec![0; EMBED_TOKENS * 4 * model.width],
            by_head: vec![0; EMBED_TOKENS * 4 * model.width],
            ones: vec![1.0; model.width],
        }
    }

    /// O vetor de `tokens` (com os de início e de fim), em `out`.
    ///
    /// # Errors
    ///
    /// [`DecodeError::Token`] para token fora do vocabulário,
    /// [`DecodeError::Full`] sem tokens ou com mais de [`EMBED_TOKENS`], e
    /// [`DecodeError::Shape`] se `out` não tem um valor por dimensão.
    pub fn embed(&mut self, tokens: &[u32], out: &mut [i8]) -> Result<(), DecodeError> {
        let model = self.model;
        let (n, width) = (tokens.len(), model.width);
        if n == 0 || n > EMBED_TOKENS {
            return Err(DecodeError::Full);
        }
        if out.len() != width {
            return Err(DecodeError::Shape);
        }
        if tokens.iter().any(|&t| t as usize >= model.vocab) {
            return Err(DecodeError::Token);
        }
        let k = self.kernels;
        let rows = self.h.chunks_exact_mut(width);
        for (&token, h) in tokens.iter().zip(rows) {
            let scratch = self.scratch.first_mut().ok_or(ShapeError)?;
            model.embedding.row(token as usize, &mut scratch.norm)?;
            layer_norm(
                k,
                &self.ones,
                &scratch.norm,
                &model.embedding_norm,
                model.epsilon,
                h,
            )?;
        }
        let last = model.layers.len() - 1;
        for (i, layer) in model.layers.iter().enumerate() {
            let local = !i.is_multiple_of(model.pattern);
            self.keys(layer, n, usize::from(local))?;
            // Na última camada só o primeiro token importa.
            let queries = if i == last { 1 } else { n };
            self.attend(layer, n, queries, local)?;
        }
        let scratch = self.scratch.first_mut().ok_or(ShapeError)?;
        let first = self.h.get(..width).ok_or(ShapeError)?;
        let v = &mut scratch.out;
        layer_norm(k, &self.ones, first, &model.output_norm, model.epsilon, v)?;
        let length = sqrt(k.dot(v, v)?);
        k.scale(v, EMBED_SCALE / length);
        for (out, &v) in out.iter_mut().zip(v.iter()) {
            *out = round(v);
        }
        Ok(())
    }

    /// Chaves e valores de todos os tokens na camada, já girados e agrupados
    /// por cabeça.
    fn keys(&mut self, layer: &Layer, n: usize, rope: usize) -> Result<(), ShapeError> {
        let (k, model, workers) = (self.kernels, self.model, &self.workers);
        let width = model.width;
        let head = width / model.heads;
        let per = share(workers, n);
        let turns = &self.turns[rope];
        let (h, ones) = (&self.h, &self.ones);
        let jobs = h
            .get(..n * width)
            .ok_or(ShapeError)?
            .chunks(per * width)
            .zip(self.by_token.chunks_mut(per * 4 * width))
            .zip(&mut self.scratch)
            .enumerate();
        let keys_and_values = layer.qkv.rows(width, 2 * width).ok_or(ShapeError)?;
        spread(workers, jobs, |(part, ((h, out), s))| {
            let tokens = h.chunks_exact(width).zip(out.chunks_exact_mut(4 * width));
            for (at, (h, out)) in tokens.enumerate() {
                let position = *part * per + at;
                if let Some(weights) = &layer.attention_norm {
                    layer_norm(k, ones, h, weights, model.epsilon, &mut s.norm)?;
                } else {
                    s.norm.copy_from_slice(h);
                }
                keys_and_values.mul(k, &crate::Serial, &s.norm, &mut s.quantized, &mut s.kv)?;
                let turn = turns
                    .get(position * head..(position + 1) * head)
                    .ok_or(ShapeError)?;
                let (keys, _) = s.kv.split_at_mut(width);
                for key in keys.chunks_exact_mut(head) {
                    rotate(k, key, turn, &mut s.turned)?;
                }
                store_f16(&s.kv, out)?;
            }
            Ok(())
        })?;
        // De um token depois do outro para uma cabeça depois da outra.
        let bytes = 2 * head;
        for (position, token) in self.by_token.chunks_exact(4 * width).take(n).enumerate() {
            for (group, half) in token.chunks_exact(2 * width).enumerate() {
                for (at, piece) in half.chunks_exact(bytes).enumerate() {
                    let start = ((2 * at + group) * EMBED_TOKENS + position) * bytes;
                    let to = self.by_head.get_mut(start..start + bytes);
                    to.ok_or(ShapeError)?.copy_from_slice(piece);
                }
            }
        }
        Ok(())
    }

    /// Atenção e rede dos primeiros `queries` tokens, somadas a `h`.
    fn attend(
        &mut self,
        layer: &Layer,
        n: usize,
        queries: usize,
        local: bool,
    ) -> Result<(), ShapeError> {
        let (k, model, workers) = (self.kernels, self.model, &self.workers);
        let width = model.width;
        let head = width / model.heads;
        let attention_scale = 1.0 / sqrt_of(head);
        let per = share(workers, queries);
        let turns = &self.turns[usize::from(local)];
        let (by_head, ones) = (&self.by_head, &self.ones);
        let consultas = layer.qkv.rows(0, width).ok_or(ShapeError)?;
        let jobs = self
            .h
            .get_mut(..queries * width)
            .ok_or(ShapeError)?
            .chunks_mut(per * width)
            .zip(&mut self.scratch)
            .enumerate();
        spread(workers, jobs, |(part, (h, s))| {
            for (at, h) in h.chunks_exact_mut(width).enumerate() {
                let position = *part * per + at;
                match &layer.attention_norm {
                    Some(weights) => {
                        layer_norm(k, ones, h, weights, model.epsilon, &mut s.norm)?;
                    }
                    None => s.norm.copy_from_slice(h),
                }
                consultas.mul(k, &crate::Serial, &s.norm, &mut s.quantized, &mut s.query)?;
                let turn = turns
                    .get(position * head..(position + 1) * head)
                    .ok_or(ShapeError)?;
                for query in s.query.chunks_exact_mut(head) {
                    rotate(k, query, turn, &mut s.turned)?;
                }
                let (from, to) = if local {
                    (
                        position.saturating_sub(model.reach),
                        n.min(position + model.reach + 1),
                    )
                } else {
                    (0, n)
                };
                let each = s
                    .query
                    .chunks_exact(head)
                    .zip(s.joined.chunks_exact_mut(head));
                for (j, (query, out)) in each.enumerate() {
                    let part = |group: usize| {
                        let start = ((2 * j + group) * EMBED_TOKENS) * 2 * head;
                        by_head
                            .get(start + from * 2 * head..start + to * 2 * head)
                            .ok_or(ShapeError)
                    };
                    let (keys, values) = (part(0)?, part(1)?);
                    let scores = s.scores.get_mut(..to - from).ok_or(ShapeError)?;
                    k.mul_f16(keys, query, scores)?;
                    k.scale(scores, attention_scale);
                    k.softmax(scores);
                    out.fill(0.0);
                    for (score, value) in scores.iter().zip(values.chunks_exact(2 * head)) {
                        k.axpy_f16(out, *score, value)?;
                    }
                }
                let (q, serial) = (&mut s.quantized, &crate::Serial);
                layer
                    .attention_output
                    .mul(k, serial, &s.joined, q, &mut s.out)?;
                k.axpy(h, 1.0, &s.out)?;

                layer_norm(k, ones, h, &layer.hidden_norm, model.epsilon, &mut s.norm)?;
                layer.up.mul(k, serial, &s.norm, q, &mut s.up)?;
                let (input, gate) = s.up.split_at_mut(model.hidden);
                k.silu(input);
                k.mul_assign(input, gate)?;
                layer.down.mul(k, serial, input, q, &mut s.out)?;
                k.axpy(h, 1.0, &s.out)?;
            }
            Ok(())
        })
    }
}

/// `out = (x - média) / raiz(variância + eps) * weights`.
fn layer_norm(
    kernels: Kernels,
    ones: &[f32],
    x: &[f32],
    weights: &[f32],
    epsilon: f32,
    out: &mut [f32],
) -> Result<(), ShapeError> {
    if x.len() != out.len() {
        return Err(ShapeError);
    }
    let mean = kernels.dot(x, ones)? * inverse(x.len());
    out.copy_from_slice(x);
    kernels.axpy(out, -mean, ones)?;
    // Com a média zero, a `RMSNorm` é a `LayerNorm`.
    kernels.rms_norm(out, epsilon);
    kernels.mul_assign(out, weights)
}

/// Gira uma cabeça como o `ModernBERT`: o par `(x[i], x[i + n/2])` vai para
/// `(x[2i], x[2i + 1])` e gira ali.
fn rotate(
    kernels: Kernels,
    x: &mut [f32],
    turn: &[f32],
    scratch: &mut [f32],
) -> Result<(), ShapeError> {
    let (first, second) = x.split_at(x.len() / 2);
    for ((pair, a), b) in scratch
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(first)
        .zip(second)
    {
        *pair = [*a, *b];
    }
    x.copy_from_slice(scratch);
    kernels.rotate(x, turn)
}

#[allow(clippy::cast_precision_loss, reason = "vetores têm poucos valores")]
fn inverse(n: usize) -> f32 {
    1.0 / n as f32
}

#[allow(clippy::cast_precision_loss, reason = "cabeças têm poucos valores")]
fn sqrt_of(n: usize) -> f32 {
    sqrt(n as f32)
}

/// O inteiro mais perto, preso a `[-127, 127]`; sem as funções do `std`.
#[allow(clippy::cast_possible_truncation, reason = "preso antes")]
fn round(x: f32) -> i8 {
    let x = x.clamp(-127.0, 127.0);
    // `as` trunca para zero.
    let half = if x < 0.0 { -0.5 } else { 0.5 };
    (x + half) as i8
}
