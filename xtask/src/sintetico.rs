//! Modelo sintético do M8 (ADR 0088, item 4): um GGUF v3 minúsculo, com a
//! forma do Granite, tokenizador de bytes e pesos tirados de uma semente.
//! Não entende nada: serve para conferir o carregamento e a conta do `oie`.
//!
//! Tipos: `F16` e `Q8_0` nas matrizes e `F32` nas normalizações, como nos
//! GGUF publicados (tensores de uma dimensão).

/// Semente do modelo da imagem de teste.
pub const SEMENTE: u64 = 0x0D0E_2026;

const DIM: u64 = 64;
const FFN: u64 = 128;
const CAMADAS: u64 = 2;
const CABECAS: u64 = 4;
const CABECAS_KV: u32 = 2;
/// Dimensão de Q por cabeça e de K e V somadas.
const CABECA: u64 = DIM / CABECAS;
const DIM_KV: u64 = CABECA * CABECAS_KV as u64;

const ALINHAMENTO: usize = 32;

/// Junções do BPE, na ordem de prioridade (em bytes do GPT-2: `Ġ` é espaço).
const JUNCOES: &[(&str, &str)] = &[("o", "s"), ("a", "s"), ("Ġ", "d"), ("Ġd", "e")];
/// Tokens de controle; o último é o de início e de fim.
const CONTROLE: &[&str] = &["<|start_of_role|>", "<|end_of_role|>", "<|end_of_text|>"];

/// O codificador sintético (T-828): a forma do `ModernBERT` do Granite
/// Embedding, com janela pequena para as camadas locais não verem tudo.
const E_DIM: u64 = 64;
const E_FFN: u64 = 96;
const E_CAMADAS: u64 = 4;
const E_CABECAS: u64 = 4;
const E_JANELA: u32 = 8;
const E_PADRAO: u32 = 3;
const E_CONTROLE: &[&str] = &["<|startoftext|>", "<|return|>"];

/// `SplitMix64`: a mesma semente dá o mesmo arquivo em qualquer máquina.
struct Sorteio(u64);

impl Sorteio {
    fn proximo(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Entre -1 e 1.
    #[allow(clippy::cast_precision_loss)]
    fn unidade(&mut self) -> f32 {
        ((self.proximo() >> 40) as f32) / f32::from(1u16 << 15) / 256.0 - 1.0
    }
}

#[derive(Clone, Copy)]
pub enum Tipo {
    F32 = 0,
    F16 = 1,
    Q8_0 = 8,
}

/// `f32` para meia precisão, truncando; os valores daqui são normais.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn meia(x: f32) -> u16 {
    let b = x.to_bits();
    let sinal = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return sinal;
    }
    sinal | ((exp as u16) << 10) | ((b >> 13) & 0x3FF) as u16
}

/// `f32` para meia precisão, arredondando ao mais próximo; para valores
/// positivos e normais, o que as escalas do `Q8_0` são.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
pub fn meia_arredondada(x: f32) -> u16 {
    let b = x.to_bits().wrapping_add(0x1000);
    let exp = ((b >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp.min(30) as u16) << 10) | ((b >> 13) & 0x3FF) as u16
}

/// O valor de uma meia precisão positiva e normal (ou zero).
pub fn inteira(h: u16) -> f32 {
    if h == 0 {
        return 0.0;
    }
    f32::from_bits(((u32::from(h) >> 10) + 112) << 23 | (u32::from(h) & 0x3FF) << 13)
}

fn pesos(s: &mut Sorteio, tipo: Tipo, n: u64) -> Vec<u8> {
    let mut v = Vec::new();
    match tipo {
        // Normalizações: perto de 1.
        Tipo::F32 => (0..n).for_each(|_| v.extend((1.0 + s.unidade() * 0.1).to_le_bytes())),
        Tipo::F16 => (0..n).for_each(|_| v.extend(meia(s.unidade() * 0.1).to_le_bytes())),
        // Blocos de 32: uma escala em meia precisão e 32 inteiros (34 bytes).
        Tipo::Q8_0 => (0..n / 32).for_each(|_| {
            v.extend(meia(0.1 / 127.0).to_le_bytes());
            v.extend((0..32).map(|_| (s.proximo() % 255).wrapping_sub(127).to_le_bytes()[0]));
        }),
    }
    v
}

fn texto(v: &mut Vec<u8>, s: &str) {
    v.extend((s.len() as u64).to_le_bytes());
    v.extend(s.as_bytes());
}

pub enum Valor<'a> {
    U32(u32),
    F32(f32),
    Bool(bool),
    Texto(&'a str),
    Textos(&'a [String]),
    Inteiros(&'a [i32]),
    Bytes(&'a [u8]),
}

fn chave(v: &mut Vec<u8>, nome: &str, valor: &Valor<'_>) {
    texto(v, nome);
    match valor {
        Valor::U32(x) => {
            v.extend(4u32.to_le_bytes());
            v.extend(x.to_le_bytes());
        }
        Valor::F32(x) => {
            v.extend(6u32.to_le_bytes());
            v.extend(x.to_le_bytes());
        }
        Valor::Bool(x) => {
            v.extend(7u32.to_le_bytes());
            v.push(u8::from(*x));
        }
        Valor::Texto(x) => {
            v.extend(8u32.to_le_bytes());
            texto(v, x);
        }
        Valor::Textos(x) => {
            v.extend(9u32.to_le_bytes());
            v.extend(8u32.to_le_bytes());
            v.extend((x.len() as u64).to_le_bytes());
            x.iter().for_each(|s| texto(v, s));
        }
        Valor::Inteiros(x) => {
            v.extend(9u32.to_le_bytes());
            v.extend(5u32.to_le_bytes());
            v.extend((x.len() as u64).to_le_bytes());
            x.iter().for_each(|i| v.extend(i.to_le_bytes()));
        }
        Valor::Bytes(x) => {
            v.extend(9u32.to_le_bytes());
            v.extend(0u32.to_le_bytes());
            v.extend((x.len() as u64).to_le_bytes());
            v.extend_from_slice(x);
        }
    }
}

/// Os 256 tokens de um byte, como o GPT-2 os escreve: os imprimíveis são eles
/// mesmos e os outros viram `U+0100` em diante.
fn bytes_gpt2() -> Vec<String> {
    let mut outro = 0x100;
    (0..=255u8)
        .map(|b| {
            if matches!(b, b'!'..=b'~' | 0xA1..=0xAC | 0xAE..=0xFF) {
                char::from(b).to_string()
            } else {
                let c = char::from_u32(outro).unwrap_or('?');
                outro += 1;
                c.to_string()
            }
        })
        .collect()
}

fn metadados(tokens: &[String], tipos: &[i32]) -> (u64, Vec<u8>) {
    use Valor::{Bool, F32, Inteiros, Texto, Textos, U32};
    let juncoes: Vec<String> = JUNCOES.iter().map(|(a, b)| format!("{a} {b}")).collect();
    let n = |x: u64| U32(u32::try_from(x).unwrap_or(0));
    let fim = n(tokens.len() as u64 - 1);
    let lista = [
        ("general.architecture", Texto("granite")),
        ("general.name", Texto("Optimus sintetico")),
        ("general.license", Texto("apache-2.0")),
        ("granite.block_count", n(CAMADAS)),
        ("granite.context_length", U32(512)),
        ("granite.embedding_length", n(DIM)),
        ("granite.feed_forward_length", n(FFN)),
        ("granite.attention.head_count", n(CABECAS)),
        ("granite.attention.head_count_kv", U32(CABECAS_KV)),
        ("granite.rope.freq_base", F32(10_000.0)),
        ("granite.rope.dimension_count", n(CABECA)),
        ("granite.attention.layer_norm_rms_epsilon", F32(1e-5)),
        ("granite.attention.scale", F32(0.25)),
        ("granite.embedding_scale", F32(12.0)),
        ("granite.residual_scale", F32(0.263)),
        ("granite.logit_scale", F32(4.0)),
        ("granite.vocab_size", n(tokens.len() as u64)),
        ("tokenizer.ggml.model", Texto("gpt2")),
        ("tokenizer.ggml.pre", Texto("dbrx")),
        ("tokenizer.ggml.tokens", Textos(tokens)),
        ("tokenizer.ggml.token_type", Inteiros(tipos)),
        ("tokenizer.ggml.merges", Textos(&juncoes)),
        ("tokenizer.ggml.bos_token_id", fim),
        ("tokenizer.ggml.eos_token_id", n(tokens.len() as u64 - 1)),
        ("tokenizer.ggml.add_bos_token", Bool(false)),
    ];
    let mut v = Vec::new();
    for (nome, valor) in &lista {
        chave(&mut v, nome, valor);
    }
    (lista.len() as u64, v)
}

/// Os tensores, com as formas na ordem do GGUF (colunas, linhas).
fn tensores(vocab: u64) -> Vec<(String, Vec<u64>, Tipo)> {
    let mut t = vec![("token_embd.weight".into(), vec![DIM, vocab], Tipo::F16)];
    for i in 0..CAMADAS {
        for (nome, forma, tipo) in [
            ("attn_norm", vec![DIM], Tipo::F32),
            ("attn_q", vec![DIM, DIM], Tipo::Q8_0),
            ("attn_k", vec![DIM, DIM_KV], Tipo::Q8_0),
            ("attn_v", vec![DIM, DIM_KV], Tipo::Q8_0),
            ("attn_output", vec![DIM, DIM], Tipo::Q8_0),
            ("ffn_norm", vec![DIM], Tipo::F32),
            ("ffn_gate", vec![DIM, FFN], Tipo::F16),
            ("ffn_up", vec![DIM, FFN], Tipo::F16),
            ("ffn_down", vec![FFN, DIM], Tipo::F16),
        ] {
            t.push((format!("blk.{i}.{nome}.weight"), forma, tipo));
        }
    }
    t.push(("output_norm.weight".into(), vec![DIM], Tipo::F32));
    t
}

/// O GGUF do modelo sintético.
pub fn gguf(semente: u64) -> Vec<u8> {
    let mut tokens = bytes_gpt2();
    let mut tipos = vec![1; tokens.len()];
    for (a, b) in JUNCOES {
        tokens.push(format!("{a}{b}"));
        tipos.push(1);
    }
    for c in CONTROLE {
        tokens.push((*c).into());
        tipos.push(3);
    }
    let lista = tensores(tokens.len() as u64);
    let (chaves, meta) = metadados(&tokens, &tipos);

    let mut s = Sorteio(semente);
    let dados = lista
        .iter()
        .map(|(_, forma, tipo)| pesos(&mut s, *tipo, forma.iter().product()))
        .collect();
    arquivo(chaves, &meta, &lista, dados)
}

/// Um GGUF v3 destes metadados e tensores, na ordem dada.
pub fn montar(
    metadados: &[(&str, Valor<'_>)],
    lista: &[(String, Vec<u64>, Tipo)],
    dados: Vec<Vec<u8>>,
) -> Vec<u8> {
    let mut meta = Vec::new();
    for (nome, valor) in metadados {
        chave(&mut meta, nome, valor);
    }
    arquivo(metadados.len() as u64, &meta, lista, dados)
}

fn arquivo(
    chaves: u64,
    meta: &[u8],
    lista: &[(String, Vec<u64>, Tipo)],
    partes: Vec<Vec<u8>>,
) -> Vec<u8> {
    let mut v = b"GGUF".to_vec();
    v.extend(3u32.to_le_bytes());
    v.extend((lista.len() as u64).to_le_bytes());
    v.extend(chaves.to_le_bytes());
    v.extend(meta);

    let mut dados = Vec::new();
    for ((nome, forma, tipo), parte) in lista.iter().zip(partes) {
        texto(&mut v, nome);
        v.extend(u32::try_from(forma.len()).unwrap_or(0).to_le_bytes());
        for d in forma {
            v.extend(d.to_le_bytes());
        }
        v.extend((*tipo as u32).to_le_bytes());
        dados.resize(dados.len().next_multiple_of(ALINHAMENTO), 0);
        v.extend((dados.len() as u64).to_le_bytes());
        dados.extend(parte);
    }
    v.resize(v.len().next_multiple_of(ALINHAMENTO), 0);
    v.extend(dados);
    v
}

/// Os tensores do codificador sintético; a camada 0 não tem `attn_norm`.
fn tensores_embed(vocab: u64) -> Vec<(String, Vec<u64>, Tipo)> {
    let mut t = vec![
        ("token_embd.weight".into(), vec![E_DIM, vocab], Tipo::Q8_0),
        ("token_embd_norm.weight".into(), vec![E_DIM], Tipo::F32),
    ];
    for i in 0..E_CAMADAS {
        for (nome, forma, tipo) in [
            ("attn_norm", vec![E_DIM], Tipo::F32),
            ("attn_qkv", vec![E_DIM, 3 * E_DIM], Tipo::Q8_0),
            ("attn_output", vec![E_DIM, E_DIM], Tipo::F16),
            ("ffn_norm", vec![E_DIM], Tipo::F32),
            ("ffn_up", vec![E_DIM, 2 * E_FFN], Tipo::F16),
            ("ffn_down", vec![E_FFN, E_DIM], Tipo::Q8_0),
        ] {
            if i > 0 || nome != "attn_norm" {
                t.push((format!("blk.{i}.{nome}.weight"), forma, tipo));
            }
        }
    }
    t.push(("output_norm.weight".into(), vec![E_DIM], Tipo::F32));
    t
}

/// O GGUF do codificador sintético: o mesmo tokenizador de bytes, com as
/// regras de separação do Granite Embedding.
pub fn gguf_embed(semente: u64) -> Vec<u8> {
    use Valor::{F32, Inteiros, Texto, Textos, U32};
    let mut tokens = bytes_gpt2();
    let mut tipos = vec![1; tokens.len()];
    for (a, b) in JUNCOES {
        tokens.push(format!("{a}{b}"));
        tipos.push(1);
    }
    for c in E_CONTROLE {
        tokens.push((*c).into());
        tipos.push(3);
    }
    let juncoes: Vec<String> = JUNCOES.iter().map(|(a, b)| format!("{a} {b}")).collect();
    let n = |x: u64| U32(u32::try_from(x).unwrap_or(0));
    let bos = tokens.len() as u64 - 2;
    let metadados = [
        ("general.architecture", Texto("modern-bert")),
        ("general.name", Texto("Optimus sintetico de embeddings")),
        ("general.license", Texto("apache-2.0")),
        ("modern-bert.block_count", n(E_CAMADAS)),
        ("modern-bert.context_length", U32(512)),
        ("modern-bert.embedding_length", n(E_DIM)),
        ("modern-bert.feed_forward_length", n(E_FFN)),
        ("modern-bert.attention.head_count", n(E_CABECAS)),
        ("modern-bert.attention.layer_norm_epsilon", F32(1e-5)),
        ("modern-bert.attention.sliding_window", U32(E_JANELA)),
        (
            "modern-bert.attention.sliding_window_pattern",
            U32(E_PADRAO),
        ),
        ("modern-bert.rope.freq_base", F32(10_000.0)),
        ("modern-bert.rope.freq_base_swa", F32(100.0)),
        ("modern-bert.hidden_activation", Texto("silu")),
        ("modern-bert.pooling_type", U32(2)),
        ("tokenizer.ggml.model", Texto("gpt2")),
        ("tokenizer.ggml.pre", Texto("granite-embed-multi-97m")),
        ("tokenizer.ggml.tokens", Textos(&tokens)),
        ("tokenizer.ggml.token_type", Inteiros(&tipos)),
        ("tokenizer.ggml.merges", Textos(&juncoes)),
        ("tokenizer.ggml.bos_token_id", n(bos)),
        ("tokenizer.ggml.eos_token_id", n(bos + 1)),
    ];
    let lista = tensores_embed(tokens.len() as u64);
    let mut s = Sorteio(semente);
    let dados = lista
        .iter()
        .map(|(_, forma, tipo)| pesos(&mut s, *tipo, forma.iter().product()))
        .collect();
    montar(&metadados, &lista, dados)
}
