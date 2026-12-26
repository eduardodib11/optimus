//! Ponto flutuante em SSE2. Cada volta trata oito valores, em dois
//! registradores.

use core::arch::asm;

use crate::float::{Halves, Lanes};
use crate::quant::{Q8_0_BYTES, Q8_0_LEN};
use crate::scalar::float::exp_consts::{HIGH, LN2_HIGH, LN2_LOW, LOG2_E, LOW, POLY};

const fn all(x: f32) -> [u32; 4] {
    [x.to_bits(); 4]
}

/// Constantes dos blocos, em linhas de 16 bytes (o deslocamento está ao
/// lado).
#[repr(C, align(16))]
struct Table([[u32; 4]; 18]);

static TABLE: Table = Table([
    [0x0000_7fff; 4],                 // 0: F16 sem o sinal
    [0x7780_0000; 4],                 // 16: 2^112
    [0x0000_7bff; 4],                 // 32: maior F16 finito
    [0x7f80_0000; 4],                 // 48: expoente de infinito e NaN
    [0x8000_0000, 0, 0x8000_0000, 0], // 64: troca o sinal dos pares
    [0x8000_0000; 4],                 // 80: troca o sinal
    all(1.0),                         // 96, também 127 << 23
    all(HIGH),                        // 112
    all(LOW),                         // 128
    all(LOG2_E),                      // 144
    all(LN2_HIGH),                    // 160
    all(LN2_LOW),                     // 176
    all(POLY[0]),                     // 192
    all(POLY[1]),                     // 208
    all(POLY[2]),                     // 224
    all(POLY[3]),                     // 240
    all(POLY[4]),                     // 256
    all(POLY[5]),                     // 272
]);

/// Oito `F16` de `[{x}]` em `xmm0` e `xmm1`; veja `f16_to_f32` em
/// [`super`]. Destrói `xmm2` a `xmm5`.
macro_rules! load_f16 {
    () => {
        concat!(
            "movdqu xmm2, [{x}]\n",
            "prefetcht0 [{x} + 2048]\n",
            "pxor xmm4, xmm4\n",
            "movdqa xmm3, xmm2\n",
            "punpcklwd xmm2, xmm4\n",
            "punpckhwd xmm3, xmm4\n",
            load_f16!("xmm0", "xmm2"),
            load_f16!("xmm1", "xmm3"),
        )
    };
    ($to:literal, $half:literal) => {
        concat!(
            "movdqa ",
            $to,
            ", [{t}]\n",
            "pand ",
            $to,
            ", ",
            $half,
            "\n",
            "pxor ",
            $half,
            ", ",
            $to,
            "\n",
            "pslld ",
            $half,
            ", 16\n",
            "movdqa xmm5, ",
            $to,
            "\n",
            "pslld ",
            $to,
            ", 13\n",
            "mulps ",
            $to,
            ", [{t} + 16]\n",
            "pcmpgtd xmm5, [{t} + 32]\n",
            "pand xmm5, [{t} + 48]\n",
            "por ",
            $to,
            ", ",
            $half,
            "\n",
            "por ",
            $to,
            ", xmm5\n",
        )
    };
}

/// Oito `f32` de `[{x}]` em `xmm0` e `xmm1`.
macro_rules! load_f32 {
    () => {
        "movups xmm0, [{x}]\nmovups xmm1, [{x} + 16]"
    };
}

/// Um bloco sobre `$n` elementos de `$y` (8 `f32`) e, se houver, de `$x`
/// (`$xbytes` bytes), com `$load` e `$body` por volta. Neles, `xmm15` tem
/// `$a` nas quatro posições, e `xmm13` e `xmm14` começam zerados: a soma das
/// oito posições deles é o resultado.
macro_rules! kernel {
    (
        $(#[$doc:meta])*
        $name:ident($($arg:ident: $ty:ty),*),
        n = $n:expr, y = $y:expr, a = $a:expr, x = $x:expr, $xbytes:literal,
        $load:expr, $body:expr
    ) => {
        $(#[$doc])*
        pub fn $name($($arg: $ty),*) -> f32 {
            let n: usize = $n;
            let (a, mut sum) = ($a, 0.0f32);
            if n == 0 {
                return sum;
            }
            // SAFETY: SSE2 existe em toda CPU x86-64. O bloco dá `n` voltas
            // e cada uma lê um elemento de `x` e lê ou grava um de `y`; `n`
            // é o menor dos tamanhos, e só grava em `y` o corpo que o recebe
            // como `&mut`. Sem `x`, o ponteiro é nulo e nunca é lido. Lê
            // também `a` e `TABLE`, alinhada a 16, e grava `sum`. Os
            // registradores que escreve vão declarados.
            unsafe {
                asm!(
                    "movss xmm15, dword ptr [{a}]",
                    "shufps xmm15, xmm15, 0",
                    "xorps xmm13, xmm13",
                    "xorps xmm14, xmm14",
                    "2:",
                    $load,
                    $body,
                    concat!("add {x}, ", $xbytes),
                    "add {y}, 32",
                    "dec {n}",
                    "jnz 2b",
                    // Na ordem de `scalar::float::reduce`.
                    "addps xmm13, xmm14",
                    "movhlps xmm0, xmm13",
                    "addps xmm13, xmm0",
                    "movaps xmm0, xmm13",
                    "shufps xmm0, xmm0, 0x55",
                    "addss xmm13, xmm0",
                    "movss dword ptr [{s}], xmm13",
                    "/* {t} */",
                    x = inout(reg) $x => _,
                    y = inout(reg) $y => _,
                    n = inout(reg) n => _,
                    a = in(reg) &raw const a,
                    s = in(reg) &raw mut sum,
                    t = in(reg) &raw const TABLE,
                    out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                    out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                    out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                    out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
                    options(nostack),
                );
            }
            sum
        }
    };
}

/// Soma em oito `f32` de `[{y} + $y]` os oito `i8` de `[{x} + $x]` vezes a
/// escala, que está nas quatro posições de `xmm0`. Destrói `xmm1` a `xmm3`.
macro_rules! axpy8_q80 {
    ($x:literal, $y:literal) => {
        concat!(
            "movq xmm1, qword ptr [{x} + ",
            $x,
            "]\n",
            // Cada byte vai para o alto de 16 bits e cada 16 para o alto de
            // 32; o deslocamento com sinal os traz de volta.
            "punpcklbw xmm1, xmm1\n",
            "psraw xmm1, 8\n",
            "movdqa xmm2, xmm1\n",
            "punpcklwd xmm1, xmm1\n",
            "punpckhwd xmm2, xmm2\n",
            "psrad xmm1, 16\n",
            "psrad xmm2, 16\n",
            "cvtdq2ps xmm1, xmm1\n",
            "cvtdq2ps xmm2, xmm2\n",
            "mulps xmm1, xmm0\n",
            "mulps xmm2, xmm0\n",
            "movups xmm3, [{y} + ",
            $y,
            "]\n",
            "addps xmm3, xmm1\n",
            "movups [{y} + ",
            $y,
            "], xmm3\n",
            "movups xmm3, [{y} + ",
            $y,
            " + 16]\n",
            "addps xmm3, xmm2\n",
            "movups [{y} + ",
            $y,
            " + 16], xmm3\n",
        )
    };
}

/// `y += a * x`, com `x` em blocos `Q8_0`: 32 valores por volta.
pub fn axpy_q80(y: &mut [[f32; Q8_0_LEN]], a: f32, x: &[[u8; Q8_0_BYTES]]) {
    let n = y.len().min(x.len());
    if n == 0 {
        return;
    }
    // SAFETY: SSE2 existe em toda CPU x86-64. O bloco dá `n` voltas e cada
    // uma lê um bloco de `x` (34 bytes) e lê e grava um de `y` (32 `f32`);
    // `n` é o menor dos tamanhos. Lê também `a` e `TABLE`, alinhada a 16. Os
    // registradores que escreve vão declarados.
    unsafe {
        asm!(
            "movss xmm15, dword ptr [{a}]",
            "2:",
            // A escala em `F16` para `f32`, como `load_f16!` faz com quatro.
            "movzx eax, word ptr [{x}]",
            "movd xmm2, eax",
            load_f16!("xmm0", "xmm2"),
            "mulss xmm0, xmm15",
            "shufps xmm0, xmm0, 0",
            "prefetcht0 [{x} + 2048]",
            axpy8_q80!("2", "0"),
            axpy8_q80!("10", "32"),
            axpy8_q80!("18", "64"),
            axpy8_q80!("26", "96"),
            "add {x}, 34",
            "sub {y}, -128",
            "dec {n}",
            "jnz 2b",
            x = inout(reg) x.as_ptr() => _,
            y = inout(reg) y.as_mut_ptr() => _,
            n = inout(reg) n => _,
            a = in(reg) &raw const a,
            t = in(reg) &raw const TABLE,
            out("rax") _,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm5") _, out("xmm15") _,
            options(nostack),
        );
    }
}

/// Produto escalar com `$load` pondo os valores de `x` em `f32`.
macro_rules! dot {
    ($(#[$doc:meta])* $name:ident, $x:ty, $xbytes:literal, $load:expr) => {
        kernel!(
            $(#[$doc])*
            $name(x: &[$x], y: &[Lanes]),
            n = x.len().min(y.len()), y = y.as_ptr(), a = 0.0f32, x = x.as_ptr(), $xbytes,
            $load,
            concat!("movups xmm2, [{y}]\n", "movups xmm3, [{y} + 16]\n", "mulps xmm0, xmm2\n", "mulps xmm1, xmm3\n", "addps xmm13, xmm0\n", "addps xmm14, xmm1\n")
        );
    };
}

dot!(
    /// Produto escalar.
    dot_f32, Lanes, "32", load_f32!()
);
dot!(
    /// Produto escalar com o primeiro em `F16`.
    dot_f16, Halves, "16", load_f16!()
);
dot!(
    /// Produto escalar com o primeiro em `BF16`: a metade alta de um `f32`.
    dot_bf16, Halves, "16",
    concat!("movdqu xmm2, [{x}]\n", "pxor xmm0, xmm0\n", "pxor xmm1, xmm1\n", "punpcklwd xmm0, xmm2\n", "punpckhwd xmm1, xmm2\n")
);

/// `y = y + a * x`, com `$load` pondo os valores de `x` em `f32`.
macro_rules! axpy {
    ($(#[$doc:meta])* $name:ident, $x:ty, $xbytes:literal, $load:expr) => {
        kernel!(
            $(#[$doc])*
            $name(y: &mut [Lanes], a: f32, x: &[$x]),
            n = y.len().min(x.len()), y = y.as_mut_ptr(), a = a, x = x.as_ptr(), $xbytes,
            $load,
            concat!("mulps xmm0, xmm15\n", "mulps xmm1, xmm15\n", "movups xmm2, [{y}]\n", "movups xmm3, [{y} + 16]\n", "addps xmm2, xmm0\n", "addps xmm3, xmm1\n", "movups [{y}], xmm2\n", "movups [{y} + 16], xmm3\n")
        );
    };
}

axpy!(
    /// `y += a * x`.
    axpy_f32, Lanes, "32", load_f32!()
);
axpy!(
    /// `y += a * x`, com `x` em `F16`.
    axpy_f16, Halves, "16", load_f16!()
);

kernel!(
    /// `y *= x`; o segundo argumento não é usado.
    mul(y: &mut [Lanes], a: f32, x: &[Lanes]),
    n = y.len().min(x.len()), y = y.as_mut_ptr(), a = a, x = x.as_ptr(), "32",
    load_f32!(),
    concat!("movups xmm2, [{y}]\n", "movups xmm3, [{y} + 16]\n", "mulps xmm2, xmm0\n", "mulps xmm3, xmm1\n", "movups [{y}], xmm2\n", "movups [{y} + 16], xmm3\n")
);

/// Gira os dois pares de `$at` pelos cossenos e senos de `$turn`.
macro_rules! rotate2 {
    ($turn:literal, $at:literal) => {
        concat!(
            "movups xmm2, ",
            $at,
            "\n",
            "movaps xmm3, xmm2\n",
            "movaps xmm4, ",
            $turn,
            "\n",
            "shufps xmm3, xmm3, 0xb1\n",
            "shufps xmm4, xmm4, 0xa0\n",
            "shufps ",
            $turn,
            ", ",
            $turn,
            ", 0xf5\n",
            "mulps xmm2, xmm4\n",
            "mulps xmm3, ",
            $turn,
            "\n",
            "xorps xmm3, [{t} + 64]\n",
            "addps xmm2, xmm3\n",
            "movups ",
            $at,
            ", xmm2\n",
        )
    };
}

kernel!(
    /// Gira os pares de `y`; o segundo argumento não é usado.
    rotate(y: &mut [Lanes], a: f32, turn: &[Lanes]),
    n = y.len().min(turn.len()), y = y.as_mut_ptr(), a = a, x = turn.as_ptr(), "32",
    load_f32!(),
    concat!(rotate2!("xmm0", "[{y}]"), rotate2!("xmm1", "[{y} + 16]"))
);

/// Um bloco só sobre `y`, com os valores em `xmm0` e `xmm1`.
macro_rules! unary {
    ($(#[$doc:meta])* $name:ident, $body:expr) => {
        kernel!(
            $(#[$doc])*
            $name(y: &mut [Lanes], a: f32),
            n = y.len(), y = y.as_mut_ptr(), a = a, x = core::ptr::null::<Lanes>(), "0",
            concat!("movups xmm0, [{y}]\n", "movups xmm1, [{y} + 16]\n"),
            $body
        );
    };
}

unary!(
    /// `y *= a`.
    scale,
    concat!("mulps xmm0, xmm15\n", "mulps xmm1, xmm15\n", "movups [{y}], xmm0\n", "movups [{y} + 16], xmm1\n")
);

/// `$v = e^$v`, como `scalar::float::exp`. Destrói `xmm2` a `xmm6`.
macro_rules! exp4 {
    ($v:literal) => {
        concat!(
            "movaps xmm2, ",
            $v,
            "\n",
            "cmpltps xmm2, [{t} + 128]\n",
            // Com o valor na origem, o NaN passa.
            "movaps xmm3, [{t} + 112]\n",
            "minps xmm3, ",
            $v,
            "\n",
            "movaps xmm4, xmm3\n",
            "mulps xmm4, [{t} + 144]\n",
            "cvtps2dq xmm4, xmm4\n",
            "cvtdq2ps xmm5, xmm4\n",
            "movaps xmm6, xmm5\n",
            "mulps xmm6, [{t} + 160]\n",
            "mulps xmm5, [{t} + 176]\n",
            "subps xmm3, xmm6\n",
            "subps xmm3, xmm5\n",
            "movaps ",
            $v,
            ", [{t} + 192]\n",
            exp4!($v, "208"),
            exp4!($v, "224"),
            exp4!($v, "240"),
            exp4!($v, "256"),
            exp4!($v, "272"),
            "movaps xmm5, xmm3\n",
            "mulps xmm5, xmm5\n",
            "mulps ",
            $v,
            ", xmm5\n",
            "addps ",
            $v,
            ", xmm3\n",
            "addps ",
            $v,
            ", [{t} + 96]\n",
            "pslld xmm4, 23\n",
            "paddd xmm4, [{t} + 96]\n",
            "mulps ",
            $v,
            ", xmm4\n",
            "andnps xmm2, ",
            $v,
            "\n",
            "movaps ",
            $v,
            ", xmm2\n",
        )
    };
    ($v:literal, $c:literal) => {
        concat!("mulps ", $v, ", xmm3\naddps ", $v, ", [{t} + ", $c, "]\n")
    };
}

unary!(
    /// `y = y / (1 + e^-y)`; o segundo argumento não é usado.
    silu,
    concat!(
        "movaps xmm8, xmm0\n",
        "movaps xmm9, xmm1\n",
        "xorps xmm0, [{t} + 80]\n",
        "xorps xmm1, [{t} + 80]\n",
        exp4!("xmm0"),
        exp4!("xmm1"),
        "addps xmm0, [{t} + 96]\n",
        "addps xmm1, [{t} + 96]\n",
        "divps xmm8, xmm0\n",
        "divps xmm9, xmm1\n",
        "movups [{y}], xmm8\n",
        "movups [{y} + 16], xmm9\n",
    )
);

unary!(
    /// `y = e^(y - a)`; devolve a soma dos resultados.
    exp,
    concat!(
        "subps xmm0, xmm15\n",
        "subps xmm1, xmm15\n",
        exp4!("xmm0"),
        exp4!("xmm1"),
        "movups [{y}], xmm0\n",
        "movups [{y} + 16], xmm1\n",
        "addps xmm13, xmm0\n",
        "addps xmm14, xmm1\n",
    )
);
