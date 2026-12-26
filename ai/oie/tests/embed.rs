//! Aceite da T-828: a ordem dos resultados do codificador, com o Granite
//! Embedding convertido, é a do modelo oficial da IBM num conjunto de frases
//! em pt-BR (`testdata/granite-embedding-97m.txt`; como foi feito está no
//! `README.md` de lá).

use std::path::PathBuf;

use ogguf::Gguf;
use oie::{EMBED_SCALE, EmbedModel, Embedder, Kernels, Level};

#[path = "comum/mod.rs"]
mod comum;

use comum::Threads;

/// Pares cuja diferença na referência é menor que isto podem trocar de lugar:
/// o erro dos 8 bits no cosseno fica em torno de 0,007.
const EMPATE: f32 = 0.01;

fn lines<'a>(file: &'a str, kind: &'a str) -> impl Iterator<Item = &'a str> {
    file.lines()
        .filter_map(move |l| l.strip_prefix(kind)?.strip_prefix(' '))
}

/// Os ids de cada linha `T`; o texto, em JSON, vem depois deles.
fn phrases(file: &str) -> Vec<Vec<u32>> {
    lines(file, "T")
        .map(|l| {
            let ids = l.split_once('"').unwrap().0;
            ids.split_whitespace().map(|t| t.parse().unwrap()).collect()
        })
        .collect()
}

fn cosine(a: &[i8], b: &[i8]) -> f32 {
    let dot: i32 = a
        .iter()
        .zip(b)
        .map(|(&a, &b)| i32::from(a) * i32::from(b))
        .sum();
    #[allow(clippy::cast_precision_loss)]
    let dot = dot as f32;
    dot / (EMBED_SCALE * EMBED_SCALE)
}

#[test]
fn granite_embedding_ordena_como_a_referencia() {
    let Some(dir) = std::env::var_os("OIE_MODELOS") else {
        return;
    };
    let file = std::fs::read(PathBuf::from(dir).join("granite-embedding-97m.gguf")).unwrap();
    let gguf = Gguf::parse(&file).unwrap();
    let model = EmbedModel::load(&gguf).unwrap();
    let vectors = include_str!("../testdata/granite-embedding-97m.txt");
    let phrases = phrases(vectors);
    let counts: Vec<usize> = lines(vectors, "N")
        .next()
        .unwrap()
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect();
    let (queries, docs) = (counts[0], counts[1]);
    let mut embedder = Embedder::new(&model, Kernels::detect(), Threads(4));
    let start = std::time::Instant::now();
    let got: Vec<Vec<i8>> = phrases[..queries + docs]
        .iter()
        .map(|ids| {
            let mut out = vec![0; model.width()];
            embedder.embed(ids, &mut out).unwrap();
            out
        })
        .collect();
    println!("{} frases em {:?}", got.len(), start.elapsed());
    let (mut worst, mut swapped) = (0.0f32, 0);
    for line in lines(vectors, "Q") {
        let mut words = line.split_whitespace();
        let q: usize = words.next().unwrap().parse().unwrap();
        let want: Vec<(usize, f32)> = words
            .map(|p| p.split_once(':').unwrap())
            .map(|(d, v)| (d.parse().unwrap(), v.parse().unwrap()))
            .collect();
        let sim: Vec<f32> = (0..docs)
            .map(|d| cosine(&got[q], &got[queries + d]))
            .collect();
        for (i, &(a, va)) in want.iter().enumerate() {
            worst = worst.max((sim[a] - va).abs());
            for &(b, vb) in &want[i + 1..] {
                if va - vb > EMPATE {
                    assert!(
                        sim[a] > sim[b],
                        "consulta {q}: {a} ({va}) antes de {b} ({vb})"
                    );
                } else if sim[a] < sim[b] {
                    swapped += 1;
                }
            }
        }
        let best = (0..docs)
            .max_by(|&a, &b| sim[a].total_cmp(&sim[b]))
            .unwrap();
        if want[0].1 - want[1].1 > EMPATE {
            assert_eq!(best, want[0].0, "consulta {q}");
        }
    }
    println!("maior erro no cosseno {worst}, {swapped} empates trocados");
    assert!(worst < 0.02, "{worst}");
}

/// Toda variação de nível e de número de threads dá o mesmo vetor, byte a
/// byte entre as threads e quase isso entre os níveis.
#[test]
fn sintetico_igual_em_toda_divisao_e_perto_da_referencia() {
    let file = comum::sintetico::gguf_embed(comum::sintetico::SEMENTE);
    let gguf = Gguf::parse(&file).unwrap();
    let model = EmbedModel::load(&gguf).unwrap();
    let vectors = include_str!("../testdata/sintetico-embed.txt");
    let mut checked = 0;
    for (ids, want) in phrases(vectors).iter().zip(lines(vectors, "V")) {
        let want: Vec<f32> = want
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let mut first = None;
        for kernels in Level::ALL.into_iter().filter_map(Kernels::with) {
            for threads in [1, 3, 4] {
                let mut out = vec![0; model.width()];
                let mut embedder = Embedder::new(&model, kernels, Threads(threads));
                embedder.embed(ids, &mut out).unwrap();
                for (got, want) in out.iter().zip(&want) {
                    let got = f32::from(*got) / EMBED_SCALE;
                    assert!((got - want).abs() < 2.0 / EMBED_SCALE, "{got} e {want}");
                }
                let same = first.get_or_insert_with(|| out.clone());
                let worst = same.iter().zip(&out).map(|(a, b)| (a - b).abs()).max();
                assert!(worst <= Some(1), "{kernels:?} {threads}");
            }
        }
        checked += 1;
    }
    assert!(checked >= 3);
}

#[test]
fn recusa_o_que_nao_cabe() {
    let file = comum::sintetico::gguf_embed(comum::sintetico::SEMENTE);
    let gguf = Gguf::parse(&file).unwrap();
    let model = EmbedModel::load(&gguf).unwrap();
    let mut embedder = Embedder::new(&model, Kernels::detect(), Threads(1));
    let mut out = vec![0; model.width()];
    assert!(embedder.embed(&[], &mut out).is_err());
    assert!(embedder.embed(&[u32::MAX], &mut out).is_err());
    let long = vec![1; oie::EMBED_TOKENS + 1];
    assert!(embedder.embed(&long, &mut out).is_err());
    assert!(embedder.embed(&long[1..], &mut out).is_ok());
    assert!(embedder.embed(&[1], &mut out[1..]).is_err());
    // O decodificador não lê o codificador, nem o contrário.
    assert!(oie::Model::load(&gguf).is_err());
    let decoder = comum::sintetico::gguf(comum::sintetico::SEMENTE);
    assert!(EmbedModel::load(&Gguf::parse(&decoder).unwrap()).is_err());
}
