//! Ponto flutuante em AVX2 com FMA e F16C. Cada registrador tem oito
//! valores.

use core::arch::asm;

use crate::arch::Avx2;
use crate::float::{Halves, Lanes};
use crate::quant::{Q8_0_BYTES, Q8_0_LEN};
use crate::scalar::float::exp_consts::{HIGH, LN2_HIGH, LN2_LOW, LOG2_E, LOW, POLY};

const fn all(x: f32) -> [u32; 8] {
    [x.to_bits(); 8]
}

/// Constantes dos blocos, em linhas de 32 bytes (o deslocamento está ao
/// lado).
#[repr(C, align(32))]
struct Table([[u32; 8]; 13]);

static TABLE: Table = Table([
    [0x8000_0000; 8], // 0: troca o sinal
    all(1.0),         // 32, também 127 << 23
    all(HIGH),        // 64
    all(LOW),         // 96
    all(LOG2_E),      // 128
    all(LN2_HIGH),    // 160
    all(LN2_LOW),     // 192
    all(POLY[0]),     // 224
    all(POLY[1]),     // 256
    all(POLY[2]),     // 288
    all(POLY[3]),     // 320
    all(POLY[4]),     // 352
    all(POLY[5]),     // 384
]);

/// `$to` recebe em `f32` o elemento `$i` (oito valores) de `{x}`.
macro_rules! load {
    (f32, $to:literal, $i:literal) => {
        concat!("vmovups ", $to, ", [{x} + 32*", $i, "]\n")
    };
    (f16, $to:literal, $i:literal) => {
        concat!("vcvtph2ps ", $to, ", [{x} + 16*", $i, "]\n")
    };
    (bf16, $to:literal, $i:literal) => {
        concat!(
            "vpmovzxwd ",
            $to,
            ", [{x} + 16*",
            $i,
            "]\n",
            "vpslld ",
            $to,
            ", ",
            $to,
            ", 16\n",
        )
    };
}

/// Produto escalar, quatro elementos por volta e depois um por volta.
macro_rules! dot {
    ($(#[$doc:meta])* $name:ident, $x:ty, $format:ident, $bytes:literal) => {
        $(#[$doc])*
        pub fn $name(_: Avx2, x: &[$x], y: &[Lanes]) -> f32 {
            let n = x.len().min(y.len());
            let mut sum = 0.0f32;
            if n == 0 {
                return sum;
            }
            // SAFETY: `Avx2` prova as extensões. O bloco lê `n / 4 * 4` e
            // depois `n % 4` elementos seguidos de `x` e de `y`, e `n` cabe
            // nos dois. Só grava `sum`. Os registradores que escreve vão
            // declarados.
            unsafe {
                asm!(
                    "vxorps xmm4, xmm4, xmm4",
                    "vxorps xmm5, xmm5, xmm5",
                    "vxorps xmm6, xmm6, xmm6",
                    "vxorps xmm7, xmm7, xmm7",
                    "test {m}, {m}",
                    "jz 3f",
                    "2:",
                    load!($format, "ymm0", "0"),
                    load!($format, "ymm1", "1"),
                    load!($format, "ymm2", "2"),
                    load!($format, "ymm3", "3"),
                    "vfmadd231ps ymm4, ymm0, [{y}]",
                    "vfmadd231ps ymm5, ymm1, [{y} + 32]",
                    "vfmadd231ps ymm6, ymm2, [{y} + 64]",
                    "vfmadd231ps ymm7, ymm3, [{y} + 96]",
                    concat!("add {x}, 4*", $bytes),
                    "sub {y}, -128",
                    "dec {m}",
                    "jnz 2b",
                    "3:",
                    "test {n}, {n}",
                    "jz 5f",
                    "4:",
                    load!($format, "ymm0", "0"),
                    "vfmadd231ps ymm4, ymm0, [{y}]",
                    concat!("add {x}, ", $bytes),
                    "add {y}, 32",
                    "dec {n}",
                    "jnz 4b",
                    "5:",
                    "vaddps ymm4, ymm4, ymm5",
                    "vaddps ymm6, ymm6, ymm7",
                    "vaddps ymm4, ymm4, ymm6",
                    "vextractf128 xmm0, ymm4, 1",
                    "vaddps xmm0, xmm0, xmm4",
                    "vhaddps xmm0, xmm0, xmm0",
                    "vhaddps xmm0, xmm0, xmm0",
                    "vmovss dword ptr [{s}], xmm0",
                    "vzeroupper",
                    x = inout(reg) x.as_ptr() => _,
                    y = inout(reg) y.as_ptr() => _,
                    m = inout(reg) n / 4 => _,
                    n = inout(reg) n % 4 => _,
                    s = in(reg) &raw mut sum,
                    out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
                    out("ymm4") _, out("ymm5") _, out("ymm6") _, out("ymm7") _,
                    options(nostack),
                );
            }
            sum
        }
    };
}

dot!(
    /// Produto escalar.
    dot_f32, Lanes, f32, "32"
);
dot!(
    /// Produto escalar com o primeiro em `F16`.
    dot_f16, Halves, f16, "16"
);
dot!(
    /// Produto escalar com o primeiro em `BF16`: a metade alta de um `f32`.
    dot_bf16, Halves, bf16, "16"
);

/// Um bloco sobre `$n` elementos de `$y` (8 `f32`), gravados de volta, e, se
/// houver, de `$x` (`$bytes` bytes). `$body` recebe os de `y` em `ymm0` e
/// deixa neles o resultado; `ymm15` tem `$a` nas oito posições, e a soma das
/// posições de `ymm14`, que começa zerado, é o que a função devolve.
macro_rules! kernel {
    (
        $(#[$doc:meta])*
        $name:ident($($arg:ident: $ty:ty),*),
        n = $n:expr, y = $y:expr, a = $a:expr, x = $x:expr, $bytes:literal,
        $body:expr
    ) => {
        $(#[$doc])*
        pub fn $name(_: Avx2, $($arg: $ty),*) -> f32 {
            let n: usize = $n;
            let (a, mut sum) = ($a, 0.0f32);
            if n == 0 {
                return sum;
            }
            // SAFETY: `Avx2` prova as extensões. O bloco dá `n` voltas e
            // cada uma lê um elemento de `x` e lê e grava um de `y`; `n` é o
            // menor dos tamanhos. Sem `x`, o ponteiro é nulo e nunca é lido.
            // Lê também `a` e `TABLE`, alinhada a 32, e grava `sum`. Os
            // registradores que escreve vão declarados.
            unsafe {
                asm!(
                    "vbroadcastss ymm15, dword ptr [{a}]",
                    "vxorps xmm14, xmm14, xmm14",
                    "2:",
                    "vmovups ymm0, [{y}]",
                    $body,
                    "vmovups [{y}], ymm0",
                    concat!("add {x}, ", $bytes),
                    "add {y}, 32",
                    "dec {n}",
                    "jnz 2b",
                    "vextractf128 xmm0, ymm14, 1",
                    "vaddps xmm0, xmm0, xmm14",
                    "vhaddps xmm0, xmm0, xmm0",
                    "vhaddps xmm0, xmm0, xmm0",
                    "vmovss dword ptr [{s}], xmm0",
                    "/* {t} */",
                    "vzeroupper",
                    x = inout(reg) $x => _,
                    y = inout(reg) $y => _,
                    n = inout(reg) n => _,
                    a = in(reg) &raw const a,
                    s = in(reg) &raw mut sum,
                    t = in(reg) &raw const TABLE,
                    out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
                    out("ymm4") _, out("ymm5") _, out("ymm14") _, out("ymm15") _,
                    options(nostack),
                );
            }
            sum
        }
    };
}

/// Um bloco sobre `y` e `x`.
macro_rules! binary {
    ($(#[$doc:meta])* $name:ident, $x:ty, $bytes:literal, $body:expr) => {
        kernel!(
            $(#[$doc])*
            $name(y: &mut [Lanes], a: f32, x: &[$x]),
            n = y.len().min(x.len()), y = y.as_mut_ptr(), a = a, x = x.as_ptr(), $bytes,
            $body
        );
    };
}

binary!(
    /// `y += a * x`.
    axpy_f32, Lanes, "32",
    "vfmadd231ps ymm0, ymm15, [{x}]"
);
binary!(
    /// `y += a * x`, com `x` em `F16`.
    axpy_f16, Halves, "16",
    concat!("vcvtph2ps ymm1, [{x}]\n", "vfmadd231ps ymm0, ymm15, ymm1\n")
);
binary!(
    /// `y *= x`; o segundo argumento não é usado.
    mul, Lanes, "32",
    "vmulps ymm0, ymm0, [{x}]"
);
binary!(
    /// Gira os pares de `y` pelos cossenos e senos de `x`; o segundo
    /// argumento não é usado.
    rotate, Lanes, "32",
    concat!("vmovsldup ymm1, [{x}]\n", "vmovshdup ymm2, [{x}]\n", "vpermilps ymm3, ymm0, 0xb1\n", "vmulps ymm3, ymm3, ymm2\n", "vfmaddsub213ps ymm0, ymm1, ymm3\n")
);

/// `y += a * x`, com `x` em blocos `Q8_0`: 32 valores por volta.
pub fn axpy_q80(_: Avx2, y: &mut [[f32; Q8_0_LEN]], a: f32, x: &[[u8; Q8_0_BYTES]]) {
    let n = y.len().min(x.len());
    if n == 0 {
        return;
    }
    // SAFETY: `Avx2` prova as extensões. O bloco dá `n` voltas e cada uma lê
    // um bloco de `x` (34 bytes) e lê e grava um de `y` (32 `f32`); `n` é o
    // menor dos tamanhos. Lê também `a`. Os registradores que escreve vão
    // declarados.
    unsafe {
        asm!(
            "vbroadcastss ymm15, dword ptr [{a}]",
            "2:",
            "movzx eax, word ptr [{x}]",
            "vmovd xmm0, eax",
            "vcvtph2ps xmm0, xmm0",
            "vbroadcastss ymm0, xmm0",
            "vmulps ymm0, ymm0, ymm15",
            "prefetcht0 [{x} + 2048]",
            "vpmovsxbd ymm1, qword ptr [{x} + 2]",
            "vpmovsxbd ymm2, qword ptr [{x} + 10]",
            "vpmovsxbd ymm3, qword ptr [{x} + 18]",
            "vpmovsxbd ymm4, qword ptr [{x} + 26]",
            "vcvtdq2ps ymm1, ymm1",
            "vcvtdq2ps ymm2, ymm2",
            "vcvtdq2ps ymm3, ymm3",
            "vcvtdq2ps ymm4, ymm4",
            "vfmadd213ps ymm1, ymm0, [{y}]",
            "vfmadd213ps ymm2, ymm0, [{y} + 32]",
            "vfmadd213ps ymm3, ymm0, [{y} + 64]",
            "vfmadd213ps ymm4, ymm0, [{y} + 96]",
            "vmovups [{y}], ymm1",
            "vmovups [{y} + 32], ymm2",
            "vmovups [{y} + 64], ymm3",
            "vmovups [{y} + 96], ymm4",
            "add {x}, 34",
            "sub {y}, -128",
            "dec {n}",
            "jnz 2b",
            "vzeroupper",
            x = inout(reg) x.as_ptr() => _,
            y = inout(reg) y.as_mut_ptr() => _,
            n = inout(reg) n => _,
            a = in(reg) &raw const a,
            out("rax") _,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
            out("ymm4") _, out("ymm15") _,
            options(nostack),
        );
    }
}

/// Um bloco só sobre `y`.
macro_rules! unary {
    ($(#[$doc:meta])* $name:ident, $body:expr) => {
        kernel!(
            $(#[$doc])*
            $name(y: &mut [Lanes], a: f32),
            n = y.len(), y = y.as_mut_ptr(), a = a, x = core::ptr::null::<Lanes>(), "0",
            $body
        );
    };
}

/// `ymm0 = e^ymm0`, como `scalar::float::exp`, com FMA. Destrói `ymm2` a
/// `ymm5`.
macro_rules! exp8 {
    () => {
        concat!(
            "vcmpltps ymm2, ymm0, [{t} + 96]\n",
            "vmovaps ymm3, [{t} + 64]\n",
            "vminps ymm3, ymm3, ymm0\n",
            "vmulps ymm4, ymm3, [{t} + 128]\n",
            "vcvtps2dq ymm4, ymm4\n",
            "vcvtdq2ps ymm5, ymm4\n",
            "vfnmadd231ps ymm3, ymm5, [{t} + 160]\n",
            "vfnmadd231ps ymm3, ymm5, [{t} + 192]\n",
            "vmovaps ymm0, [{t} + 224]\n",
            "vfmadd213ps ymm0, ymm3, [{t} + 256]\n",
            "vfmadd213ps ymm0, ymm3, [{t} + 288]\n",
            "vfmadd213ps ymm0, ymm3, [{t} + 320]\n",
            "vfmadd213ps ymm0, ymm3, [{t} + 352]\n",
            "vfmadd213ps ymm0, ymm3, [{t} + 384]\n",
            "vmulps ymm5, ymm3, ymm3\n",
            "vfmadd213ps ymm0, ymm5, ymm3\n",
            "vaddps ymm0, ymm0, [{t} + 32]\n",
            "vpslld ymm4, ymm4, 23\n",
            "vpaddd ymm4, ymm4, [{t} + 32]\n",
            "vmulps ymm0, ymm0, ymm4\n",
            "vandnps ymm0, ymm2, ymm0\n"
        )
    };
}

unary!(
    /// `y *= a`.
    scale,
    "vmulps ymm0, ymm0, ymm15"
);
unary!(
    /// `y = y / (1 + e^-y)`; o segundo argumento não é usado.
    silu,
    concat!(
        "vmovaps ymm1, ymm0\n",
        "vxorps ymm0, ymm0, [{t}]\n",
        exp8!(),
        "vaddps ymm0, ymm0, [{t} + 32]\n",
        "vdivps ymm0, ymm1, ymm0\n",
    )
);
unary!(
    /// `y = e^(y - a)`; devolve a soma dos resultados.
    exp,
    concat!(
        "vsubps ymm0, ymm0, ymm15\n",
        exp8!(),
        "vaddps ymm14, ymm14, ymm0\n",
    )
);
