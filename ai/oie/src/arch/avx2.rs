//! Nível AVX2 com FMA e F16C. Veja as invariantes em [`super`]: cada função
//! recebe a prova de que a CPU tem as extensões.

pub mod float;

use core::arch::asm;

use super::Avx2;
use crate::quant::{Q4_K_BYTES, Q5_K_BYTES, Q6_K_BYTES, Q8_0_BYTES, Q8_0_LEN, Q8K, Q80};

/// Constantes dos blocos, em linhas de 32 bytes (o deslocamento está ao
/// lado).
#[repr(C, align(32))]
struct Table([[u32; 8]; 7]);

static TABLE: Table = Table([
    [0x0f0f_0f0f; 8],         // 0: metade baixa de cada byte
    [0x1010_1010; 8],         // 32: quinto bit de cada byte
    [0x0001_0001; 8],         // 64: 1 em 16 bits
    [0x8181_8181; 8],         // 96: -127 em 8 bits
    [0, 4, 1, 5, 2, 6, 3, 7], // 128: desfaz a ordem dos dois `vpack`
    [0x3030_3030; 8],         // 160: bits 4 e 5 de cada byte
    // 192: a palavra 0 em toda a metade baixa e a 1 em toda a alta
    [
        0x0100_0100,
        0x0100_0100,
        0x0100_0100,
        0x0100_0100,
        0x0302_0302,
        0x0302_0302,
        0x0302_0302,
        0x0302_0302,
    ],
]);

/// Linha `K` pela ativação. `$qs` é onde começam os quatro bits baixos;
/// `$init` prepara os bits altos do bloco e `$high` os junta aos pesos de
/// `ymm0` e `ymm1`.
macro_rules! dot_k {
    ($(#[$doc:meta])* $name:ident, $bytes:expr, $qs:literal, $init:expr, $high:expr) => {
        $(#[$doc])*
        #[must_use]
        pub fn $name(_: Avx2, row: &[u8], x: &[Q8K]) -> f32 {
            let n = (row.len() / $bytes).min(x.len());
            let mut acc = 0.0f32;
            if n == 0 {
                return acc;
            }
            // SAFETY: `Avx2` prova as extensões. O bloco dá `n` voltas e
            // cada uma lê um bloco de pesos (`$bytes` bytes de `row`) e um
            // `Q8K` de `x` (292 bytes, `repr(C)`), e `n` cabe nos dois; lê
            // também `TABLE`. Só grava `acc`. Os registradores que escreve
            // vão declarados.
            unsafe {
                asm!(
                    "vpxor xmm15, xmm15, xmm15",
                    "vmovdqa ymm13, [{t}]",
                    "vmovdqa ymm14, [{t} + 32]",
                    "2:",
                    // xmm12 = [d, dmin].
                    "vmovd xmm12, dword ptr [{w}]",
                    "vcvtph2ps xmm12, xmm12",
                    unpack_scales!(),
                    "vmovq xmm11, rax",
                    "vpmovzxbw xmm11, xmm11",
                    // Cada mínimo repetido multiplica as duas somas de 16
                    // valores da parte dele.
                    "vmovq xmm0, rcx",
                    "vpunpcklbw xmm0, xmm0, xmm0",
                    "vpmovzxbw ymm0, xmm0",
                    "vpmaddwd ymm10, ymm0, [{x} + 260]",
                    "vpxor xmm9, xmm9, xmm9",
                    $init,
                    concat!("add {w}, ", $qs),
                    "add {x}, 4",
                    "mov ecx, 4",
                    // 64 valores por volta: as metades baixas de 32 bytes
                    // são uma parte, as altas a seguinte.
                    "3:",
                    "vmovdqu ymm0, [{w}]",
                    "prefetcht0 [{w} + 2048]",
                    "vpsrlw ymm1, ymm0, 4",
                    "vpand ymm0, ymm0, ymm13",
                    "vpand ymm1, ymm1, ymm13",
                    $high,
                    // Peso sem sinal (até 31) por ativação: o par vai no
                    // máximo a 2 * 31 * 127 e cabe em 16 bits.
                    "vpmaddubsw ymm0, ymm0, [{x}]",
                    "vpmaddubsw ymm1, ymm1, [{x} + 32]",
                    "vpbroadcastw ymm2, xmm11",
                    "vpsrldq xmm11, xmm11, 2",
                    "vpbroadcastw ymm3, xmm11",
                    "vpsrldq xmm11, xmm11, 2",
                    "vpmaddwd ymm0, ymm0, ymm2",
                    "vpmaddwd ymm1, ymm1, ymm3",
                    "vpaddd ymm9, ymm9, ymm0",
                    "vpaddd ymm9, ymm9, ymm1",
                    "add {w}, 32",
                    "add {x}, 64",
                    "dec ecx",
                    "jnz 3b",
                    // acc += (d * soma - dmin * minimos) * x.d
                    "vphaddd ymm0, ymm9, ymm10",
                    "vextracti128 xmm1, ymm0, 1",
                    "vpaddd xmm0, xmm0, xmm1",
                    "vphaddd xmm0, xmm0, xmm0",
                    "vcvtdq2ps xmm0, xmm0",
                    "vmulps xmm0, xmm0, xmm12",
                    "vmovshdup xmm1, xmm0",
                    "vsubss xmm0, xmm0, xmm1",
                    "vmulss xmm0, xmm0, dword ptr [{x} - 260]",
                    "vaddss xmm15, xmm15, xmm0",
                    "add {x}, 32",
                    "dec {n}",
                    "jnz 2b",
                    "vmovss dword ptr [{acc}], xmm15",
                    "vzeroupper",
                    w = inout(reg) row.as_ptr() => _,
                    x = inout(reg) x.as_ptr() => _,
                    n = inout(reg) n => _,
                    t = in(reg) &raw const TABLE,
                    acc = in(reg) &raw mut acc,
                    out("rax") _, out("rcx") _, out("rdx") _,
                    out("r8") _, out("r9") _, out("r10") _,
                    out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
                    out("ymm4") _, out("ymm5") _, out("ymm6") _, out("ymm7") _,
                    out("ymm8") _, out("ymm9") _, out("ymm10") _, out("ymm11") _,
                    out("ymm12") _, out("ymm13") _, out("ymm14") _, out("ymm15") _,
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

dot_k!(
    /// Produto de uma linha `Q5_K` pela ativação.
    dot_q5k,
    Q5_K_BYTES,
    "48",
    "vmovdqu ymm8, [{w} + 16]",
    // Os bits 0 e 1 de cada byte de `ymm8` são o quinto bit das duas partes.
    concat!(
        "vpsllw ymm4, ymm8, 4\n",
        "vpsllw ymm5, ymm8, 3\n",
        "vpsrlw ymm8, ymm8, 2\n",
        "vpand ymm4, ymm4, ymm14\n",
        "vpand ymm5, ymm5, ymm14\n",
        "vpor ymm0, ymm0, ymm4\n",
        "vpor ymm1, ymm1, ymm5\n",
    )
);

/// Soma em `ymm9` os 32 pesos de `Q6_K` (0 a 63) cujos bits baixos estão na
/// metade baixa de cada byte de `ymm0`, vezes a ativação em
/// `[{x} + 4 + $x + $off]` e as duas escalas seguintes de `ymm11`. `$high`
/// leva a `ymm1` os bits altos, de `ymm8`. O par de peso por ativação vai no
/// máximo a 2 * 63 * 127 e cabe em 16 bits.
macro_rules! madd32_q6k {
    ($high:literal, $x:literal, $off:literal) => {
        concat!(
            "vpand ymm0, ymm0, ymm13\n",
            $high,
            "\n",
            "vpand ymm1, ymm1, ymm14\n",
            "vpor ymm0, ymm0, ymm1\n",
            "vpmaddubsw ymm0, ymm0, [{x} + 4 + ",
            $x,
            " + ",
            $off,
            "]\n",
            "vpshufb ymm1, ymm11, ymm10\n",
            "vpsrldq ymm11, ymm11, 4\n",
            "vpmaddwd ymm0, ymm0, ymm1\n",
            "vpaddd ymm9, ymm9, ymm0\n",
        )
    };
}

/// Metade de um bloco `Q6_K` (128 valores): os bits baixos a partir de
/// `$ql`, os altos em `$qh`, as oito escalas em `$s` e a ativação a partir
/// do valor `$x`.
macro_rules! half_q6k {
    ($ql:literal, $qh:literal, $s:literal, $x:literal) => {
        concat!(
            "vpmovsxbw xmm11, qword ptr [{w} + ",
            $s,
            "]\n",
            "vpermq ymm11, ymm11, 0x44\n",
            "vmovdqu ymm2, [{w} + ",
            $ql,
            "]\n",
            "vmovdqu ymm3, [{w} + 32 + ",
            $ql,
            "]\n",
            "vmovdqu ymm8, [{w} + ",
            $qh,
            "]\n",
            "vmovdqa ymm0, ymm2\n",
            madd32_q6k!("vpsllw ymm1, ymm8, 4", $x, "0"),
            "vmovdqa ymm0, ymm3\n",
            madd32_q6k!("vpsllw ymm1, ymm8, 2", $x, "32"),
            "vpsrlw ymm0, ymm2, 4\n",
            madd32_q6k!("vmovdqa ymm1, ymm8", $x, "64"),
            "vpsrlw ymm0, ymm3, 4\n",
            madd32_q6k!("vpsrlw ymm1, ymm8, 2", $x, "96"),
        )
    };
}

/// Produto de uma linha `Q6_K` pela ativação.
#[must_use]
pub fn dot_q6k(_: Avx2, row: &[u8], x: &[Q8K]) -> f32 {
    let n = (row.len() / Q6_K_BYTES).min(x.len());
    let mut acc = 0.0f32;
    if n == 0 {
        return acc;
    }
    // SAFETY: `Avx2` prova as extensões. O bloco dá `n` voltas e cada uma lê
    // um bloco de pesos (210 bytes de `row`) e um `Q8K` de `x` (292 bytes,
    // `repr(C)`), e `n` cabe nos dois; lê também `TABLE`. Só grava `acc`. Os
    // registradores que escreve vão declarados.
    unsafe {
        asm!(
            "vpxor xmm15, xmm15, xmm15",
            "vmovdqa ymm13, [{t}]",
            "vmovdqa ymm14, [{t} + 160]",
            "vmovdqa ymm10, [{t} + 192]",
            "2:",
            "prefetcht0 [{w} + 2048]",
            "prefetcht0 [{w} + 2112]",
            "prefetcht0 [{w} + 2176]",
            "prefetcht0 [{w} + 2240]",
            // A soma começa em -32 * escala * soma da ativação: os pesos
            // entram sem sinal, 32 acima do valor.
            "vpmovsxbw ymm0, xmmword ptr [{w} + 192]",
            "vpmaddwd ymm0, ymm0, [{x} + 260]",
            "vpslld ymm0, ymm0, 5",
            "vpxor xmm9, xmm9, xmm9",
            "vpsubd ymm9, ymm9, ymm0",
            half_q6k!("0", "128", "192", "0"),
            half_q6k!("64", "160", "200", "128"),
            // acc += d * soma * x.d
            "vextracti128 xmm1, ymm9, 1",
            "vpaddd xmm0, xmm9, xmm1",
            "vpshufd xmm1, xmm0, 0xee",
            "vpaddd xmm0, xmm0, xmm1",
            "vpshufd xmm1, xmm0, 0x55",
            "vpaddd xmm0, xmm0, xmm1",
            "vcvtdq2ps xmm0, xmm0",
            "movzx eax, word ptr [{w} + 208]",
            "vmovd xmm12, eax",
            "vcvtph2ps xmm12, xmm12",
            "vmulss xmm0, xmm0, xmm12",
            "vmulss xmm0, xmm0, dword ptr [{x}]",
            "vaddss xmm15, xmm15, xmm0",
            "add {w}, 210",
            "add {x}, 292",
            "dec {n}",
            "jnz 2b",
            "vmovss dword ptr [{acc}], xmm15",
            "vzeroupper",
            w = inout(reg) row.as_ptr() => _,
            x = inout(reg) x.as_ptr() => _,
            n = inout(reg) n => _,
            t = in(reg) &raw const TABLE,
            acc = in(reg) &raw mut acc,
            out("rax") _,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
            out("ymm8") _, out("ymm9") _, out("ymm10") _, out("ymm11") _,
            out("ymm12") _, out("ymm13") _, out("ymm14") _, out("ymm15") _,
            options(nostack),
        );
    }
    acc
}

/// Produto de uma linha `Q8_0` pela ativação.
#[must_use]
pub fn dot_q80(_: Avx2, row: &[u8], x: &[Q80]) -> f32 {
    let n = (row.len() / Q8_0_BYTES).min(x.len());
    let mut acc = 0.0f32;
    if n == 0 {
        return acc;
    }
    // SAFETY: `Avx2` prova as extensões. O bloco dá `n` voltas e cada uma lê
    // um bloco de pesos (34 bytes de `row`) e um `Q80` de `x` (36 bytes,
    // `repr(C)`), e `n` cabe nos dois; lê também `TABLE`. Só grava `acc`. Os
    // registradores que escreve vão declarados.
    unsafe {
        asm!(
            "vpxor xmm15, xmm15, xmm15",
            "vmovdqa ymm14, [{t} + 64]",
            "2:",
            "movzx eax, word ptr [{w}]",
            "vmovd xmm12, eax",
            "vcvtph2ps xmm12, xmm12",
            // |peso| vezes a ativação com o sinal do peso. O par vai no
            // máximo a 2 * 128 * 127 e cabe em 16 bits.
            "vmovdqu ymm0, [{w} + 2]",
            "prefetcht0 [{w} + 2048]",
            "vmovdqu ymm1, [{x} + 4]",
            "vpsignb ymm1, ymm1, ymm0",
            "vpabsb ymm0, ymm0",
            "vpmaddubsw ymm0, ymm0, ymm1",
            "vpmaddwd ymm0, ymm0, ymm14",
            "vextracti128 xmm1, ymm0, 1",
            "vpaddd xmm0, xmm0, xmm1",
            "vpshufd xmm1, xmm0, 0xee",
            "vpaddd xmm0, xmm0, xmm1",
            "vpshufd xmm1, xmm0, 0x55",
            "vpaddd xmm0, xmm0, xmm1",
            "vcvtdq2ps xmm0, xmm0",
            "vmulss xmm0, xmm0, xmm12",
            "vmulss xmm0, xmm0, dword ptr [{x}]",
            "vaddss xmm15, xmm15, xmm0",
            "add {w}, 34",
            "add {x}, 36",
            "dec {n}",
            "jnz 2b",
            "vmovss dword ptr [{acc}], xmm15",
            "vzeroupper",
            w = inout(reg) row.as_ptr() => _,
            x = inout(reg) x.as_ptr() => _,
            n = inout(reg) n => _,
            t = in(reg) &raw const TABLE,
            acc = in(reg) &raw mut acc,
            out("rax") _,
            out("ymm0") _, out("ymm1") _, out("ymm12") _, out("ymm14") _,
            out("ymm15") _,
            options(nostack),
        );
    }
    acc
}

/// Quantiza `x` em `q`, 32 valores por volta; veja `scalar::quantize`. Os
/// valores depois do último múltiplo de 32 ficam como estão.
pub fn quantize(_: Avx2, x: &[f32], scale: f32, q: &mut [i8]) {
    let n = x.len().min(q.len()) / Q8_0_LEN;
    if n == 0 {
        return;
    }
    // SAFETY: `Avx2` prova as extensões. O bloco dá `n` voltas e cada uma lê
    // 32 `f32` de `x` e grava 32 bytes em `q`, e `n * 32` cabe nos dois; lê
    // também `scale` e `TABLE`. Os registradores que escreve vão declarados.
    unsafe {
        asm!(
            "vbroadcastss ymm4, dword ptr [{s}]",
            "vmovdqa ymm5, [{t} + 128]",
            "2:",
            "vmulps ymm0, ymm4, [{x}]",
            "vmulps ymm1, ymm4, [{x} + 32]",
            "vmulps ymm2, ymm4, [{x} + 64]",
            "vmulps ymm3, ymm4, [{x} + 96]",
            "vcvtps2dq ymm0, ymm0",
            "vcvtps2dq ymm1, ymm1",
            "vcvtps2dq ymm2, ymm2",
            "vcvtps2dq ymm3, ymm3",
            "vpackssdw ymm0, ymm0, ymm1",
            "vpackssdw ymm2, ymm2, ymm3",
            "vpacksswb ymm0, ymm0, ymm2",
            "vpermd ymm0, ymm5, ymm0",
            "vpmaxsb ymm0, ymm0, [{t} + 96]",
            "vmovdqu [{q}], ymm0",
            "sub {x}, -128",
            "add {q}, 32",
            "dec {n}",
            "jnz 2b",
            "vzeroupper",
            x = inout(reg) x.as_ptr() => _,
            q = inout(reg) q.as_mut_ptr() => _,
            n = inout(reg) n => _,
            s = in(reg) &raw const scale,
            t = in(reg) &raw const TABLE,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
            out("ymm4") _, out("ymm5") _,
            options(nostack),
        );
    }
}
