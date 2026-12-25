//! Aceite da T-824: os logits do decodificador contra os do `llama.cpp`, em
//! `testdata/` (como foram feitos está no `README.md` de lá).

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use ogguf::Gguf;
use oie::{Cache, Decoder, Kernels, Level, Model, Serial, Workers};

#[path = "../../../xtask/src/sintetico.rs"]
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

/// Os logits de cada posição.
fn run(model: &Model, kernels: Kernels, workers: impl Workers, tokens: &[u32]) -> Vec<Vec<f32>> {
    let context = tokens.len();
    let storage = vec![0; model.cache_bytes(context).unwrap()];
    let mut cache = Cache::new(model, context, storage).unwrap();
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
        let got = run(&model, kernels, Serial, &tokens);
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
        let want = bits(run(&model, kernels, Serial, tokens));
        for n in [2, 3, 4, 7] {
            assert_eq!(bits(run(&model, kernels, Threads(n), tokens)), want, "{n}");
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
    let got = run(&model, k, Growing(AtomicUsize::new(1)), &tokens);
    assert!(got == run(&model, k, Serial, &tokens), "cabeças faltando");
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
    let got = run(&model, Kernels::detect(), Threads(4), &tokens);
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
