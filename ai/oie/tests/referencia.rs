//! Aceite da T-824: os logits do decodificador contra os do `llama.cpp`, em
//! `testdata/` (como foram feitos está no `README.md` de lá).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use ogguf::Gguf;
use oie::{Cache, Decoder, Kernels, KvType, Level, Model, Serial, Workers};

#[path = "../../../xtask/src/sintetico.rs"]
#[allow(dead_code)]
mod sintetico;

/// Uma thread nova por trabalho, para conferir a divisão.
struct Threads(usize);

impl Workers for Threads {
    fn count(&self) -> usize {
        self.0
    }

    fn each<T: Send>(&self, jobs: &mut [T], f: impl Fn(&mut T) + Sync) {
        assert!(jobs.len() <= self.0);
        std::thread::scope(|s| {
            for job in jobs {
                s.spawn(|| f(job));
            }
        });
    }
}

/// Linhas de um arquivo de vetores que começam por `kind`, sem ele.
fn lines<'a>(file: &'a str, kind: &'a str) -> impl Iterator<Item = std::str::SplitWhitespace<'a>> {
    file.lines().filter_map(move |l| {
        let mut words = l.split_whitespace();
        (words.next() == Some(kind)).then_some(words)
    })
}

fn tokens(file: &str) -> Vec<u32> {
    let words = lines(file, "T").next().unwrap();
    words.map(|t| t.parse().unwrap()).collect()
}

/// Uma sessão vazia do dono `owner`.
fn cache(model: &Model, kind: KvType, context: usize, owner: u64) -> Cache<Vec<u8>> {
    let storage = vec![0; model.cache_bytes(kind, context).unwrap()];
    Cache::new(model, kind, context, owner, storage).unwrap()
}

/// Os logits de cada posição, com o cache em `kind`.
fn run(
    model: &Model,
    kind: KvType,
    kernels: Kernels,
    workers: impl Workers,
    tokens: &[u32],
) -> Vec<Vec<f32>> {
    let context = tokens.len();
    let mut cache = cache(model, kind, context, 1);
    let mut decoder = Decoder::new(model, kernels, workers, context);
    let mut next = |&t| decoder.predict(&mut cache, t).unwrap().to_vec();
    tokens.iter().map(&mut next).collect()
}

#[test]
fn sintetico_igual_ao_llama_cpp() {
    let file = sintetico::gguf(sintetico::SEMENTE);
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let vectors = include_str!("../testdata/sintetico.txt");
    let tokens = tokens(vectors);
    for level in Level::ALL {
        let Some(kernels) = Kernels::with(level) else {
            continue;
        };
        let got = run(&model, KvType::F16, kernels, Serial, &tokens);
        let mut worst = 0.0f32;
        for mut line in lines(vectors, "L") {
            let at: usize = line.next().unwrap().parse().unwrap();
            let want: Vec<f32> = line.map(|v| v.parse().unwrap()).collect();
            assert_eq!(got[at].len(), want.len());
            for (g, w) in got[at].iter().zip(&want) {
                worst = worst.max((g - w).abs());
            }
        }
        println!("{level:?}: maior diferença {worst:e}");
        assert!(worst < 5.0e-5, "{level:?}: {worst:e}");
    }
}

/// ADR 0084, item 2: num mesmo nível, o resultado é igual bit a bit com
/// qualquer número de threads.
#[test]
fn threads_nao_mudam_o_resultado() {
    let file = sintetico::gguf(sintetico::SEMENTE);
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let tokens = &tokens(include_str!("../testdata/sintetico.txt"))[..24];
    let bits =
        |rows: Vec<Vec<f32>>| -> Vec<u32> { rows.iter().flatten().map(|v| v.to_bits()).collect() };
    for kernels in Level::ALL.into_iter().filter_map(Kernels::with) {
        for kind in [KvType::F16, KvType::Q8] {
            let want = bits(run(&model, kind, kernels, Serial, tokens));
            for n in [2, 3, 4, 7] {
                let got = bits(run(&model, kind, kernels, Threads(n), tokens));
                assert_eq!(got, want, "{kind:?} {n}");
            }
        }
    }
}

/// Um `count` que muda depois da criação do decodificador, contra o contrato,
/// não deixa cabeças sem calcular.
#[test]
fn contagem_que_muda_nao_perde_cabecas() {
    struct Growing(AtomicUsize);
    impl Workers for Growing {
        fn count(&self) -> usize {
            self.0.fetch_add(1, Ordering::Relaxed)
        }
        fn each<T: Send>(&self, jobs: &mut [T], f: impl Fn(&mut T) + Sync) {
            Serial.each(jobs, f);
        }
    }
    let file = sintetico::gguf(sintetico::SEMENTE);
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let (k, tokens) = (Kernels::detect(), [5, 9, 77]);
    let got = run(&model, KvType::Q8, k, Growing(AtomicUsize::new(1)), &tokens);
    let want = run(&model, KvType::Q8, k, Serial, &tokens);
    assert!(got == want, "cabeças faltando");
}

/// O modelo de verdade fica fora do git (ADR 0088): rode com
/// `OIE_MODELOS=<pasta com os .gguf> cargo test --release -p oie`.
///
/// Com os pesos em `Q4_K` e `Q6_K` a ativação vai a 8 bits, e um valor que
/// arredonda para o outro lado muda os logits em décimos: o próprio
/// `llama.cpp` difere dele mesmo nisto ao trocar de kernel (veja o
/// `README.md` dos vetores). Por isso a conferência é pela média e pelo token
/// escolhido, onde a escolha não é um quase empate.
#[test]
fn granite_350m_igual_ao_llama_cpp() {
    let Some(dir) = std::env::var_os("OIE_MODELOS") else {
        return;
    };
    let file = std::fs::read(PathBuf::from(dir).join("granite-4.0-350m.gguf")).unwrap();
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let vectors = include_str!("../testdata/granite-4.0-350m.txt");
    let tokens = tokens(vectors);
    let got = run(&model, KvType::F16, Kernels::detect(), Threads(4), &tokens);
    let (mut sum, mut count) = (0.0, 0.0);
    for mut line in lines(vectors, "M") {
        let at: usize = line.next().unwrap().parse().unwrap();
        let top: Vec<(usize, f32)> = line
            .map(|pair| pair.split_once(':').unwrap())
            .map(|(id, v)| (id.parse().unwrap(), v.parse().unwrap()))
            .collect();
        for &(id, want) in &top {
            sum += (got[at][id] - want).abs();
            count += 1.0;
        }
        if top[0].1 - top[1].1 > 1.0 {
            let best = (0..model.vocab()).max_by(|&a, &b| got[at][a].total_cmp(&got[at][b]));
            assert_eq!(best, Some(top[0].0), "posição {at}");
        }
    }
    println!("diferença média {}", sum / count);
    assert!(sum / count < 0.5, "{}", sum / count);
}

/// Os logits do mesmo pedido com o cache em `F16` e em 8 bits.
fn f16_e_q8(model: &Model, tokens: &[u32]) -> [Vec<Vec<f32>>; 2] {
    let k = Kernels::detect();
    [KvType::F16, KvType::Q8].map(|kind| run(model, kind, k, Threads(4), tokens))
}

/// Os tokens de maior logit, do maior ao menor.
fn top(row: &[f32], n: usize) -> Vec<usize> {
    let mut ids: Vec<usize> = (0..row.len()).collect();
    ids.sort_by(|&a, &b| row[b].total_cmp(&row[a]));
    ids.truncate(n);
    ids
}

/// Aceite da T-825, no modelo sintético. Os logits ficam perto de 1; o
/// sintético tem cabeças de 16 valores, que o cache completa até 32.
#[test]
fn sintetico_cache_em_8_bits_perto_do_f16() {
    let file = sintetico::gguf(sintetico::SEMENTE);
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let tokens = tokens(include_str!("../testdata/sintetico.txt"));
    let [exact, q8] = f16_e_q8(&model, &tokens);
    let mut worst = 0.0f32;
    for (at, (e, q)) in exact.iter().zip(&q8).enumerate() {
        for (e, q) in e.iter().zip(q) {
            worst = worst.max((e - q).abs());
        }
        assert_eq!(top(e, 1), top(q, 1), "posição {at}");
    }
    println!("maior diferença {worst:e}");
    assert!(worst < 1.0e-3, "{worst}");
}

/// Aceite da T-825, no modelo de verdade (veja
/// `granite_350m_igual_ao_llama_cpp`): a média da diferença nos oito maiores
/// logits, e o token escolhido onde a escolha em `F16` não é quase empate. Os
/// limites estão explicados no `README.md` dos vetores.
#[test]
fn granite_350m_cache_em_8_bits_perto_do_f16() {
    let Some(dir) = std::env::var_os("OIE_MODELOS") else {
        return;
    };
    let file = std::fs::read(PathBuf::from(dir).join("granite-4.0-350m.gguf")).unwrap();
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let tokens = tokens(include_str!("../testdata/granite-4.0-350m.txt"));
    let [exact, q8] = f16_e_q8(&model, &tokens);
    let (mut sum, mut count, mut changed) = (0.0, 0.0, 0);
    for (at, (e, q)) in exact.iter().zip(&q8).enumerate() {
        let best = top(e, 8);
        for &id in &best {
            sum += (e[id] - q[id]).abs();
            count += 1.0;
        }
        if top(q, 1)[0] != best[0] {
            changed += 1;
            let margin = e[best[0]] - e[best[1]];
            assert!(margin < 1.5, "posição {at}: margem {margin}");
        }
    }
    println!(
        "diferença média {}, {changed} de {} tokens diferentes",
        sum / count,
        tokens.len()
    );
    assert!(sum / count < 0.6, "{}", sum / count);
}

/// O que veio do cache de prefixo dá o mesmo resultado, bit a bit, que
/// calculado de novo.
#[test]
fn prefixo_reaproveitado_nao_muda_o_resultado() {
    let file = sintetico::gguf(sintetico::SEMENTE);
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let tokens = tokens(include_str!("../testdata/sintetico.txt"));
    let prompt = &tokens[..40];
    let k = Kernels::detect();
    for kind in [KvType::F16, KvType::Q8] {
        let want = run(&model, kind, k, Serial, prompt);
        let mut decoder = Decoder::new(&model, k, Serial, 64);
        // O prefixo é os 30 primeiros tokens, num cache de outro tamanho.
        let mut prefix = cache(&model, kind, 32, 7);
        for &t in &prompt[..30] {
            decoder.push(&mut prefix, t).unwrap();
        }
        let mut session = cache(&model, kind, 64, 7);
        // O que a sessão tinha é apagado.
        decoder.push(&mut session, 1).unwrap();
        assert_eq!(session.resume(&prefix, prompt), 30);
        assert_eq!(session.len(), 30);
        for (at, &t) in prompt.iter().enumerate().skip(30) {
            let got = decoder.predict(&mut session, t).unwrap();
            assert_eq!(got, want[at], "{kind:?} posição {at}");
        }
        // A sessão também aproveita o que ela mesma calculou (T-827).
        assert_eq!(session.rewind(&prompt[..31]), 30);
        for (at, &t) in prompt.iter().enumerate().skip(30) {
            let got = decoder.predict(&mut session, t).unwrap();
            assert_eq!(got, want[at], "{kind:?} de novo, posição {at}");
        }
    }
}

/// Aceite da T-825: o prefixo de um cliente não serve a outro (ADR 0084,
/// item 9), nem a um cache guardado de outro jeito.
#[test]
fn prefixo_nao_passa_de_um_cliente_a_outro() {
    let file = sintetico::gguf(sintetico::SEMENTE);
    let model = Model::load(&Gguf::parse(&file).unwrap()).unwrap();
    let prompt = [5, 9, 77, 12, 3];
    let mut decoder = Decoder::new(&model, Kernels::detect(), Serial, 8);
    let mut prefix = cache(&model, KvType::Q8, 8, 7);
    for t in prompt {
        decoder.push(&mut prefix, t).unwrap();
    }
    for (kind, owner) in [(KvType::Q8, 8), (KvType::F16, 7)] {
        let mut session = cache(&model, kind, 8, owner);
        decoder.push(&mut session, 1).unwrap();
        assert_eq!(session.resume(&prefix, &prompt), 0, "{kind:?} {owner}");
        assert!(session.is_empty());
    }
    let mut session = cache(&model, KvType::Q8, 8, 7);
    // O último token é sempre calculado, para sair o logit dele.
    assert_eq!(session.resume(&prefix, &prompt), 4);
    // Só o começo igual é aproveitado.
    assert_eq!(session.resume(&prefix, &[5, 9, 1, 12, 3]), 2);
    assert_eq!(session.resume(&prefix, &[6, 9, 77]), 0);
    assert_eq!(session.resume(&prefix, &[]), 0);
    // Não passa do contexto da sessão.
    let mut short = cache(&model, KvType::Q8, 3, 7);
    assert_eq!(short.resume(&prefix, &prompt), 3);
}
