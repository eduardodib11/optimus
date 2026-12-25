//! Nível SSE2: qualquer CPU x86-64. Veja as invariantes em [`super`].

pub mod float;

use core::arch::asm;

use crate::quant::{Q4_K_BYTES, Q5_K_BYTES, Q6_K_BYTES, Q8_0_BYTES, Q8_0_LEN, Q8K, Q80};

/// Constantes dos blocos, em linhas de 16 bytes (o deslocamento está ao
/// lado).
#[repr(C, align(16))]
struct Table([[u32; 4]; 8]);

static TABLE: Table = Table([
    [0x0f0f_0f0f; 4], // 0: metade baixa de cada byte
    [0x0000_7fff; 4], // 16: F16 sem o sinal
    [0x7780_0000; 4], // 32: 2^112
    [0x0000_7bff; 4], // 48: maior F16 finito
    [0x7f80_0000; 4], // 64: expoente de infinito e NaN
    [0x0101_0101; 4], // 80: um bit por byte
    [0xff81_ff81; 4], // 96: -127 em 16 bits
    [0x3030_3030; 4], // 112: bits 4 e 5 de cada byte
]);

/// Os `F16` nas palavras de 32 bits de `xmm12` viram `f32`: a mantissa e o
/// expoente vão para o lugar e uma multiplicação por `2^112` corrige o
/// expoente, também dos subnormais. Destrói `xmm0` e `xmm1`.
macro_rules! f16_to_f32 {
    () => {
        concat!(
            "movdqa xmm0, [{t} + 16]\n",
            "pand xmm0, xmm12\n",
            "pxor xmm12, xmm0\n",
            "pslld xmm12, 16\n",
            "movdqa xmm1, xmm0\n",
            "pslld xmm0, 13\n",
            "mulps xmm0, [{t} + 32]\n",
            "pcmpgtd xmm1, [{t} + 48]\n",
            "pand xmm1, [{t} + 64]\n",
            "por xmm12, xmm0\n",
            "por xmm12, xmm1\n",
        )
    };
}

/// Soma em `xmm9` os 16 pesos sem sinal de `$w`, vezes a escala em `xmm8`,
/// vezes os 16 valores da ativação em `$x`. Destrói `$w` e `xmm4` a `xmm7`.
/// Peso vezes escala vai no máximo a 63 * 128 (`Q6_K`) e cabe em 16 bits.
macro_rules! madd16 {
    ($w:literal, $x:literal) => {
        concat!(
            "movdqa xmm4, ",
            $w,
            "\n",
            "punpcklbw ",
            $w,
            ", xmm14\n",
            "punpckhbw xmm4, xmm14\n",
            "pmullw ",
            $w,
            ", xmm8\n",
            "pmullw xmm4, xmm8\n",
            "movdqu xmm5, ",
            $x,
            "\n",
            "pxor xmm6, xmm6\n",
            "pcmpgtb xmm6, xmm5\n",
            "movdqa xmm7, xmm5\n",
            "punpcklbw xmm5, xmm6\n",
            "punpckhbw xmm7, xmm6\n",
            "pmaddwd ",
            $w,
            ", xmm5\n",
            "pmaddwd xmm4, xmm7\n",
            "paddd xmm9, ",
            $w,
            "\n",
            "paddd xmm9, xmm4\n",
        )
    };
}

/// Próxima escala de `xmm11` nas oito palavras de `xmm8`.
macro_rules! next_scale {
    () => {
        "pshuflw xmm8, xmm11, 0\npunpcklqdq xmm8, xmm8\npsrldq xmm11, 2"
    };
}

/// Linha `K` pela ativação. `$qs` é onde começam os quatro bits baixos;
/// `$init` prepara os bits altos do bloco e `$high` os junta aos pesos de
/// `xmm0` a `xmm3`.
macro_rules! dot_k {
    ($(#[$doc:meta])* $name:ident, $bytes:expr, $qs:literal, $init:expr, $high:expr) => {
        $(#[$doc])*
        #[must_use]
        pub fn $name(row: &[u8], x: &[Q8K]) -> f32 {
            let n = (row.len() / $bytes).min(x.len());
            let mut acc = 0.0f32;
            if n == 0 {
                return acc;
            }
            // SAFETY: SSE2 existe em toda CPU x86-64. O bloco dá `n` voltas
            // e cada uma lê um bloco de pesos (`$bytes` bytes de `row`) e um
            // `Q8K` de `x` (292 bytes, `repr(C)`), e `n` cabe nos dois; lê
            // também `TABLE`, alinhada a 16. Só grava `acc`. Os
            // registradores que escreve vão declarados.
            unsafe {
                asm!(
                    "pxor xmm15, xmm15",
                    "pxor xmm14, xmm14",
                    "2:",
                    // xmm12 = [d, dmin].
                    "movd xmm12, dword ptr [{w}]",
                    "punpcklwd xmm12, xmm14",
                    f16_to_f32!(),
                    unpack_scales!(),
                    "movq xmm11, rax",
                    "punpcklbw xmm11, xmm14",
                    // Cada mínimo repetido multiplica as duas somas de 16
                    // valores da parte dele; total em edx.
                    "movq xmm0, rcx",
                    "punpcklbw xmm0, xmm0",
                    "movdqa xmm1, xmm0",
                    "punpcklbw xmm0, xmm14",
                    "punpckhbw xmm1, xmm14",
                    "movdqu xmm2, [{x} + 260]",
                    "movdqu xmm3, [{x} + 276]",
                    "pmaddwd xmm0, xmm2",
                    "pmaddwd xmm1, xmm3",
                    "paddd xmm0, xmm1",
                    "pshufd xmm1, xmm0, 0xee",
                    "paddd xmm0, xmm1",
                    "pshufd xmm1, xmm0, 0x55",
                    "paddd xmm0, xmm1",
                    "movd edx, xmm0",
                    "pxor xmm9, xmm9",
                    $init,
                    concat!("add {w}, ", $qs),
                    "add {x}, 4",
                    "mov ecx, 4",
                    // 64 valores por volta: as metades baixas de 32 bytes
                    // são uma parte, as altas a seguinte.
                    "3:",
                    "movdqu xmm0, [{w}]",
                    "movdqu xmm1, [{w} + 16]",
                    "prefetcht0 [{w} + 2048]",
                    "movdqa xmm2, xmm0",
                    "movdqa xmm3, xmm1",
                    "psrlw xmm2, 4",
                    "psrlw xmm3, 4",
                    "pand xmm0, [{t}]",
                    "pand xmm1, [{t}]",
                    "pand xmm2, [{t}]",
                    "pand xmm3, [{t}]",
                    $high,
                    next_scale!(),
                    madd16!("xmm0", "[{x}]"),
                    madd16!("xmm1", "[{x} + 16]"),
                    next_scale!(),
                    madd16!("xmm2", "[{x} + 32]"),
                    madd16!("xmm3", "[{x} + 48]"),
                    "add {w}, 32",
                    "add {x}, 64",
                    "dec ecx",
                    "jnz 3b",
                    // acc += (d * soma - dmin * minimos) * x.d
                    "pshufd xmm1, xmm9, 0xee",
                    "paddd xmm9, xmm1",
                    "pshufd xmm1, xmm9, 0x55",
                    "paddd xmm9, xmm1",
                    "movd xmm1, edx",
                    "punpckldq xmm9, xmm1",
                    "cvtdq2ps xmm0, xmm9",
                    "mulps xmm0, xmm12",
                    "pshufd xmm1, xmm0, 0x55",
                    "subss xmm0, xmm1",
                    "mulss xmm0, dword ptr [{x} - 260]",
                    "addss xmm15, xmm0",
                    "add {x}, 32",
                    "dec {n}",
                    "jnz 2b",
                    "movss dword ptr [{acc}], xmm15",
                    w = inout(reg) row.as_ptr() => _,
                    x = inout(reg) x.as_ptr() => _,
                    n = inout(reg) n => _,
                    t = in(reg) &raw const TABLE,
                    acc = in(reg) &raw mut acc,
                    out("rax") _, out("rcx") _, out("rdx") _,
                    out("r8") _, out("r9") _, out("r10") _,
                    out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                    out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                    out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                    out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
                    options(nostack),
                );
            }
            acc
        }
    };
}

dot_k!(
    /// Produto de uma linha `Q4_K` pela ativação.
    dot_q4k,
    Q4_K_BYTES,
    "16",
    "",
    ""
);

/// O bit seguinte de cada byte de `$bits` vira o quinto bit de `$w`.
macro_rules! fifth_bit {
    ($w:literal, $bits:literal) => {
        concat!(
            "movdqa xmm4, ",
            $bits,
            "\n",
            "psrlw ",
            $bits,
            ", 1\n",
            "pand xmm4, [{t} + 80]\n",
            "psllw xmm4, 4\n",
            "por ",
            $w,
            ", xmm4\n",
        )
    };
}

dot_k!(
    /// Produto de uma linha `Q5_K` pela ativação.
    dot_q5k,
    Q5_K_BYTES,
    "48",
    "movdqu xmm10, [{w} + 16]\nmovdqu xmm13, [{w} + 32]",
    concat!(
        fifth_bit!("xmm0", "xmm10"),
        fifth_bit!("xmm1", "xmm13"),
        fifth_bit!("xmm2", "xmm10"),
        fifth_bit!("xmm3", "xmm13"),
    )
);

/// Soma em `xmm9` os 16 produtos dos pesos de `$w` pela ativação de `$x`.
macro_rules! madd16_signed {
    ($w:literal, $x:literal) => {
        concat!(
            "movdqu xmm0, ",
            $w,
            "\n",
            "movdqu xmm2, ",
            $x,
            "\n",
            "movdqa xmm1, xmm0\n",
            "movdqa xmm3, xmm2\n",
            // Cada byte na metade alta e um deslocamento com sinal.
            "punpcklbw xmm0, xmm0\n",
            "punpckhbw xmm1, xmm1\n",
            "punpcklbw xmm2, xmm2\n",
            "punpckhbw xmm3, xmm3\n",
            "psraw xmm0, 8\n",
            "psraw xmm1, 8\n",
            "psraw xmm2, 8\n",
            "psraw xmm3, 8\n",
            "pmaddwd xmm0, xmm2\n",
            "pmaddwd xmm1, xmm3\n",
            "paddd xmm9, xmm0\n",
            "paddd xmm9, xmm1\n",
        )
    };
}

/// Soma em `xmm9` os 32 pesos de `Q6_K` (0 a 63) com os bits baixos a partir
/// de `$ql`, vezes a ativação em `[{x} + 4 + $x + $off]` e as duas escalas
/// seguintes de `xmm11`. `$low` (com os registradores `xmm0` e `xmm1`) e
/// `$high` (`xmm2` e `xmm3`, cópias de `xmm10` e `xmm13`) põem os bits no
/// lugar.
macro_rules! madd32_q6k {
    ($ql:literal, $low:expr, $high:expr, $x:literal, $off:literal) => {
        concat!(
            "movdqu xmm0, [{w} + ",
            $ql,
            "]\n",
            "movdqu xmm1, [{w} + 16 + ",
            $ql,
            "]\n",
            $low,
            "movdqa xmm2, xmm10\n",
            "movdqa xmm3, xmm13\n",
            $high,
            "pand xmm0, [{t}]\n",
            "pand xmm1, [{t}]\n",
            "pand xmm2, [{t} + 112]\n",
            "pand xmm3, [{t} + 112]\n",
            "por xmm0, xmm2\n",
            "por xmm1, xmm3\n",
            next_scale!(),
            "\n",
            "movdqu xmm2, [{x} + 4 + ",
            $x,
            " + ",
            $off,
            "]\n",
            madd16!("xmm0", "xmm2"),
            next_scale!(),
            "\n",
            "movdqu xmm3, [{x} + 20 + ",
            $x,
            " + ",
            $off,
            "]\n",
            madd16!("xmm1", "xmm3"),
        )
    };
}

/// Metade de um bloco `Q6_K` (128 valores): os bits baixos em `$ql0` e
/// `$ql1`, os altos em `$qh`, as oito escalas em `$s` e a ativação a partir
/// do valor `$x`.
macro_rules! half_q6k {
    ($ql0:literal, $ql1:literal, $qh:literal, $s:literal, $x:literal) => {
        concat!(
            "movq xmm11, qword ptr [{w} + ",
            $s,
            "]\n",
            "punpcklbw xmm11, xmm11\n",
            "psraw xmm11, 8\n",
            "movdqu xmm10, [{w} + ",
            $qh,
            "]\n",
            "movdqu xmm13, [{w} + 16 + ",
            $qh,
            "]\n",
            madd32_q6k!($ql0, "", "psllw xmm2, 4\npsllw xmm3, 4\n", $x, "0"),
            madd32_q6k!($ql1, "", "psllw xmm2, 2\npsllw xmm3, 2\n", $x, "32"),
            madd32_q6k!($ql0, "psrlw xmm0, 4\npsrlw xmm1, 4\n", "", $x, "64"),
            madd32_q6k!(
                $ql1,
                "psrlw xmm0, 4\npsrlw xmm1, 4\n",
                "psrlw xmm2, 2\npsrlw xmm3, 2\n",
                $x,
                "96"
            ),
        )
    };
}

/// Produto de uma linha `Q6_K` pela ativação.
#[must_use]
pub fn dot_q6k(row: &[u8], x: &[Q8K]) -> f32 {
    let n = (row.len() / Q6_K_BYTES).min(x.len());
    let mut acc = 0.0f32;
    if n == 0 {
        return acc;
    }
    // SAFETY: SSE2 existe em toda CPU x86-64. O bloco dá `n` voltas e cada
    // uma lê um bloco de pesos (210 bytes de `row`) e um `Q8K` de `x` (292
    // bytes, `repr(C)`), e `n` cabe nos dois; lê também `TABLE`, alinhada a
    // 16. Só grava `acc`. Os registradores que escreve vão declarados.
    unsafe {
        asm!(
            "pxor xmm15, xmm15",
            "pxor xmm14, xmm14",
            "2:",
            "prefetcht0 [{w} + 2048]",
            "prefetcht0 [{w} + 2112]",
            "prefetcht0 [{w} + 2176]",
            "prefetcht0 [{w} + 2240]",
            // A soma começa em -32 * escala * soma da ativação: os pesos
            // entram sem sinal, 32 acima do valor.
            "movdqu xmm0, [{w} + 192]",
            "movdqa xmm1, xmm0",
            "punpcklbw xmm0, xmm0",
            "punpckhbw xmm1, xmm1",
            "psraw xmm0, 8",
            "psraw xmm1, 8",
            "movdqu xmm2, [{x} + 260]",
            "movdqu xmm3, [{x} + 276]",
            "pmaddwd xmm0, xmm2",
            "pmaddwd xmm1, xmm3",
            "paddd xmm0, xmm1",
            "pslld xmm0, 5",
            "pxor xmm9, xmm9",
            "psubd xmm9, xmm0",
            half_q6k!("0", "32", "128", "192", "0"),
            half_q6k!("64", "96", "160", "200", "128"),
            // acc += d * soma * x.d
            "movzx eax, word ptr [{w} + 208]",
            "movd xmm12, eax",
            f16_to_f32!(),
            "pshufd xmm1, xmm9, 0xee",
            "paddd xmm9, xmm1",
            "pshufd xmm1, xmm9, 0x55",
            "paddd xmm9, xmm1",
            "cvtdq2ps xmm0, xmm9",
            "mulss xmm0, xmm12",
            "mulss xmm0, dword ptr [{x}]",
            "addss xmm15, xmm0",
            "add {w}, 210",
            "add {x}, 292",
            "dec {n}",
            "jnz 2b",
            "movss dword ptr [{acc}], xmm15",
            w = inout(reg) row.as_ptr() => _,
            x = inout(reg) x.as_ptr() => _,
            n = inout(reg) n => _,
            t = in(reg) &raw const TABLE,
            acc = in(reg) &raw mut acc,
            out("rax") _,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
            out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
            out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            options(nostack),
        );
    }
    acc
}

/// Produto de uma linha `Q8_0` pela ativação.
#[must_use]
pub fn dot_q80(row: &[u8], x: &[Q80]) -> f32 {
    let n = (row.len() / Q8_0_BYTES).min(x.len());
    let mut acc = 0.0f32;
    if n == 0 {
        return acc;
    }
    // SAFETY: SSE2 existe em toda CPU x86-64. O bloco dá `n` voltas e cada
    // uma lê um bloco de pesos (34 bytes de `row`) e um `Q80` de `x` (36
    // bytes, `repr(C)`), e `n` cabe nos dois; lê também `TABLE`, alinhada a
    // 16. Só grava `acc`. Os registradores que escreve vão declarados.
    unsafe {
        asm!(
            "pxor xmm15, xmm15",
            "2:",
            "movzx eax, word ptr [{w}]",
            "prefetcht0 [{w} + 2048]",
            "movd xmm12, eax",
            f16_to_f32!(),
            "pxor xmm9, xmm9",
            madd16_signed!("[{w} + 2]", "[{x} + 4]"),
            madd16_signed!("[{w} + 18]", "[{x} + 20]"),
            "pshufd xmm1, xmm9, 0xee",
            "paddd xmm9, xmm1",
            "pshufd xmm1, xmm9, 0x55",
            "paddd xmm9, xmm1",
            "cvtdq2ps xmm0, xmm9",
            "mulss xmm0, xmm12",
            "mulss xmm0, dword ptr [{x}]",
            "addss xmm15, xmm0",
            "add {w}, 34",
            "add {x}, 36",
            "dec {n}",
            "jnz 2b",
            "movss dword ptr [{acc}], xmm15",
            w = inout(reg) row.as_ptr() => _,
            x = inout(reg) x.as_ptr() => _,
            n = inout(reg) n => _,
            t = in(reg) &raw const TABLE,
            acc = in(reg) &raw mut acc,
            out("rax") _,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm9") _, out("xmm12") _, out("xmm15") _,
            options(nostack),
        );
    }
    acc
}

/// Quantiza `x` em `q`, 32 valores por volta; veja `scalar::quantize`. Os
/// valores depois do último múltiplo de 32 ficam como estão.
pub fn quantize(x: &[f32], scale: f32, q: &mut [i8]) {
    let n = x.len().min(q.len()) / Q8_0_LEN * 2;
    if n == 0 {
        return;
    }
    // SAFETY: SSE2 existe em toda CPU x86-64. O bloco dá `n` voltas e cada
    // uma lê 16 `f32` de `x` e grava 16 bytes em `q`, e `n * 16` cabe nos
    // dois; lê também `scale` e `TABLE`, alinhada a 16. Os registradores que
    // escreve vão declarados.
    unsafe {
        asm!(
            "movss xmm4, dword ptr [{s}]",
            "shufps xmm4, xmm4, 0",
            "2:",
            "movups xmm0, [{x}]",
            "movups xmm1, [{x} + 16]",
            "movups xmm2, [{x} + 32]",
            "movups xmm3, [{x} + 48]",
            "mulps xmm0, xmm4",
            "mulps xmm1, xmm4",
            "mulps xmm2, xmm4",
            "mulps xmm3, xmm4",
            "cvtps2dq xmm0, xmm0",
            "cvtps2dq xmm1, xmm1",
            "cvtps2dq xmm2, xmm2",
            "cvtps2dq xmm3, xmm3",
            "packssdw xmm0, xmm1",
            "packssdw xmm2, xmm3",
            "pmaxsw xmm0, [{t} + 96]",
            "pmaxsw xmm2, [{t} + 96]",
            "packsswb xmm0, xmm2",
            "movdqu [{q}], xmm0",
            "add {x}, 64",
            "add {q}, 16",
            "dec {n}",
            "jnz 2b",
            x = inout(reg) x.as_ptr() => _,
            q = inout(reg) q.as_mut_ptr() => _,
            n = inout(reg) n => _,
            s = in(reg) &raw const scale,
            t = in(reg) &raw const TABLE,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _,
            options(nostack),
        );
    }
}
