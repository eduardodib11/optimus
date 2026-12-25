//! Kernels do `oie` na imagem (T-823; ADR 0084, itens 1 a 3): cada nível dá
//! o resultado do escalar, `simd_reset` limpa também o AVX e os YMM de uma
//! thread sobrevivem à troca no meio de um bloco.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::AtomicU64;

use oie::quant::{K_LEN, Q4_K_BYTES, Q5_K_BYTES, Q6_K_BYTES, Q8_0_BYTES, Q8_0_LEN, Q8K, Q80};
use oie::{Avx2, Kernels, Level, probe};
use ostd::arch::{cpu, simd_reset};

use super::{Ctx, Outcome};

/// Valores da ativação de teste: dois blocos `K`.
const LEN: usize = 2 * K_LEN;
/// Linhas de cada matriz de teste.
const ROWS: usize = 3;
/// Componentes SSE e AVX do XINUSE.
const SSE_AVX: u64 = 0b110;

/// Bytes ao acaso, sempre os mesmos.
fn bytes(n: usize) -> Vec<u8> {
    let mut s = 0x5eed_u64;
    let next = || {
        s = s
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        s.to_be_bytes()[0]
    };
    core::iter::repeat_with(next).take(n).collect()
}

/// Linhas de blocos ao acaso com escalas pequenas (`F16` 0,0123): `halves`
/// delas a partir do byte `at` de cada bloco.
fn rows(blocks: usize, size: usize, at: usize, halves: usize) -> Vec<u8> {
    let mut out = bytes(ROWS * blocks * size);
    for block in out.chunks_exact_mut(size) {
        for half in block[at..at + 2 * halves].chunks_exact_mut(2) {
            half.copy_from_slice(&0x224c_u16.to_le_bytes());
        }
    }
    out
}

/// O que cada nível calcula: os produtos quantizados, que têm de sair iguais
/// ao escalar bit a bit, e os de ponto flutuante, com tolerância.
fn run(k: Kernels, x: &[f32]) -> Result<(Vec<u32>, Vec<f32>), oie::ShapeError> {
    let (mut qk, mut q80) = (
        vec![Q8K::ZERO; LEN / K_LEN],
        vec![Q80::ZERO; LEN / Q8_0_LEN],
    );
    k.quantize_k(x, &mut qk)?;
    k.quantize_80(x, &mut q80)?;
    let mut out = [[0.0f32; ROWS]; 4];
    k.mul_q4k(&rows(qk.len(), Q4_K_BYTES, 0, 2), &qk, &mut out[0])?;
    k.mul_q5k(&rows(qk.len(), Q5_K_BYTES, 0, 2), &qk, &mut out[1])?;
    k.mul_q80(&rows(q80.len(), Q8_0_BYTES, 0, 1), &q80, &mut out[2])?;
    k.mul_q6k(&rows(qk.len(), Q6_K_BYTES, 208, 1), &qk, &mut out[3])?;
    let exact = out.as_flattened().iter().map(|v| v.to_bits()).collect();
    // Um tamanho com resto, e em `F16` na volta.
    let x = &x[..77];
    let mut half = vec![0u8; 2 * x.len()];
    oie::store_f16(x, &mut half)?;
    let mut y = x.to_vec();
    k.axpy_f16(&mut y, 0.5, &half)?;
    k.mul_assign(&mut y, x)?;
    k.silu(&mut y);
    k.rms_norm(&mut y, 1.0e-5);
    let mut dot = [0.0];
    k.mul_f16(&half, x, &mut dot)?;
    y.push(dot[0]);
    let mut p = x.to_vec();
    k.softmax(&mut p);
    y.extend(p);
    Ok((exact, y))
}

/// Cada nível desta CPU contra o escalar, que aqui faz `f32` por software; e
/// o SSE e o AVX de volta ao estado inicial depois do `simd_reset`.
pub fn kernels_na_imagem(_: &Ctx) -> Outcome {
    let x: Vec<f32> = bytes(LEN)
        .iter()
        .map(|&b| f32::from(b.cast_signed()) / 64.0)
        .collect();
    let scalar = Kernels::with(Level::Scalar).ok_or("sem nível escalar")?;
    let want = run(scalar, &x).map_err(|_| "o escalar recusou os tamanhos")?;
    for level in [Level::Sse2, Level::Avx2] {
        let Some(k) = Kernels::with(level) else {
            continue;
        };
        let got = run(k, &x).map_err(|_| "o nível recusou os tamanhos")?;
        if got.0 != want.0 {
            return Err("produto quantizado diferente do escalar");
        }
        let near = |(g, w): (&f32, &f32)| (g - w).abs() <= 4.0e-6 * w.abs().max(1.0e-3);
        if got.1.len() != want.1.len() || !got.1.iter().zip(&want.1).all(near) {
            return Err("ponto flutuante fora da tolerância");
        }
    }
    let dirty = cpu::xinuse();
    simd_reset();
    let clean = cpu::xinuse();
    ostd::debug::print_fmt(format_args!(
        "utest: oie: nível {:?}, XINUSE {:x?}",
        Kernels::detect().level(),
        [dirty, clean].map(|v| v.unwrap_or(u64::MAX))
    ));
    // O TCG diz sempre tudo em uso: só vale onde o SSE voltou a zero.
    match clean {
        Some(x) if x & 0b10 == 0 && x & SSE_AVX != 0 => Err("AVX em uso depois do simd_reset"),
        _ => Ok(()),
    }
}

/// Voltas de cada thread com o padrão nos YMM. Com uma CPU, cada volta
/// custa uma fatia de tempo.
const ROUNDS: u64 = 40;
/// Leituras do contador da outra thread antes de desistir de uma volta.
const SPINS: u64 = 1 << 30;

/// Duas threads seguram padrões próprios em YMM0 a YMM15 e só andam juntas,
/// sem sair do bloco `asm!`: com uma CPU, a troca por preempção acontece com
/// os YMM cheios. Uma terceira, que nunca escreve neles, confere que nada
/// vaza.
pub fn ymm_isolados_entre_threads(_: &Ctx) -> Outcome {
    static AT: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    let Some(avx2) = Avx2::detect() else {
        ostd::debug::print_fmt(format_args!("utest: oie: CPU sem AVX2, YMM não conferidos"));
        return Ok(());
    };
    let mut hs = Vec::new();
    for me in [0, 1] {
        hs.push(ostd::thread::spawn(move || {
            let seed = if me == 0 { 0x5a } else { 0xa5 };
            let mut n = 0u8;
            let want: probe::Regs = [[0; 32]; 16].map(|r: [u8; 32]| {
                r.map(|_| {
                    n = n.wrapping_mul(5).wrapping_add(29);
                    seed ^ n | 1
                })
            });
            let mut got = want;
            let done = probe::hold(avx2, &mut got, &AT[me], &AT[1 - me], ROUNDS, SPINS);
            simd_reset();
            done && got == want
        }));
    }
    hs.push(ostd::thread::spawn(move || {
        for _ in 0..4 * ROUNDS {
            let mut got = [[0xff; 32]; 16];
            probe::read(avx2, &mut got);
            if got != [[0; 32]; 16] {
                return false;
            }
            ostd::thread::yield_now();
        }
        true
    }));
    for h in hs {
        if h.join() != Ok(true) {
            return Err("os YMM de uma thread mudaram ou vazaram para outra");
        }
    }
    Ok(())
}
