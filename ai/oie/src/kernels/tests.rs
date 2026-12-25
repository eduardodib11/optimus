//! Cada nível contra o escalar, e o escalar contra os formatos do GGUF.

use super::*;
use crate::quant::{dequantize_q4k, dequantize_q5k, dequantize_q6k, dequantize_q80};

/// Gerador congruente, o mesmo do roteiro que tirou os resumos abaixo.
pub(crate) struct Lcg(pub(crate) u64);

impl Lcg {
    fn byte(&mut self) -> u8 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0.to_be_bytes()[0]
    }

    /// Valor entre -1 e 1, com 15 bits.
    pub(crate) fn unit(&mut self) -> f32 {
        let v = u16::from_le_bytes([self.byte(), self.byte()]) >> 1;
        f32::from(v) / 16384.0 - 1.0
    }

    pub(crate) fn vec(&mut self, n: usize) -> Vec<f32> {
        (0..n).map(|_| self.unit()).collect()
    }
}

/// `blocks` blocos de bytes ao acaso, com os `F16` do começo trocados pelas
/// escalas 0,0123 e 0,0456 vezes 1, 2 e 3.
fn weights(seed: u64, blocks: usize, bytes: usize, halves: usize) -> Vec<u8> {
    weights_at(seed, blocks, bytes, 0, halves)
}

/// Como [`weights`], em `Q6_K`, que tem um `F16` só, no fim do bloco.
fn weights_q6k(seed: u64, blocks: usize) -> Vec<u8> {
    weights_at(seed, blocks, Q6_K_BYTES, Q6_K_BYTES - 2, 1)
}

pub(crate) fn weights_at(
    seed: u64,
    blocks: usize,
    bytes: usize,
    at: usize,
    halves: usize,
) -> Vec<u8> {
    const HALVES: [[u16; 2]; 3] = [[0x224c, 0x29d6], [0x264c, 0x2dd6], [0x28b9, 0x3061]];
    let mut rng = Lcg(seed);
    let mut out: Vec<u8> = (0..blocks * bytes).map(|_| rng.byte()).collect();
    for (k, block) in out.chunks_exact_mut(bytes).enumerate() {
        for (h, v) in HALVES[k % 3][..halves].iter().enumerate() {
            block[at + 2 * h..at + 2 * h + 2].copy_from_slice(&v.to_le_bytes());
        }
    }
    out
}

fn fnv(values: &[f32]) -> u64 {
    values
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
}

/// Os resumos são do pacote `gguf` 0.19.0 do llama.cpp
/// (`gguf.quants.dequantize`) sobre os mesmos bytes.
#[test]
fn formatos_iguais_aos_do_gguf() {
    let mut out = [0.0; 768];
    dequantize_q4k(&weights(7, 3, Q4_K_BYTES, 2), &mut out).unwrap();
    assert_eq!(fnv(&out), 0xa214_2c37_12e0_94ec);
    dequantize_q5k(&weights(7, 3, Q5_K_BYTES, 2), &mut out).unwrap();
    assert_eq!(fnv(&out), 0xf15e_18dc_b135_48f5);
    dequantize_q6k(&weights_q6k(7, 3), &mut out).unwrap();
    assert_eq!(fnv(&out), 0xc368_9bd7_8b1e_2294);
    let out = &mut out[..96];
    dequantize_q80(&weights(7, 3, Q8_0_BYTES, 1), out).unwrap();
    assert_eq!(fnv(out), 0x2f64_9216_f852_d615);
    assert_eq!(dequantize_q80(&[0; 34], &mut [0.0; 31]), Err(ShapeError));
    assert_eq!(dequantize_q4k(&[0; 143], &mut []), Err(ShapeError));
}

/// Os níveis desta CPU; o de AVX2 falta em máquinas antigas.
pub(crate) fn levels() -> impl Iterator<Item = Kernels> {
    Level::ALL.into_iter().filter_map(Kernels::with)
}

pub(crate) fn scalar() -> Kernels {
    Kernels::with(Level::Scalar).unwrap()
}

#[test]
fn nivel_detectado_e_o_maior_da_cpu() {
    let best = levels().last().unwrap().level();
    assert_eq!(Kernels::detect().level(), best);
    let host = std::is_x86_feature_detected!("avx2")
        && std::is_x86_feature_detected!("fma")
        && std::is_x86_feature_detected!("f16c");
    assert_eq!(best == Level::Avx2, host);
    for k in levels() {
        assert_eq!(Kernels::with(k.level()).unwrap().level(), k.level());
    }
}

fn quantized_k(x: &[f32]) -> Vec<Q8K> {
    let mut q = vec![Q8K::ZERO; x.len() / K_LEN];
    scalar().quantize_k(x, &mut q).unwrap();
    q
}

fn quantized_80(x: &[f32]) -> Vec<Q80> {
    let mut q = vec![Q80::ZERO; x.len() / Q8_0_LEN];
    scalar().quantize_80(x, &mut q).unwrap();
    q
}

/// O produto escalar tem de ser o dos pesos desfeitos pela ativação, a
/// menos do erro de quantizar a ativação: até meio passo por valor.
#[test]
#[allow(clippy::cast_precision_loss, reason = "tamanhos pequenos")]
fn produto_de_referencia_e_o_dos_valores() {
    let x = Lcg(11).vec(768);
    let near = |got: f32, w: &[f32], d: f32| {
        let exact: f64 = w.iter().zip(&x).map(|(a, b)| f64::from(a * b)).sum();
        let bound: f64 = w.iter().map(|w| f64::from(w.abs() * d) * 0.501).sum();
        let err = (f64::from(got) - exact).abs();
        assert!(err <= bound, "{got} contra {exact}, erro {err} > {bound}");
        // A cota é a do pior caso; o erro típico cresce com a raiz.
        assert!(
            err <= bound * 4.0 / (w.len() as f64).sqrt(),
            "{err} {bound}"
        );
    };
    let (mut w, mut out) = ([0.0; 768], [0.0]);
    let q = quantized_k(&x);
    let rows = weights(3, 3, Q4_K_BYTES, 2);
    dequantize_q4k(&rows, &mut w).unwrap();
    scalar().mul_q4k(&rows, &q, &mut out).unwrap();
    near(out[0], &w, 1.0 / 127.0);
    let rows = weights(3, 3, Q5_K_BYTES, 2);
    dequantize_q5k(&rows, &mut w).unwrap();
    scalar().mul_q5k(&rows, &q, &mut out).unwrap();
    near(out[0], &w, 1.0 / 127.0);
    let rows = weights_q6k(3, 3);
    dequantize_q6k(&rows, &mut w).unwrap();
    scalar().mul_q6k(&rows, &q, &mut out).unwrap();
    near(out[0], &w, 1.0 / 127.0);
    let rows = weights(3, 24, Q8_0_BYTES, 1);
    dequantize_q80(&rows, &mut w).unwrap();
    scalar()
        .mul_q80(&rows, &quantized_80(&x), &mut out)
        .unwrap();
    near(out[0], &w, 1.0 / 127.0);
}

/// Igual bit a bit ao escalar, com pesos e ativação ao acaso e nos extremos,
/// e com os bytes dos pesos desalinhados.
#[test]
fn produtos_quantizados_iguais_ao_escalar() {
    let bits = |v: &[f32]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
    let mut rng = Lcg(5);
    let extremes: Vec<f32> = (0..1024)
        .map(|i| if (i / 7) % 2 == 0 { 1.0 } else { -1.0 })
        .collect();
    for x in [rng.vec(1024), extremes, vec![1.0; 1024], vec![0.0; 1024]] {
        let (qk, q80) = (quantized_k(&x), quantized_80(&x));
        for fill in [None, Some(0x00), Some(0x80), Some(0xff)] {
            let rows = |blocks: usize, bytes: usize, halves: usize| {
                let mut w = weights(9, blocks, bytes, halves);
                for b in w.chunks_exact_mut(bytes) {
                    if let Some(v) = fill {
                        b[2 * halves..].fill(v);
                    }
                }
                // Um byte a mais no começo tira o alinhamento.
                w.insert(0, 0);
                w
            };
            let (q4, q5) = (rows(4 * 5, Q4_K_BYTES, 2), rows(4 * 5, Q5_K_BYTES, 2));
            let q8 = rows(32 * 5, Q8_0_BYTES, 1);
            let mut q6 = weights_q6k(9, 4 * 5);
            for b in q6.chunks_exact_mut(Q6_K_BYTES) {
                if let Some(v) = fill {
                    // As escalas (192 a 207) ficam ao acaso ou em -128, a
                    // de maior módulo.
                    b[..192].fill(v);
                    if v != 0x80 {
                        b[192..208].fill(0x80);
                    }
                }
            }
            q6.insert(0, 0);
            let run = |k: Kernels| {
                let mut out = [[0.0; 5]; 4];
                k.mul_q4k(&q4[1..], &qk, &mut out[0]).unwrap();
                k.mul_q5k(&q5[1..], &qk, &mut out[1]).unwrap();
                k.mul_q80(&q8[1..], &q80, &mut out[2]).unwrap();
                k.mul_q6k(&q6[1..], &qk, &mut out[3]).unwrap();
                bits(out.as_flattened())
            };
            let want = run(scalar());
            for k in levels() {
                assert_eq!(run(k), want, "{:?}, bytes {fill:x?}", k.level());
            }
        }
    }
}

/// Todo `F16` nas escalas dos blocos, com subnormais, infinito e NaN.
#[test]
fn toda_escala_f16_igual_ao_escalar() {
    let x = Lcg(5).vec(256);
    let (qk, q80) = (quantized_k(&x), quantized_80(&x[..32]));
    let mut q4 = weights(1, 1, Q4_K_BYTES, 2);
    let mut q8 = weights(1, 1, Q8_0_BYTES, 1);
    let mut q6 = weights_q6k(1, 1);
    for h in 0..=u16::MAX {
        for at in [0, 2] {
            q4[at..at + 2].copy_from_slice(&h.rotate_left(u32::from(at == 2)).to_le_bytes());
        }
        q8[..2].copy_from_slice(&h.to_le_bytes());
        q6[208..].copy_from_slice(&h.to_le_bytes());
        let run = |k: Kernels| {
            let mut out = [0.0; 3];
            k.mul_q4k(&q4, &qk, &mut out[..1]).unwrap();
            k.mul_q80(&q8, &q80, &mut out[1..2]).unwrap();
            k.mul_q6k(&q6, &qk, &mut out[2..]).unwrap();
            // O sinal e a carga de um NaN dependem da ordem dos operandos.
            out.map(|v| if v.is_nan() { u32::MAX } else { v.to_bits() })
        };
        let want = run(scalar());
        for k in levels() {
            assert_eq!(run(k), want, "{h:#x} {:?}", k.level());
        }
    }
}

#[test]
fn quantizacao_igual_ao_escalar() {
    let mut rng = Lcg(21);
    let mut cases = vec![
        vec![0.0; 256],
        vec![1.0e-35; 256],
        vec![-f32::MAX; 256],
        // Metades exatas: arredondam ao par.
        (0..256u16).map(|i| f32::from(i) / 2.0 - 0.5).collect(),
    ];
    for scale in [1.0e-20, 1.0, 3.0e30] {
        cases.push(rng.vec(256).iter().map(|v| v * scale).collect());
    }
    for x in &cases {
        let (want_k, want_80) = (quantized_k(x), quantized_80(x));
        for k in levels() {
            let (mut qk, mut q80) = ([Q8K::ZERO], [Q80::ZERO; 8]);
            k.quantize_k(x, &mut qk).unwrap();
            k.quantize_80(x, &mut q80).unwrap();
            assert_eq!(qk[..], want_k, "{:?}", k.level());
            assert_eq!(q80[..], want_80, "{:?}", k.level());
        }
    }
    // Conferida contra a definição: meio passo de erro no máximo.
    let q = &quantized_k(&cases[5])[0];
    for (x, &q_i) in cases[5].iter().zip(&q.q) {
        assert!((x - q.d * f32::from(q_i)).abs() <= q.d * 0.5001);
    }
    let sums: i16 = q.sums.iter().sum();
    assert_eq!(sums, q.q.iter().map(|&q| i16::from(q)).sum::<i16>());
}

/// A sonda do teste de isolamento devolve o padrão que recebeu, e desiste
/// quando a outra thread não anda.
#[test]
fn sonda_segura_o_padrao() {
    use core::sync::atomic::AtomicU64;
    let Some(avx2) = arch::Avx2::detect() else {
        return;
    };
    let (a, b) = (AtomicU64::new(0), AtomicU64::new(0));
    std::thread::scope(|s| {
        for (seed, mine, other) in [(1u8, &a, &b), (2, &b, &a)] {
            s.spawn(move || {
                let mut regs = [[seed; 32]; 16];
                assert!(arch::probe::hold(
                    avx2,
                    &mut regs,
                    mine,
                    other,
                    100,
                    1 << 32
                ));
                assert_eq!(regs, [[seed; 32]; 16]);
            });
        }
    });
    let (mut regs, still) = ([[3; 32]; 16], AtomicU64::new(0));
    assert!(!arch::probe::hold(avx2, &mut regs, &a, &still, 2, 1000));
    assert_eq!(regs, [[3; 32]; 16]);
}

/// O produto por `Q8_0` conta com isto para o par caber em 16 bits.
#[test]
fn quantizacao_nunca_passa_de_127() {
    let x: [f32; 32] = core::array::from_fn(|i| if i % 2 == 0 { -2.0 } else { 2.0 });
    let want: [i8; 32] = core::array::from_fn(|i| if i % 2 == 0 { -127 } else { 127 });
    let mut q = [[0i8; 32]; 3];
    scalar::quantize(&x, 127.0, &mut q[0]);
    arch::sse2::quantize(&x, 127.0, &mut q[1]);
    if let Some(a) = arch::Avx2::detect() {
        arch::avx2::quantize(a, &x, 127.0, &mut q[2]);
    } else {
        q[2] = want;
    }
    assert_eq!(q, [want; 3]);
}

#[test]
fn quantizacao_mostra_infinito_e_nan() {
    for bad in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let mut x = [0.5; 256];
        x[200] = bad;
        for k in levels() {
            let mut q = [Q8K::ZERO];
            k.quantize_k(&x, &mut q).unwrap();
            assert!(q[0].d.is_nan() && q[0].q == [0; 256]);
        }
    }
}

/// ADR 0084, item 2: o mesmo resultado, bit a bit, com 1 a 5 threads.
#[test]
fn divisao_por_linhas_nao_muda_o_resultado() {
    const ROWS: usize = 13;
    let x = quantized_k(&Lcg(31).vec(512));
    let rows = weights(33, ROWS * 2, Q4_K_BYTES, 2);
    for k in levels() {
        let mut whole = [0.0; ROWS];
        k.mul_q4k(&rows, &x, &mut whole).unwrap();
        for threads in 1..=5 {
            let per = ROWS.div_ceil(threads);
            let mut split = [0.0; ROWS];
            std::thread::scope(|s| {
                let chunks = rows.chunks(per * 2 * Q4_K_BYTES);
                for (rows, out) in chunks.zip(split.chunks_mut(per)) {
                    let x = &x;
                    s.spawn(move || k.mul_q4k(rows, x, out).unwrap());
                }
            });
            assert_eq!(split.map(f32::to_bits), whole.map(f32::to_bits));
        }
    }
}

#[test]
fn tamanhos_que_nao_combinam_sao_recusados() {
    let k = Kernels::detect();
    let (x, x80, mut out) = ([Q8K::ZERO; 2], [Q80::ZERO; 2], [0.0; 3]);
    assert!(k.mul_q4k(&[0; 144 * 6], &x, &mut out).is_ok());
    assert_eq!(k.mul_q4k(&[0; 144 * 6 - 1], &x, &mut out), Err(ShapeError));
    assert_eq!(k.mul_q5k(&[0; 144 * 6], &x, &mut out), Err(ShapeError));
    assert_eq!(k.mul_q80(&[0; 34 * 7], &x80, &mut out), Err(ShapeError));
    assert!(k.mul_q6k(&[0; 210 * 6], &x, &mut out).is_ok());
    assert_eq!(k.mul_q6k(&[0; 144 * 6], &x, &mut out), Err(ShapeError));
    assert_eq!(k.mul_q4k(&[], &[], &mut out), Err(ShapeError));
    assert_eq!(k.quantize_k(&[0.0; 255], &mut [Q8K::ZERO]), Err(ShapeError));
    assert_eq!(k.quantize_80(&[0.0; 33], &mut [Q80::ZERO]), Err(ShapeError));
}
