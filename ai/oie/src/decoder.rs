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
//! valores do token no [`Cache`] e soma os valores de todas as posições até a
//! atual, com o peso `softmax(consulta · chave * attention_scale)`. Com o
//! cache em 8 bits a consulta também vai a 8 bits, e o produto é o dos
//! kernels `Q8_0`.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::matrix::Quantized;
use crate::model::{Layer, Shape};
use crate::quant::{Q8_0_LEN, Q80, store_q80};
use crate::rope::Rope;
use crate::workers::{share, spread};
use crate::{Kernels, KvType, Model, ShapeError, Workers, store_f16};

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

/// Chaves e valores dos tokens de uma sessão (ADR 0084, itens 9 e 10).
///
/// A memória vem de quem chama (no sistema, páginas grandes). Cada cabeça de
/// cada camada tem as chaves de todas as posições seguidas, e depois os
/// valores. O que está além de [`Self::len`] nunca é lido.
///
/// A sessão é de um dono (no sistema, o badge do cliente) e só aproveita o
/// que outra já calculou ([`Self::resume`]) se o dono é o mesmo: senão um
/// cliente descobriria pelo tempo o que o outro pediu.
#[derive(Debug)]
pub struct Cache<S> {
    storage: S,
    shape: Shape,
    kind: KvType,
    context: usize,
    owner: u64,
    /// Os tokens guardados, um por posição.
    tokens: Vec<u32>,
}

impl<S: AsRef<[u8]> + AsMut<[u8]>> Cache<S> {
    /// Cache vazio do dono `owner`, para `context` tokens, em `storage`, que
    /// tem de ter [`Model::cache_bytes`].
    ///
    /// # Errors
    ///
    /// [`DecodeError::Cache`] se o contexto é zero ou maior que o do modelo,
    /// ou se `storage` é pequeno.
    pub fn new(
        model: &Model,
        kind: KvType,
        context: usize,
        owner: u64,
        storage: S,
    ) -> Result<Self, DecodeError> {
        match model.cache_bytes(kind, context) {
            Some(bytes) if bytes <= storage.as_ref().len() => Ok(Self {
                storage,
                shape: model.shape,
                kind,
                context,
                owner,
                tokens: Vec::with_capacity(context),
            }),
            _ => Err(DecodeError::Cache),
        }
    }

    /// Tokens guardados.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    /// Sem token nenhum.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// Tokens que cabem.
    #[must_use]
    pub fn context(&self) -> usize {
        self.context
    }

    /// O cache de prefixo: recomeça a sessão com o que `from` já calculou do
    /// começo de `prompt`, e devolve quantos tokens são. Quem chama passa só
    /// `prompt[n..]`. O último token do pedido nunca é copiado, porque os
    /// logits dele têm de ser calculados.
    ///
    /// O que a sessão tinha é apagado. Nada é copiado (devolve 0) se `from` é
    /// de outro dono, de outra forma ou de outro [`KvType`]. `from` tem de ser
    /// do mesmo modelo: o cache não sabe de que pesos veio.
    pub fn resume<T: AsRef<[u8]> + AsMut<[u8]>>(
        &mut self,
        from: &Cache<T>,
        prompt: &[u32],
    ) -> usize {
        self.tokens.clear();
        if (from.owner, from.shape, from.kind) != (self.owner, self.shape, self.kind) {
            return 0;
        }
        let same = from.tokens.iter().zip(prompt).take_while(|(a, b)| a == b);
        let limit = prompt.len().saturating_sub(1).min(self.context);
        let n = same.count().min(limit);
        if self.copy(from, n).is_err() {
            return 0;
        }
        self.tokens.extend(prompt.iter().take(n));
        n
    }

    /// Recomeça a sessão aproveitando o começo de `prompt` que ela mesma já
    /// calculou, sem copiar nada, e devolve quantos tokens são. Como em
    /// [`Self::resume`], o último token do pedido nunca é aproveitado.
    pub fn rewind(&mut self, prompt: &[u32]) -> usize {
        let same = self.tokens.iter().zip(prompt).take_while(|(a, b)| a == b);
        let n = same.count().min(prompt.len().saturating_sub(1));
        self.tokens.truncate(n);
        n
    }

    /// Copia as primeiras `n` posições de um cache da mesma forma.
    fn copy<T: AsRef<[u8]> + AsMut<[u8]>>(
        &mut self,
        from: &Cache<T>,
        n: usize,
    ) -> Result<(), ShapeError> {
        let filled = n * self.row();
        for layer in 0..self.shape.layers {
            for kv in 0..self.shape.kv_heads {
                let (to, bytes) = self.start(layer, kv);
                let (at, from_bytes) = from.start(layer, kv);
                for (to, at) in [(to, at), (to + bytes, at + from_bytes)] {
                    let source = from.storage.as_ref().get(at..at + filled);
                    let target = self.storage.as_mut().get_mut(to..to + filled);
                    target
                        .ok_or(ShapeError)?
                        .copy_from_slice(source.ok_or(ShapeError)?);
                }
            }
        }
        Ok(())
    }

    /// Bytes de uma chave (ou valor). Cabe: está em `cache_bytes`.
    fn row(&self) -> usize {
        self.shape.row_bytes(self.kind).unwrap_or(0)
    }

    /// Onde começam as chaves (e, uma cabeça adiante, os valores) da cabeça
    /// `kv` da camada `layer`.
    fn start(&self, layer: usize, kv: usize) -> (usize, usize) {
        // Dentro de `cache_bytes`, que foi calculado sem estourar.
        let bytes = self.row() * self.context;
        (2 * (layer * self.shape.kv_heads + kv) * bytes, bytes)
    }

    /// Guarda as chaves e os valores da posição `len` numa camada. `pad` e
    /// `blocks` são lugar para uma cabeça a caminho dos 8 bits.
    fn store(
        &mut self,
        kernels: Kernels,
        layer: usize,
        (keys, values): (&[f32], &[f32]),
        pad: &mut [f32],
        blocks: &mut [Q80],
    ) -> Result<(), ShapeError> {
        let (head, row) = (self.shape.head, self.row());
        let pairs = keys.chunks_exact(head).zip(values.chunks_exact(head));
        for (kv, (key, value)) in pairs.enumerate() {
            let (start, bytes) = self.start(layer, kv);
            for (x, start) in [(key, start), (value, start + bytes)] {
                let at = start + self.tokens.len() * row;
                let out = self.storage.as_mut().get_mut(at..at + row);
                let out = out.ok_or(ShapeError)?;
                match self.kind {
                    KvType::F16 => store_f16(x, out)?,
                    KvType::Q8 => {
                        quantize_head(kernels, x, pad, blocks)?;
                        store_q80(blocks, out)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// As chaves e os valores de uma cabeça até a posição `len`, inclusive.
    fn head(&self, layer: usize, kv: usize) -> Result<(&[u8], &[u8]), ShapeError> {
        let (start, bytes) = self.start(layer, kv);
        let filled = (self.tokens.len() + 1) * self.row();
        let storage = self.storage.as_ref();
        let part = |at: usize| storage.get(at..at + filled).ok_or(ShapeError);
        Ok((part(start)?, part(start + bytes)?))
    }
}

/// Uma cabeça em 8 bits, completada com zeros até os blocos.
fn quantize_head(
    kernels: Kernels,
    x: &[f32],
    pad: &mut [f32],
    out: &mut [Q80],
) -> Result<(), ShapeError> {
    let pad = pad.get_mut(..out.len() * Q8_0_LEN).ok_or(ShapeError)?;
    pad.fill(0.0);
    pad.get_mut(..x.len()).ok_or(ShapeError)?.copy_from_slice(x);
    kernels.quantize_80(pad, out)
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
    /// As consultas em 8 bits, uma cabeça depois da outra.
    query_q8: Vec<Q80>,
    /// Uma cabeça completada com zeros, e ela em 8 bits.
    pad: Vec<f32>,
    block: Vec<Q80>,
    key: Vec<f32>,
    value: Vec<f32>,
    /// Os valores somados de cada cabeça (no cache em 8 bits, completados
    /// até os blocos antes de juntar).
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
        let blocks = model.shape.blocks();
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
                query_q8: vec![Q80::ZERO; model.heads * blocks],
                pad: zeros(blocks * Q8_0_LEN),
                block: vec![Q80::ZERO; blocks],
                key: zeros(kv_heads * head),
                value: zeros(kv_heads * head),
                heads: zeros(model.heads * blocks * Q8_0_LEN),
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
        cache.tokens.push(token);
        Ok(())
    }

    /// Passa `token` pelas camadas e deixa o resultado em `h`. O cache só o
    /// conta quando quem chama o acrescenta aos tokens.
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
        if cache.len() >= cache.context {
            return Err(DecodeError::Full);
        }
        let model = self.model;
        model.embedding.row(token, &mut self.work.h)?;
        self.kernels.scale(&mut self.work.h, model.embedding_scale);
        self.rope.turns(cache.len(), &mut self.work.turns)?;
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
        cache.tokens.push(token);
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
        cache.store(k, i, (&w.key, &w.value), &mut w.pad, &mut w.block)?;

        let blocks = model.shape.blocks();
        // Valores somados por cabeça: no cache em 8 bits, blocos inteiros.
        let width = match cache.kind {
            KvType::F16 => head,
            KvType::Q8 => blocks * Q8_0_LEN,
        };
        if cache.kind == KvType::Q8 {
            let each = w.query.chunks_exact(head);
            for (query, out) in each.zip(w.query_q8.chunks_exact_mut(blocks)) {
                quantize_head(k, query, &mut w.pad, out)?;
            }
        }

        // Cada thread leva algumas cabeças e o lugar dos pesos dela.
        let (cache, filled) = (&*cache, cache.len() + 1);
        let group = model.heads / model.shape.kv_heads;
        let (heads, row) = (self.heads, cache.row());
        let query_q8 = &w.query_q8;
        let queries = w.query.chunks(heads * head);
        let sums = w.heads.get_mut(..model.heads * width).ok_or(ShapeError)?;
        let outs = sums.chunks_mut(heads * width);
        let scores = w.scores.chunks_mut(self.context);
        let jobs = queries.zip(outs).zip(scores).enumerate();
        spread(workers, jobs, |(part, ((query, out), scores))| {
            let scores = scores.get_mut(..filled).ok_or(ShapeError)?;
            let each = query.chunks_exact(head).zip(out.chunks_exact_mut(width));
            for (j, (query, out)) in each.enumerate() {
                let at = *part * heads + j;
                let (keys, values) = cache.head(i, at / group)?;
                match cache.kind {
                    KvType::F16 => k.mul_f16(keys, query, scores)?,
                    KvType::Q8 => {
                        let query = query_q8.get(at * blocks..(at + 1) * blocks);
                        k.mul_q80(keys, query.ok_or(ShapeError)?, scores)?;
                    }
                }
                k.scale(scores, model.attention_scale);
                k.softmax(scores);
                out.fill(0.0);
                for (score, value) in scores.iter().zip(values.chunks_exact(row)) {
                    match cache.kind {
                        KvType::F16 => k.axpy_f16(out, *score, value)?,
                        KvType::Q8 => k.axpy_q80(out, *score, value)?,
                    }
                }
            }
            Ok(())
        })?;
        // Tira o que completava os blocos, para as cabeças ficarem seguidas.
        if width != head {
            for at in 1..model.heads {
                w.heads
                    .copy_within(at * width..at * width + head, at * head);
            }
        }
        let joined = w.heads.get(..model.heads * head).ok_or(ShapeError)?;
        let (q, out) = (&mut w.quantized, &mut w.out);
        layer.attention_output.mul(k, workers, joined, q, out)?;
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
