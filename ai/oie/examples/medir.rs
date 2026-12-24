//! Mede os kernels no host: `cargo run --release -p oie --example medir`.
//!
//! Para cada nível e formato, os bytes de peso lidos por segundo com a matriz
//! no cache (o teto do cálculo) e com uma que não cabe nele, com 1 e com 4
//! threads (o teto da memória). O resultado de um token por segundo sai do
//! segundo: cada token lê o modelo inteiro.

use std::time::Instant;

use oie::quant::{K_LEN, Q4_K_BYTES, Q5_K_BYTES, Q6_K_BYTES, Q8_0_BYTES, Q8_0_LEN, Q8K, Q80};
use oie::{Kernels, Level};

/// Valores por linha: a largura do modelo de 3B arredondada.
const WIDTH: usize = 2048;
/// Bytes da matriz que cabe no cache L2 e da que não cabe em nenhum.
const SMALL: usize = 128 << 10;
const LARGE: usize = 512 << 20;

/// GB/s de `mul` sobre `bytes` bytes de linhas de `row` bytes.
fn measure(
    threads: usize,
    bytes: usize,
    row: usize,
    mul: impl Fn(&[u8], &mut [f32]) + Sync,
) -> f64 {
    let lines = bytes / row / threads * threads;
    let weights = vec![0x11u8; lines * row];
    let mut out = vec![0.0f32; lines];
    // Cerca de 2 GiB por medida.
    let rounds = ((2usize << 30) / weights.len()).max(3);
    let per = lines / threads;
    let start = Instant::now();
    std::thread::scope(|s| {
        for (w, o) in weights.chunks(per * row).zip(out.chunks_mut(per)) {
            let mul = &mul;
            s.spawn(move || (0..rounds).for_each(|_| mul(std::hint::black_box(w), o)));
        }
    });
    #[allow(clippy::cast_precision_loss, reason = "só para mostrar")]
    let total = (weights.len() * rounds) as f64;
    total / start.elapsed().as_secs_f64() / 1.0e9
}

fn main() {
    #[allow(clippy::cast_precision_loss, reason = "valores pequenos")]
    let x: Vec<f32> = (0..WIDTH).map(|i| (i % 97) as f32 / 48.0 - 1.0).collect();
    println!("| Nível | Formato | cache, 1 thread | memória, 1 thread | memória, 4 threads |");
    println!("|---|---|---|---|---|");
    for k in [Level::Sse2, Level::Avx2]
        .into_iter()
        .filter_map(Kernels::with)
    {
        let mut qk = vec![Q8K::ZERO; WIDTH / K_LEN];
        let mut q80 = vec![Q80::ZERO; WIDTH / Q8_0_LEN];
        k.quantize_k(&x, &mut qk).expect("tamanhos certos");
        k.quantize_80(&x, &mut q80).expect("tamanhos certos");
        let line = |name: &str, row: usize, mul: &(dyn Fn(&[u8], &mut [f32]) + Sync)| {
            let gbs = [(1, SMALL), (1, LARGE), (4, LARGE)].map(|(t, b)| measure(t, b, row, mul));
            println!(
                "| {:?} | {name} | {:.1} GB/s | {:.1} GB/s | {:.1} GB/s |",
                k.level(),
                gbs[0],
                gbs[1],
                gbs[2]
            );
        };
        line("Q4_K", qk.len() * Q4_K_BYTES, &|w, o| {
            k.mul_q4k(w, &qk, o).expect("tamanhos");
        });
        line("Q5_K", qk.len() * Q5_K_BYTES, &|w, o| {
            k.mul_q5k(w, &qk, o).expect("tamanhos");
        });
        line("Q6_K", qk.len() * Q6_K_BYTES, &|w, o| {
            k.mul_q6k(w, &qk, o).expect("tamanhos");
        });
        line("Q8_0", q80.len() * Q8_0_BYTES, &|w, o| {
            k.mul_q80(w, &q80, o).expect("tamanhos");
        });
        line("F16", WIDTH * 2, &|w, o| {
            k.mul_f16(w, &x, o).expect("tamanhos");
        });
    }
}
