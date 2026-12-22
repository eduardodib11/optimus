//! Testes do estado SIMD em usuário (ADR 0078, item 7): os XMM de cada
//! thread sobrevivem às trocas, não vazam para outra thread e
//! `simd_reset` os devolve ao estado inicial.

use alloc::vec::Vec;

use ostd::arch::cpu;
use ostd::arch::{simd_reset, xmm_read, xmm_write};

use super::{Ctx, Outcome};

/// Voltas de cada thread no teste de isolamento.
const ROUNDS: usize = 300;

/// Padrão de XMM0 a XMM15 que depende de `seed` e do registrador, sem
/// nenhum registrador zerado.
fn pattern(seed: u8) -> [[u8; 16]; 16] {
    let mut regs = [[0u8; 16]; 16];
    for (r, reg) in (0u8..).zip(regs.iter_mut()) {
        for (b, byte) in (0u8..).zip(reg.iter_mut()) {
            *byte = (seed ^ r.wrapping_mul(17) ^ b.wrapping_mul(29)) | 1;
        }
    }
    regs
}

/// Duas threads com padrões próprios e uma que nunca escreve nos XMM
/// alternam por `yield` e por preempção; cada uma confere os próprios
/// registradores a cada volta, e a limpa confere que eles seguem zerados.
pub fn isolados_entre_threads(_: &Ctx) -> Outcome {
    let mut hs = Vec::new();
    for seed in [0x5au8, 0xa5] {
        hs.push(ostd::thread::spawn(move || {
            let want = pattern(seed);
            xmm_write(&want);
            let mut got = [[0u8; 16]; 16];
            for _ in 0..ROUNDS {
                ostd::thread::yield_now();
                xmm_read(&mut got);
                if got != want {
                    return false;
                }
            }
            simd_reset();
            true
        }));
    }
    hs.push(ostd::thread::spawn(|| {
        let mut got = [[0xffu8; 16]; 16];
        for _ in 0..ROUNDS {
            xmm_read(&mut got);
            if got != [[0u8; 16]; 16] {
                return false;
            }
            ostd::thread::yield_now();
        }
        true
    }));
    for h in hs {
        if h.join() != Ok(true) {
            return Err("os XMM de uma thread mudaram ou vazaram para outra");
        }
    }
    Ok(())
}

/// `simd_reset` zera os XMM; com XINUSE de verdade (não no TCG), também
/// zera o bit do SSE, e ele continua zerado depois de uma troca.
pub fn reset_volta_ao_inicial(_: &Ctx) -> Outcome {
    // Esta thread nunca escreveu nos XMM: o bit do SSE ligado aqui quer
    // dizer que a CPU não rastreia o XINUSE (QEMU TCG).
    let tracked = cpu::xinuse().is_some_and(|x| x & 0b10 == 0);
    xmm_write(&pattern(0x3c));
    if tracked && cpu::xinuse().is_some_and(|x| x & 0b10 == 0) {
        return Err("XINUSE do SSE zerado com os XMM sujos");
    }
    simd_reset();
    let mut got = [[0xffu8; 16]; 16];
    xmm_read(&mut got);
    if got != [[0u8; 16]; 16] {
        return Err("simd_reset não zerou os XMM");
    }
    if tracked {
        if cpu::xinuse().is_some_and(|x| x & 0b10 != 0) {
            return Err("XINUSE do SSE ligado depois do simd_reset");
        }
        ostd::thread::yield_now();
        if cpu::xinuse().is_some_and(|x| x & 0b10 != 0) {
            return Err("XINUSE do SSE ligado depois de uma troca");
        }
    } else {
        ostd::debug::print_fmt(format_args!(
            "utest: simd: XINUSE não rastreado nesta CPU, só os XMM conferidos"
        ));
    }
    Ok(())
}
