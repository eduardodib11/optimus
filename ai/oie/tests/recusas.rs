//! O que o carregamento e o decodificador recusam. Os arquivos são o modelo
//! sintético com uma chave ou um nome trocado.

use ogguf::Gguf;
use oie::{Cache, DecodeError, Decoder, Kernels, KvType, Model, ModelError, Serial};

#[path = "../../../xtask/src/sintetico.rs"]
#[allow(dead_code)]
mod sintetico;

fn file() -> Vec<u8> {
    sintetico::gguf(sintetico::SEMENTE)
}

/// Onde está o que vem depois de `name`, que aparece uma vez só.
fn after(file: &[u8], name: &str) -> usize {
    // O tamanho à frente do texto distingue `x` de `x_y`.
    let text = [&(name.len() as u64).to_le_bytes()[..], name.as_bytes()].concat();
    let at = file.windows(text.len()).position(|w| w == text).unwrap();
    at + text.len()
}

/// Troca o valor de quatro bytes de uma chave.
fn with(key: &str, value: [u8; 4]) -> Vec<u8> {
    let mut file = file();
    let at = after(&file, key) + 4;
    file[at..at + 4].copy_from_slice(&value);
    file
}

/// Troca a última letra antes de `.weight` ou do fim de um nome.
fn renamed(mut file: Vec<u8>, name: &str) -> Vec<u8> {
    let at = after(&file, name) - 1 - if name.ends_with(".weight") { 7 } else { 0 };
    file[at] = b'!';
    file
}

/// Acrescenta uma chave, e outra só para o tamanho fechar em 32 bytes e os
/// tensores continuarem alinhados.
fn added(mut file: Vec<u8>, key: &str, value: &[u8]) -> Vec<u8> {
    let text = |s: &str| [&(s.len() as u64).to_le_bytes()[..], s.as_bytes()].concat();
    let mut new = [text(key), value.to_vec(), text("x"), vec![8, 0, 0, 0]].concat();
    let padding = 32 - (new.len() + 8) % 32;
    new.extend(text(&"x".repeat(padding)));
    let count = u64::from_le_bytes(file[16..24].try_into().unwrap());
    file[16..24].copy_from_slice(&(count + 2).to_le_bytes());
    file.splice(24..24, new);
    file
}

/// `i32` numa lista.
fn list(values: &[i32]) -> Vec<u8> {
    let mut out = [9u32.to_le_bytes(), 5u32.to_le_bytes()].concat();
    out.extend((values.len() as u64).to_le_bytes());
    out.extend(values.iter().flat_map(|v| v.to_le_bytes()));
    out
}

fn error(file: &[u8]) -> ModelError {
    Model::load(&Gguf::parse(file).unwrap()).unwrap_err()
}

#[test]
fn parametros_que_o_oie_nao_calcula() {
    for (key, value) in [
        ("granite.block_count", 0),
        ("granite.context_length", 0),
        ("granite.attention.head_count_kv", 3),
        ("granite.attention.head_count_kv", 0),
        ("granite.attention.head_count", 6),
        ("granite.rope.dimension_count", 8),
    ] {
        let got = error(&with(key, u32::to_le_bytes(value)));
        assert!(
            matches!(got, ModelError::Parameter(k) if key.starts_with(k)),
            "{key}: {got}"
        );
    }
    for (key, value) in [
        ("granite.logit_scale", 0.0),
        ("granite.logit_scale", f32::NAN),
        ("granite.residual_scale", -1.0),
        ("granite.embedding_scale", f32::INFINITY),
        ("granite.attention.layer_norm_rms_epsilon", 0.0),
        ("granite.rope.freq_base", 0.5),
    ] {
        assert_eq!(
            error(&with(key, value.to_le_bytes())),
            ModelError::Parameter(key)
        );
    }
    for key in ["granite.embedding_length", "granite.logit_scale"] {
        assert_eq!(error(&renamed(file(), key)), ModelError::Parameter(key));
    }
    // Uma chave de posições que o `oie` não conhece mudaria a conta calada.
    let scaled = renamed(file(), "granite.rope.freq_base");
    assert_eq!(error(&scaled), ModelError::Parameter("granite.rope."));
    let one = [4u32.to_le_bytes(), 1u32.to_le_bytes()].concat();
    let experts = added(file(), "granite.expert_count", &one);
    assert_eq!(
        error(&experts),
        ModelError::Parameter("granite.expert_count")
    );
}

#[test]
fn tensores_que_nao_sao_os_do_modelo() {
    let tensor = |file: Vec<u8>, name: &str| {
        assert_eq!(error(&file), ModelError::Tensor(name.into()));
    };
    let key = "granite.block_count";
    // Uma camada a mais do que os parâmetros dizem, e uma a menos.
    tensor(with(key, u32::to_le_bytes(1)), "blk.1.attn_k.weight");
    tensor(with(key, u32::to_le_bytes(3)), "blk.2.attn_norm.weight");
    // Forma de outra quantidade de cabeças.
    let key = "granite.attention.head_count_kv";
    tensor(with(key, u32::to_le_bytes(1)), "blk.0.attn_k.weight");
    // Um vetor `F32` no lugar de uma matriz de uma linha: o produto o
    // recusaria a cada token. Os dois nomes têm o mesmo tamanho.
    let mut swapped = with("granite.feed_forward_length", u32::to_le_bytes(1));
    let (gate, norm) = ("blk.0.ffn_gate.weight", "blk.1.ffn_norm.weight");
    let places = [gate, norm].map(|name| after(&swapped, name));
    for (end, name) in places.into_iter().zip([norm, gate]) {
        swapped[end - name.len()..end].copy_from_slice(name.as_bytes());
    }
    tensor(swapped, gate);
    for name in [
        "token_embd.weight",
        "output_norm.weight",
        "blk.1.ffn_up.weight",
    ] {
        tensor(renamed(file(), name), name);
    }
}

#[test]
fn cabecas_em_lista_por_camada() {
    let key = "granite.attention.head_count_kv";
    let with = |values: &[i32]| added(renamed(file(), key), key, &list(values));
    assert!(Model::load(&Gguf::parse(&with(&[2, 2])).unwrap()).is_ok());
    for values in [&[2, 1][..], &[2], &[2, 2, 2], &[], &[-2, -2]] {
        assert_eq!(error(&with(values)), ModelError::Parameter(key));
    }
}

#[test]
fn pedidos_fora_do_vocabulario_do_contexto_e_do_cache() {
    let file = file();
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let kernels = Kernels::detect();
    let size = |kind| model.cache_bytes(kind, 4).unwrap();
    // 2 camadas, K e V, 2 cabeças, 4 posições: 16 valores em F16, ou um bloco
    // Q8_0 de 34 bytes.
    assert_eq!(size(KvType::F16), 2 * 2 * 2 * 16 * 2 * 4);
    assert_eq!(size(KvType::Q8), 2 * 2 * 2 * 34 * 4);
    let bytes = size(KvType::F16);
    assert_eq!(model.cache_bytes(KvType::Q8, 0), None);
    assert_eq!(model.cache_bytes(KvType::Q8, model.context() + 1), None);
    let new = |len: usize| Cache::new(&model, KvType::F16, 4, 0, vec![0; len]);
    assert_eq!(new(bytes - 1).unwrap_err(), DecodeError::Cache);

    let mut cache = new(bytes).unwrap();
    let mut decoder = Decoder::new(&model, kernels, Serial, 4);
    let vocab = u32::try_from(model.vocab()).unwrap();
    assert_eq!(decoder.push(&mut cache, vocab), Err(DecodeError::Token));
    assert!(cache.is_empty());
    for token in 0..4 {
        decoder.push(&mut cache, token).unwrap();
    }
    assert_eq!(decoder.push(&mut cache, 0), Err(DecodeError::Full));
    assert_eq!((cache.len(), cache.context()), (4, 4));

    let mut small = Decoder::new(&model, kernels, Serial, 3);
    let mut cache = new(bytes).unwrap();
    assert_eq!(small.push(&mut cache, 0), Err(DecodeError::Cache));
}

/// Duas sessões intercaladas no mesmo decodificador dão o que cada uma daria
/// sozinha.
#[test]
fn sessoes_nao_se_misturam() {
    let file = file();
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let mut decoder = Decoder::new(&model, Kernels::detect(), Serial, 8);
    let new = || {
        let storage = vec![0xff; model.cache_bytes(KvType::Q8, 8).unwrap()];
        Cache::new(&model, KvType::Q8, 8, 0, storage).unwrap()
    };
    let texts = [[5u32, 9, 77, 3, 200], [8, 8, 41, 250, 0]];
    let alone = texts.map(|text| {
        let mut cache = new();
        text.map(|t| decoder.predict(&mut cache, t).unwrap().to_vec())
    });
    let mut caches = [new(), new()];
    for i in 0..5 {
        for (s, cache) in caches.iter_mut().enumerate() {
            let got = decoder.predict(cache, texts[s][i]).unwrap();
            assert_eq!(got, alone[s][i], "sessão {s}, token {i}");
        }
    }
}
