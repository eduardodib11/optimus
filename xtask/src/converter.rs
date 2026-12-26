//! Conversão do Granite Embedding 97M (`ModernBERT`) dos arquivos da IBM para
//! GGUF (ADR 0088, item 1; T-828). A IBM não publica GGUF, então `cargo xtask
//! modelos` converte `model.safetensors`, `tokenizer.json` e `config.json` de
//! uma revisão fixa, já conferidos pelo SHA-256.
//!
//! Nomes e metadados são os do `llama.cpp` (arquitetura `modern-bert`). As
//! matrizes saem em `Q8_0` e as normalizações em `F32`.

use std::collections::HashMap;

use crate::Result;
use crate::sintetico::{self, Tipo, Valor};

/// Os três arquivos de origem.
pub struct Origem<'a> {
    pub pesos: &'a [u8],
    pub tokenizador: &'a [u8],
    pub config: &'a [u8],
}

/// Valor JSON.
#[derive(Debug, PartialEq)]
pub enum Json {
    Nulo,
    Bool(bool),
    Numero(f64),
    Texto(String),
    Lista(Vec<Json>),
    Objeto(Vec<(String, Json)>),
}

const PROFUNDIDADE: u32 = 32;

impl Json {
    pub fn ler(texto: &str) -> Result<Self> {
        let mut l = Leitor { texto, posicao: 0 };
        let v = l.valor(0)?;
        l.espacos();
        if l.posicao == texto.len() {
            Ok(v)
        } else {
            Err(l.erro("sobra depois do valor"))
        }
    }

    pub fn campo(&self, nome: &str) -> Result<&Json> {
        match self {
            Self::Objeto(o) => o.iter().find(|(k, _)| k == nome).map(|(_, v)| v),
            _ => None,
        }
        .ok_or_else(|| format!("JSON sem o campo {nome}"))
    }

    pub fn texto(&self) -> Result<&str> {
        match self {
            Self::Texto(s) => Ok(s),
            _ => Err("JSON: esperado um texto".into()),
        }
    }

    pub fn inteiro(&self) -> Result<u64> {
        match *self {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            Self::Numero(n) if n >= 0.0 && n.fract() == 0.0 && n < (1u64 << 53) as f64 => {
                Ok(n as u64)
            }
            _ => Err("JSON: esperado um inteiro".into()),
        }
    }

    pub fn real(&self) -> Result<f64> {
        match *self {
            Self::Numero(n) => Ok(n),
            _ => Err("JSON: esperado um número".into()),
        }
    }

    pub fn lista(&self) -> Result<&[Json]> {
        match self {
            Self::Lista(v) => Ok(v),
            _ => Err("JSON: esperada uma lista".into()),
        }
    }

    pub fn objeto(&self) -> Result<&[(String, Json)]> {
        match self {
            Self::Objeto(v) => Ok(v),
            _ => Err("JSON: esperado um objeto".into()),
        }
    }
}

struct Leitor<'a> {
    texto: &'a str,
    posicao: usize,
}

impl Leitor<'_> {
    fn erro(&self, motivo: &str) -> String {
        format!("JSON, byte {}: {motivo}", self.posicao)
    }

    fn byte(&self) -> Option<u8> {
        self.texto.as_bytes().get(self.posicao).copied()
    }

    fn espacos(&mut self) {
        while matches!(self.byte(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.posicao += 1;
        }
    }

    fn come(&mut self, b: u8) -> bool {
        self.espacos();
        let achou = self.byte() == Some(b);
        self.posicao += usize::from(achou);
        achou
    }

    fn valor(&mut self, nivel: u32) -> Result<Json> {
        if nivel > PROFUNDIDADE {
            return Err(self.erro("aninhado demais"));
        }
        self.espacos();
        match self.byte() {
            Some(b'{') => {
                self.posicao += 1;
                let mut o = Vec::new();
                while !self.come(b'}') {
                    if !o.is_empty() && !self.come(b',') {
                        return Err(self.erro("esperado , ou }"));
                    }
                    self.espacos();
                    let nome = self.cadeia()?;
                    if !self.come(b':') {
                        return Err(self.erro("esperado :"));
                    }
                    o.push((nome, self.valor(nivel + 1)?));
                }
                Ok(Json::Objeto(o))
            }
            Some(b'[') => {
                self.posicao += 1;
                let mut v = Vec::new();
                while !self.come(b']') {
                    if !v.is_empty() && !self.come(b',') {
                        return Err(self.erro("esperado , ou ]"));
                    }
                    v.push(self.valor(nivel + 1)?);
                }
                Ok(Json::Lista(v))
            }
            Some(b'"') => Ok(Json::Texto(self.cadeia()?)),
            _ => {
                let resto = &self.texto[self.posicao..];
                let fim = resto
                    .find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
                    .unwrap_or(resto.len());
                let palavra = &resto[..fim];
                let v = match palavra {
                    "null" => Json::Nulo,
                    "true" => Json::Bool(true),
                    "false" => Json::Bool(false),
                    _ => Json::Numero(palavra.parse().map_err(|_| self.erro("valor"))?),
                };
                self.posicao += fim;
                Ok(v)
            }
        }
    }

    fn hex4(&mut self) -> Result<u32> {
        let h = self.texto.get(self.posicao..self.posicao + 4);
        let v = h.and_then(|h| u32::from_str_radix(h, 16).ok());
        self.posicao += 4;
        v.ok_or_else(|| self.erro("escape \\u"))
    }

    fn cadeia(&mut self) -> Result<String> {
        if self.byte() != Some(b'"') {
            return Err(self.erro("esperado um texto"));
        }
        self.posicao += 1;
        let mut s = String::new();
        loop {
            let resto = &self.texto[self.posicao..];
            let fim = resto.find(['"', '\\']).ok_or_else(|| self.erro("aberto"))?;
            s.push_str(&resto[..fim]);
            self.posicao += fim + 1;
            if resto.as_bytes()[fim] == b'"' {
                return Ok(s);
            }
            let e = self.byte().ok_or_else(|| self.erro("escape"))?;
            self.posicao += 1;
            s.push(match e {
                b'"' | b'\\' | b'/' => char::from(e),
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    let mut c = self.hex4()?;
                    if (0xD800..0xDC00).contains(&c)
                        && self.texto[self.posicao..].starts_with("\\u")
                    {
                        self.posicao += 2;
                        let baixo = self.hex4()?.wrapping_sub(0xDC00);
                        if baixo >= 0x400 {
                            return Err(self.erro("par substituto"));
                        }
                        c = 0x10000 + ((c - 0xD800) << 10) + baixo;
                    }
                    char::from_u32(c).ok_or_else(|| self.erro("caractere"))?
                }
                _ => return Err(self.erro("escape")),
            });
        }
    }
}

/// Um tensor do `safetensors`: forma e bytes.
struct Tensor<'a> {
    tipo: String,
    forma: Vec<u64>,
    dados: &'a [u8],
}

fn safetensors(arquivo: &[u8]) -> Result<HashMap<String, Tensor<'_>>> {
    let curto = || "safetensors cortado".to_string();
    let (tam, resto) = arquivo.split_first_chunk::<8>().ok_or_else(curto)?;
    let tam = usize::try_from(u64::from_le_bytes(*tam)).map_err(|e| e.to_string())?;
    let (cab, dados) = resto.split_at_checked(tam).ok_or_else(curto)?;
    let cab = std::str::from_utf8(cab).map_err(|e| e.to_string())?;
    let mut out = HashMap::new();
    for (nome, info) in Json::ler(cab)?.objeto()? {
        if nome == "__metadata__" {
            continue;
        }
        let forma = info.campo("shape")?.lista()?;
        let forma = forma
            .iter()
            .map(Json::inteiro)
            .collect::<Result<Vec<_>>>()?;
        let [de, ate] = info.campo("data_offsets")?.lista()? else {
            return Err(format!("{nome}: data_offsets"));
        };
        let posicao = |v: &Json| usize::try_from(v.inteiro()?).map_err(|e| e.to_string());
        let dados = dados.get(posicao(de)?..posicao(ate)?).ok_or_else(curto)?;
        let tensor = Tensor {
            tipo: info.campo("dtype")?.texto()?.to_string(),
            forma,
            dados,
        };
        out.insert(nome.clone(), tensor);
    }
    Ok(out)
}

/// Uma linha em `Q8_0`: por bloco de 32, a escala (`max/127` em meia
/// precisão) e os 32 inteiros, como o `llama.cpp`.
pub fn quantiza_q80(linha: &[f32], out: &mut Vec<u8>) {
    for bloco in linha.chunks_exact(32) {
        let maior = bloco.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let escala = sintetico::meia_arredondada(maior / 127.0);
        let real = sintetico::inteira(escala);
        let inverso = if real > 0.0 { 1.0 / real } else { 0.0 };
        out.extend(escala.to_le_bytes());
        #[allow(clippy::cast_possible_truncation)]
        out.extend(
            bloco
                .iter()
                .map(|x| (x * inverso).round().clamp(-127.0, 127.0) as i8)
                .map(|q| q.to_le_bytes()[0]),
        );
    }
}

/// `BF16` para `f32`: os 16 bits de cima.
fn bf16(dados: &[u8]) -> impl Iterator<Item = f32> {
    dados
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[a, b]| f32::from_le_bytes([0, 0, *a, *b]))
}

/// O nome no `safetensors` de cada tensor do GGUF, na ordem do arquivo.
pub fn tensores(camadas: u64) -> Vec<(String, String)> {
    let par = |a: &str, b: &str| (a.to_string(), b.to_string());
    let mut t = vec![
        par("token_embd.weight", "embeddings.tok_embeddings.weight"),
        par("token_embd_norm.weight", "embeddings.norm.weight"),
    ];
    for i in 0..camadas {
        for (gguf, origem) in [
            // A camada 0 do ModernBERT não tem normalização antes da atenção.
            ("attn_norm", "attn_norm"),
            ("attn_qkv", "attn.Wqkv"),
            ("attn_output", "attn.Wo"),
            ("ffn_norm", "mlp_norm"),
            ("ffn_up", "mlp.Wi"),
            ("ffn_down", "mlp.Wo"),
        ] {
            if i > 0 || gguf != "attn_norm" {
                t.push((
                    format!("blk.{i}.{gguf}.weight"),
                    format!("layers.{i}.{origem}.weight"),
                ));
            }
        }
    }
    t.push(par("output_norm.weight", "final_norm.weight"));
    t
}

/// Tokens em ordem de id e o tipo de cada um: comum (1), de controle (3) ou
/// definido pelo usuário (4).
fn vocabulario(tok: &Json) -> Result<(Vec<String>, Vec<i32>, Vec<String>)> {
    let modelo = tok.campo("model")?;
    if modelo.campo("type")?.texto()? != "BPE"
        || modelo.campo("ignore_merges")? != &Json::Bool(true)
    {
        return Err("tokenizer.json: esperado um BPE com ignore_merges".into());
    }
    let mut itens: Vec<(u64, &str, i32)> = Vec::new();
    for (token, id) in modelo.campo("vocab")?.objeto()? {
        itens.push((id.inteiro()?, token, 1));
    }
    for t in tok.campo("added_tokens")?.lista()? {
        let tipo = if t.campo("special")? == &Json::Bool(true) {
            3
        } else {
            4
        };
        itens.push((
            t.campo("id")?.inteiro()?,
            t.campo("content")?.texto()?,
            tipo,
        ));
    }
    itens.sort_unstable_by_key(|i| i.0);
    if itens.iter().zip(0..).any(|(i, n)| i.0 != n) {
        return Err("tokenizer.json: ids com buracos ou repetidos".into());
    }
    let juncoes = modelo.campo("merges")?.lista()?;
    let juncoes = juncoes
        .iter()
        .map(|m| match m {
            Json::Texto(s) => Ok(s.clone()),
            _ => match m.lista()? {
                [a, b] => Ok(format!("{} {}", a.texto()?, b.texto()?)),
                _ => Err("tokenizer.json: merge".into()),
            },
        })
        .collect::<Result<Vec<_>>>()?;
    let tokens = itens.iter().map(|i| i.1.to_string()).collect();
    Ok((tokens, itens.iter().map(|i| i.2).collect(), juncoes))
}

fn id_de(tokens: &[String], nome: &str) -> Result<u32> {
    let i = tokens.iter().position(|t| t == nome);
    i.and_then(|i| u32::try_from(i).ok())
        .ok_or_else(|| format!("tokenizer.json sem {nome}"))
}

/// O índice que o `oie` usa sem montar nada (`otoken::Tokenizer::unpack`).
fn indice_do_tokenizador(tokens: &[String], tipos: &[i32], juncoes: &[String]) -> Result<Vec<u8>> {
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let merges: Vec<&str> = juncoes.iter().map(String::as_str).collect();
    let tokenizer = otoken::Tokenizer::new(&otoken::Vocab {
        model: "gpt2",
        pre: "granite-embed-multi-97m",
        tokens: &tokens,
        token_types: tipos,
        merges: &merges,
    })
    .map_err(|e| format!("tokenizer.json: {e:?}"))?;
    Ok(tokenizer.pack())
}

/// Os tensores no GGUF: os de duas dimensões em `Q8_0`, os de uma em `F32`.
#[allow(clippy::type_complexity)]
fn converte_tensores(
    lista: &[(String, String)],
    pesos: &HashMap<String, Tensor<'_>>,
) -> Result<(Vec<(String, Vec<u64>, Tipo)>, Vec<Vec<u8>>)> {
    let mut formas = Vec::new();
    let mut dados = Vec::new();
    for (nome, fonte) in lista {
        let t = pesos
            .get(fonte)
            .ok_or_else(|| format!("falta o tensor {fonte}"))?;
        if t.tipo != "BF16" || !(1..=2).contains(&t.forma.len()) {
            return Err(format!("{fonte}: esperado BF16 de uma ou duas dimensões"));
        }
        let elementos: u64 = t.forma.iter().product();
        if t.dados.len() as u64 != 2 * elementos {
            return Err(format!("{fonte}: tamanho diferente da forma"));
        }
        // O GGUF escreve as dimensões da mais interna para fora.
        let forma: Vec<u64> = t.forma.iter().rev().copied().collect();
        let mut bytes = Vec::new();
        let tipo = if let [colunas, _] = forma[..] {
            if !colunas.is_multiple_of(32) {
                return Err(format!("{fonte}: linha que não fecha blocos Q8_0"));
            }
            let linha = usize::try_from(colunas).map_err(|e| e.to_string())?;
            for linha in t.dados.chunks_exact(2 * linha) {
                quantiza_q80(&bf16(linha).collect::<Vec<_>>(), &mut bytes);
            }
            Tipo::Q8_0
        } else {
            bytes.extend(bf16(t.dados).flat_map(f32::to_le_bytes));
            Tipo::F32
        };
        formas.push((nome.clone(), forma, tipo));
        dados.push(bytes);
    }
    Ok((formas, dados))
}

/// O GGUF do modelo de `origem`.
pub fn modern_bert(origem: &Origem<'_>) -> Result<Vec<u8>> {
    let texto = |b| std::str::from_utf8(b).map_err(|e: std::str::Utf8Error| e.to_string());
    let config = Json::ler(texto(origem.config)?)?;
    let n = |nome: &str| -> Result<u32> {
        u32::try_from(config.campo(nome)?.inteiro()?).map_err(|e| e.to_string())
    };
    #[allow(clippy::cast_possible_truncation)]
    let r = |nome: &str| -> Result<f32> { Ok(config.campo(nome)?.real()? as f32) };
    if config.campo("model_type")?.texto()? != "modernbert"
        || config.campo("hidden_activation")?.texto()? != "silu"
    {
        return Err("config.json: esperado um ModernBERT com SiLU".into());
    }
    let tok = Json::ler(texto(origem.tokenizador)?)?;
    let (tokens, tipos, juncoes) = vocabulario(&tok)?;
    let vocab = n("vocab_size")?;
    if tokens.len() != vocab as usize {
        return Err("tokenizer.json e config.json discordam do vocabulário".into());
    }
    let indice = indice_do_tokenizador(&tokens, &tipos, &juncoes)?;
    let camadas = n("num_hidden_layers")?;
    let pesos = safetensors(origem.pesos)?;
    let lista = tensores(camadas.into());
    if pesos.len() != lista.len() {
        return Err("model.safetensors tem tensores a mais ou a menos".into());
    }

    let metadados = [
        ("general.architecture", Valor::Texto("modern-bert")),
        ("general.name", Valor::Texto("Granite Embedding 97M R2")),
        ("general.license", Valor::Texto("apache-2.0")),
        ("modern-bert.block_count", Valor::U32(camadas)),
        (
            "modern-bert.context_length",
            Valor::U32(n("max_position_embeddings")?),
        ),
        (
            "modern-bert.embedding_length",
            Valor::U32(n("hidden_size")?),
        ),
        (
            "modern-bert.feed_forward_length",
            Valor::U32(n("intermediate_size")?),
        ),
        (
            "modern-bert.attention.head_count",
            Valor::U32(n("num_attention_heads")?),
        ),
        (
            "modern-bert.attention.layer_norm_epsilon",
            Valor::F32(r("norm_eps")?),
        ),
        (
            "modern-bert.attention.sliding_window",
            Valor::U32(n("local_attention")?),
        ),
        (
            "modern-bert.attention.sliding_window_pattern",
            Valor::U32(n("global_attn_every_n_layers")?),
        ),
        (
            "modern-bert.rope.freq_base",
            Valor::F32(r("global_rope_theta")?),
        ),
        (
            "modern-bert.rope.freq_base_swa",
            Valor::F32(r("local_rope_theta")?),
        ),
        ("modern-bert.hidden_activation", Valor::Texto("silu")),
        // CLS, o `1_Pooling/config.json` do modelo.
        ("modern-bert.pooling_type", Valor::U32(2)),
        ("tokenizer.ggml.model", Valor::Texto("gpt2")),
        (
            "tokenizer.ggml.pre",
            Valor::Texto("granite-embed-multi-97m"),
        ),
        // No lugar de `tokens`, `token_type` e `merges`: o `oie` lê o índice
        // direto do arquivo, sem montar o vocabulário no heap dele.
        ("optimus.tokenizer.index", Valor::Bytes(&indice)),
        (
            "tokenizer.ggml.bos_token_id",
            Valor::U32(id_de(&tokens, "<|startoftext|>")?),
        ),
        (
            "tokenizer.ggml.eos_token_id",
            Valor::U32(id_de(&tokens, "<|return|>")?),
        ),
    ];

    let (formas, dados) = converte_tensores(&lista, &pesos)?;
    Ok(sintetico::montar(&metadados, &formas, dados))
}
