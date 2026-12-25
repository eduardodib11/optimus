//! O decodificador: um token por vez pelas camadas do modelo.
//!
//! Cada camada soma ao vetor do token a saída da atenção e a de uma rede
//! `SwiGLU`, as duas sobre o vetor normalizado:
//!
//! ```text
//! h = embedding(token) * embedding_scale
//! h += residual_scale * atenção(rms_norm(h))
//! h += residual_scale * down(silu(gate(n)) * up(n)),  n = rms_norm(h)
//! logits = saída(rms_norm(h)) / logit_scale
//! ```
//!
//! A atenção gira consultas e chaves pela posição (`RoPE`), guarda chaves e
//! valores do token no [`Cache`] em `F16` e soma os valores de todas as
//! posições até a atual, com o peso `softmax(consulta · chave *
//! attention_scale)`.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::matrix::Quantized;
use crate::model::{Layer, Shape};
use crate::rope::Rope;
use crate::workers::{share, spread};
use crate::{Kernels, Model, ShapeError, Workers, store_f16};

/// Por que um token não foi calculado. O cache fica como estava.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// O token não está no vocabulário.
    Token,
    /// O contexto do cache acabou.
    Full,
    /// O cache é de outro modelo, maior que o contexto do decodificador ou
    /// não cabe na memória dada.
    Cache,
    /// Tamanhos que não combinam: defeito do `oie`, não do pedido.
    Shape,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Token => "token fora do vocabulário",
            Self::Full => "o contexto acabou",
            Self::Cache => "cache que não serve a este decodificador",
            Self::Shape => "os tamanhos dos vetores não combinam",
        })
    }
}

impl core::error::Error for DecodeError {}

impl From<ShapeError> for DecodeError {
    fn from(_: ShapeError) -> Self {
        Self::Shape
    }
}

/// Chaves e valores dos tokens de uma sessão, em `F16` (ADR 0084, item 10).
///
/// A memória vem de quem chama (no sistema, páginas grandes). Cada cabeça de
/// cada camada tem as chaves de todas as posições seguidas, e depois os
/// valores. O que está além de [`Self::len`] nunca é lido.
#[derive(Debug)]
pub struct Cache<S> {
    storage: S,
    shape: Shape,
    context: usize,
    len: usize,
}

impl<S: AsRef<[u8]> + AsMut<[u8]>> Cache<S> {
    /// Cache vazio para `context` tokens, em `storage`, que tem de ter
    /// [`Model::cache_bytes`].
    ///
    /// # Errors
    ///
    /// [`DecodeError::Cache`] se o contexto é zero ou maior que o do modelo,
    /// ou se `storage` é pequeno.
    pub fn new(model: &Model, context: usize, storage: S) -> Result<Self, DecodeError> {
        match model.cache_bytes(context) {
            Some(bytes) if bytes <= storage.as_ref().len() => Ok(Self {
                storage,
                shape: model.shape,
                context,
                len: 0,
            }),
            _ => Err(DecodeError::Cache),
        }
    }

    /// Tokens guardados.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Sem token nenhum.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Tokens que cabem.
    #[must_use]
    pub fn context(&self) -> usize {
        self.context
    }

    /// Onde começam as chaves (e, uma cabeça adiante, os valores) da cabeça
    /// `kv` da camada `layer`.
    fn start(&self, layer: usize, kv: usize) -> (usize, usize) {
        // Dentro de `cache_bytes`, que foi calculado sem estourar.
        let bytes = 2 * self.shape.head * self.context;
        (2 * (layer * self.shape.kv_heads + kv) * bytes, bytes)
    }

    /// Guarda as chaves e os valores da posição `len` numa camada.
    fn store(&mut self, layer: usize, keys: &[f32], values: &[f32]) -> Result<(), ShapeError> {
        let head = self.shape.head;
        let row = 2 * head;
        let pairs = keys.chunks_exact(head).zip(values.chunks_exact(head));
        for (kv, (key, value)) in pairs.enumerate() {
            let (start, bytes) = self.start(layer, kv);
            for (x, start) in [(key, start), (value, start + bytes)] {
                let at = start + self.len * row;
                let out = self.storage.as_mut().get_mut(at..at + row);
                store_f16(x, out.ok_or(ShapeError)?)?;
            }
        }
        Ok(())
    }

    /// As chaves e os valores de uma cabeça até a posição `len`, inclusive.
    fn head(&self, layer: usize, kv: usize) -> Result<(&[u8], &[u8]), ShapeError> {
        let (start, bytes) = self.start(layer, kv);
        let filled = (self.len + 1) * 2 * self.shape.head;
        let storage = self.storage.as_ref();
        let part = |at: usize| storage.get(at..at + filled).ok_or(ShapeError);
        Ok((part(start)?, part(start + bytes)?))
    }
}

/// Passa tokens por um modelo. Serve a várias sessões, uma de cada vez: tudo
/// o que é de uma sessão está no [`Cache`] dela.
///
/// Os kernels deixam valores nos registradores SIMD; ao fim de cada token,
/// cada thread que calculou chama `ostd::arch::simd_reset` (ADR 0084, item
/// 3).
#[derive(Debug)]
pub struct Decoder<'m, W> {
    model: &'m Model<'m>,
    kernels: Kernels,
    workers: W,
    rope: Rope,
    context: usize,
    /// Cabeças por trabalho: fixo, porque `Work::scores` tem um contexto para
    /// cada trabalho.
    heads: usize,
    work: Work,
}

/// Vetores de trabalho, alocados uma vez.
#[derive(Debug)]
struct Work {
    /// O vetor que passa de camada em camada.
    h: Vec<f32>,
    /// `h` normalizado.
    norm: Vec<f32>,
    /// Saída da atenção ou da rede, antes de somar em `h`.
    out: Vec<f32>,
    turns: Vec<f32>,
    query: Vec<f32>,
    key: Vec<f32>,
    value: Vec<f32>,
    /// Os valores somados de cada cabeça.
    heads: Vec<f32>,
    /// Peso de cada posição, um contexto por thread.
    scores: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    logits: Vec<f32>,
    quantized: Quantized,
}

impl<'m, W: Workers> Decoder<'m, W> {
    /// Um decodificador para caches de até `context` tokens (limitado ao do
    /// modelo). Aloca quatro bytes por token do contexto para cada thread:
    /// o contexto do modelo vem do arquivo, então quem chama escolhe o dele.
    #[must_use]
    pub fn new(model: &'m Model<'m>, kernels: Kernels, workers: W, context: usize) -> Self {
        let context = context.min(model.context);
        let Shape { kv_heads, head, .. } = model.shape;
        let query = model.heads * head;
        let zeros = |n: usize| vec![0.0; n];
        let heads = share(&workers, model.heads);
        let parts = model.heads.div_ceil(heads);
        Self {
            model,
            kernels,
            rope: Rope::new(model.rope_base, head, context),
            context,
            heads,
            work: Work {
                h: zeros(model.width),
                norm: zeros(model.width),
                out: zeros(model.width),
                turns: zeros(head),
                query: zeros(query),
                key: zeros(kv_heads * head),
                value: zeros(kv_heads * head),
                heads: zeros(query),
                scores: zeros(parts * context),
                gate: zeros(model.hidden),
                up: zeros(model.hidden),
                logits: zeros(model.vocab),
                quantized: Quantized::new(model.width.max(model.hidden).max(query)),
            },
            workers,
        }
    }

    /// Acrescenta `token` à sessão, sem calcular logits: para os tokens do
    /// pedido, menos o último.
    ///
    /// # Errors
    ///
    /// [`DecodeError`]; a sessão fica como estava.
    pub fn push<S>(&mut self, cache: &mut Cache<S>, token: u32) -> Result<(), DecodeError>
    where
        S: AsRef<[u8]> + AsMut<[u8]> + Sync,
    {
        self.forward(cache, token)?;
        cache.len += 1;
        Ok(())
    }

    /// Passa `token` pelas camadas e deixa o resultado em `h`. O cache só o
    /// conta quando quem chama aumenta `len`.
    fn forward<S>(&mut self, cache: &mut Cache<S>, token: u32) -> Result<(), DecodeError>
    where
        S: AsRef<[u8]> + AsMut<[u8]> + Sync,
    {
        let token = token as usize;
        if token >= self.model.vocab {
            return Err(DecodeError::Token);
        }
        if cache.shape != self.model.shape || cache.context > self.context {
            return Err(DecodeError::Cache);
        }
        if cache.len >= cache.context {
            return Err(DecodeError::Full);
        }
        let model = self.model;
        model.embedding.row(token, &mut self.work.h)?;
        self.kernels.scale(&mut self.work.h, model.embedding_scale);
        self.rope.turns(cache.len, &mut self.work.turns)?;
        for (i, layer) in model.layers.iter().enumerate() {
            self.attention(cache, i, layer)?;
            self.feed_forward(layer)?;
        }
        Ok(())
    }

    /// Como [`Self::push`], e devolve os logits do token seguinte, um por
    /// token do vocabulário.
    ///
    /// # Errors
    ///
    /// [`DecodeError`]; a sessão fica como estava.
    pub fn predict<S>(&mut self, cache: &mut Cache<S>, token: u32) -> Result<&[f32], DecodeError>
    where
        S: AsRef<[u8]> + AsMut<[u8]> + Sync,
    {
        self.forward(cache, token)?;
        let (k, model, w) = (self.kernels, self.model, &mut self.work);
        normalize(k, &w.h, &model.output_norm, model.epsilon, &mut w.norm)?;
        let (q, logits) = (&mut w.quantized, &mut w.logits);
        model.output.mul(k, &self.workers, &w.norm, q, logits)?;
        k.scale(logits, 1.0 / model.logit_scale);
        cache.len += 1;
        Ok(logits)
    }

    /// Atenção da camada `i`, somada a `h`.
    fn attention<S>(
        &mut self,
        cache: &mut Cache<S>,
        i: usize,
        layer: &Layer,
    ) -> Result<(), ShapeError>
    where
        S: AsRef<[u8]> + AsMut<[u8]> + Sync,
    {
        let (k, model, workers) = (self.kernels, self.model, &self.workers);
        let w = &mut self.work;
        let head = model.shape.head;
        normalize(k, &w.h, &layer.attention_norm, model.epsilon, &mut w.norm)?;
        for (matrix, out) in [
            (&layer.query, &mut w.query),
            (&layer.key, &mut w.key),
            (&layer.value, &mut w.value),
        ] {
            matrix.mul(k, workers, &w.norm, &mut w.quantized, out)?;
        }
        for x in [&mut w.query, &mut w.key] {
            for x in x.chunks_exact_mut(head) {
                k.rotate(x, &w.turns)?;
            }
        }
        cache.store(i, &w.key, &w.value)?;

        // Cada thread leva algumas cabeças e o lugar dos pesos dela.
        let (cache, filled) = (&*cache, cache.len + 1);
        let group = model.heads / model.shape.kv_heads;
        let heads = self.heads;
        let queries = w.query.chunks(heads * head);
        let outs = w.heads.chunks_mut(heads * head);
        let scores = w.scores.chunks_mut(self.context);
        let jobs = queries.zip(outs).zip(scores).enumerate();
        spread(workers, jobs, |(part, ((query, out), scores))| {
            let scores = scores.get_mut(..filled).ok_or(ShapeError)?;
            let each = query.chunks_exact(head).zip(out.chunks_exact_mut(head));
            for (j, (query, out)) in each.enumerate() {
                let (keys, values) = cache.head(i, (*part * heads + j) / group)?;
                k.mul_f16(keys, query, scores)?;
                k.scale(scores, model.attention_scale);
                k.softmax(scores);
                out.fill(0.0);
                for (score, value) in scores.iter().zip(values.chunks_exact(2 * head)) {
                    k.axpy_f16(out, *score, value)?;
                }
            }
            Ok(())
        })?;
        let (q, out) = (&mut w.quantized, &mut w.out);
        layer.attention_output.mul(k, workers, &w.heads, q, out)?;
        k.axpy(&mut w.h, model.residual_scale, out)
    }

    /// Rede `SwiGLU` da camada, somada a `h`.
    fn feed_forward(&mut self, layer: &Layer) -> Result<(), ShapeError> {
        let (k, model, workers) = (self.kernels, self.model, &self.workers);
        let w = &mut self.work;
        let q = &mut w.quantized;
        normalize(k, &w.h, &layer.hidden_norm, model.epsilon, &mut w.norm)?;
        layer.gate.mul(k, workers, &w.norm, q, &mut w.gate)?;
        layer.up.mul(k, workers, &w.norm, q, &mut w.up)?;
        k.silu(&mut w.gate);
        k.mul_assign(&mut w.gate, &w.up)?;
        layer.down.mul(k, workers, &w.gate, q, &mut w.out)?;
        k.axpy(&mut w.h, model.residual_scale, &w.out)
    }
}

/// `out = rms_norm(x) * weights`.
fn normalize(
    kernels: Kernels,
    x: &[f32],
    weights: &[f32],
    epsilon: f32,
    out: &mut [f32],
) -> Result<(), ShapeError> {
    if x.len() != out.len() {
        return Err(ShapeError);
    }
    out.copy_from_slice(x);
    kernels.rms_norm(out, epsilon);
    kernels.mul_assign(out, weights)
}
