//! ML-DSA-65 (FIPS 204): a metade pós-quântica da assinatura dupla do
//! sistema (ADR 0018), usada na imagem A/B (ADR 0057, item 3).
//!
//! A imagem só verifica. A assinatura (módulo `sign`) é de ferramenta de host e
//! fica atrás da feature `assinar`, que não compila para os alvos do
//! Optimus.
//!
//! A verificação trabalha com dados públicos, sem alocar, e cabe em 16 KiB
//! de pilha (a matriz é gerada polinômio a polinômio), porque roda também
//! no `optboot`. A aritmética não tem `%` nem ramo sobre coeficientes, para
//! servir igual à assinatura.
//!
//! É a versão "pura" do esquema, com contexto de até 255 bytes; a que
//! assina um resumo (HashML-DSA) não existe aqui.

#![allow(clippy::many_single_char_names, reason = "notação da FIPS 204")]

use crate::sha3::{Shake128, Shake256, shake256};

#[cfg(all(feature = "assinar", any(target_os = "none", target_os = "uefi")))]
compile_error!("a feature `assinar` é só de ferramenta de host: a imagem não assina");

#[cfg(any(test, feature = "assinar"))]
pub mod sign;

const N: usize = 256;
const Q: u32 = 8_380_417;
const K: usize = 6;
const L: usize = 5;
/// Bits de `t` que ficam fora da chave pública.
const D: u32 = 13;
/// Coeficientes ±1 do desafio.
const TAU: usize = 49;
/// `τ·η`.
const BETA: u32 = 196;
const GAMMA1: u32 = 1 << 19;
const GAMMA2: u32 = (Q - 1) / 32;
/// Máximo de dicas numa assinatura.
const OMEGA: usize = 55;
/// Bytes de `c~`.
const CT_LEN: usize = 48;
/// Bits de um coeficiente de `z`, e bytes do polinômio.
const Z_BITS: u32 = 20;
const Z_POLY: usize = 32 * Z_BITS as usize;
/// Bits de um coeficiente de `t1`, e bytes do polinômio.
const T1_BITS: u32 = 10;
const T1_POLY: usize = 32 * T1_BITS as usize;
/// Bytes de um polinômio de `w1` (4 bits por coeficiente).
const W1_POLY: usize = 128;
const HINT_LEN: usize = OMEGA + K;

/// Bytes da chave pública.
pub const PUBLIC_LEN: usize = 32 + T1_POLY * K;
/// Bytes da assinatura.
pub const SIG_LEN: usize = CT_LEN + Z_POLY * L + HINT_LEN;
/// Maior contexto, em bytes.
pub const MAX_CONTEXT: usize = 255;

/// Coeficientes sempre em `[0, q)`.
type Poly = [u32; N];

// --- Aritmética mod q ---------------------------------------------------

/// `r mod q` para `r < 2q`, sem ramo.
fn csub(r: u32) -> u32 {
    let t = r.wrapping_sub(Q);
    t.wrapping_add(Q & 0u32.wrapping_sub(t >> 31))
}

/// Barrett para `x < 2^46`. O quociente aproximado fica no máximo 1 abaixo
/// do certo: perde menos de 2^22/q ≈ 0,5 no primeiro deslocamento, 0,25 na
/// constante e 1 no último.
#[allow(clippy::cast_possible_truncation, reason = "resto < 2q")]
fn reduce(x: u64) -> u32 {
    /// `floor(2^48 / q)`.
    const M: u64 = (1 << 48) / Q as u64;
    let t = ((x >> 22) * M) >> 26;
    csub((x - t * u64::from(Q)) as u32)
}

fn add(a: u32, b: u32) -> u32 {
    csub(a + b)
}

fn sub(a: u32, b: u32) -> u32 {
    csub(a + Q - b)
}

fn mul(a: u32, b: u32) -> u32 {
    reduce(u64::from(a) * u64::from(b))
}

// --- NTT ----------------------------------------------------------------

/// `ζ^BitRev8(i)` com ζ = 1753.
#[allow(clippy::cast_possible_truncation, reason = "resto < q")]
const ZETAS: [u32; N] = {
    let mut z = [0; N];
    let mut p = 1u64;
    let mut e = 0u8;
    loop {
        z[e.reverse_bits() as usize] = p as u32;
        p = p * 1753 % Q as u64;
        if e == 255 {
            break z;
        }
        e += 1;
    }
};

/// Algoritmo 41.
fn ntt(w: &mut Poly) {
    let mut m = 0;
    let mut len = 128;
    while len >= 1 {
        for start in (0..N).step_by(2 * len) {
            m += 1;
            for j in start..start + len {
                let t = mul(ZETAS[m], w[j + len]);
                w[j + len] = sub(w[j], t);
                w[j] = add(w[j], t);
            }
        }
        len /= 2;
    }
}

/// Algoritmo 42 (inclui o fator 256⁻¹ = 8347681).
fn ntt_inv(w: &mut Poly) {
    let mut m = N;
    let mut len = 1;
    while len < N {
        for start in (0..N).step_by(2 * len) {
            m -= 1;
            for j in start..start + len {
                let t = w[j];
                w[j] = add(t, w[j + len]);
                w[j + len] = mul(ZETAS[m], sub(w[j + len], t));
            }
        }
        len *= 2;
    }
    for x in w.iter_mut() {
        *x = mul(*x, 8_347_681);
    }
}

/// `acc += f ∘ g` no domínio da NTT.
fn mul_acc(acc: &mut Poly, f: &Poly, g: &Poly) {
    for ((a, x), y) in acc.iter_mut().zip(f).zip(g) {
        *a = add(*a, mul(*x, *y));
    }
}

// --- Codificação (algoritmos 16 a 21) -------------------------------------

/// Lê `N` valores de `d` bits e passa cada um por `f`.
fn unpack(b: &[u8], d: u32, f: impl Fn(u32) -> u32) -> Poly {
    debug_assert_eq!(b.len(), 32 * d as usize);
    let mut w = [0u32; N];
    let (mut acc, mut bits, mut i) = (0u32, 0u32, 0);
    for &byte in b {
        acc |= u32::from(byte) << bits;
        bits += 8;
        while bits >= d {
            w[i] = f(acc & ((1 << d) - 1));
            acc >>= d;
            bits -= d;
            i += 1;
        }
    }
    w
}

/// Escreve `f(coeficiente)`, de `d` bits, para cada coeficiente.
#[allow(clippy::cast_possible_truncation, reason = "byte baixo do acumulador")]
fn pack(w: &Poly, d: u32, f: impl Fn(u32) -> u32, out: &mut [u8]) {
    debug_assert_eq!(out.len(), 32 * d as usize);
    let (mut acc, mut bits, mut j) = (0u32, 0u32, 0);
    for &x in w {
        acc |= f(x) << bits;
        bits += d;
        while bits >= 8 {
            out[j] = acc as u8;
            acc >>= 8;
            bits -= 8;
            j += 1;
        }
    }
}

/// Dicas já conferidas (algoritmo 21): posições em ordem crescente por
/// polinômio, seguidas dos `K` limites. Só há uma codificação para cada
/// conjunto de dicas; qualquer outra é recusada.
struct Hint<'a>(&'a [u8; HINT_LEN]);

impl<'a> Hint<'a> {
    fn decode(y: &'a [u8; HINT_LEN]) -> Option<Self> {
        let (pos, ends) = y.split_at(OMEGA);
        let mut start = 0;
        for &end in ends {
            let row = pos.get(start..usize::from(end))?;
            if row.windows(2).any(|p| p[0] >= p[1]) {
                return None;
            }
            start = usize::from(end);
        }
        pos[start..].iter().all(|&x| x == 0).then_some(Self(y))
    }

    /// As dicas do polinômio `i`.
    fn row(&self, i: usize) -> [bool; N] {
        let end = |i: usize| usize::from(self.0[OMEGA + i]);
        let start = if i == 0 { 0 } else { end(i - 1) };
        let mut h = [false; N];
        for &j in &self.0[start..end(i)] {
            h[usize::from(j)] = true;
        }
        h
    }
}

// --- Amostragem (algoritmos 29 e 30) --------------------------------------

/// Coeficiente `[r][s]` da matriz Â, já na NTT. Rejeição sobre dados
/// públicos.
fn expand_a(rho: &[u8], r: u8, s: u8) -> Poly {
    let mut x = Shake128::new();
    x.update(rho);
    x.update(&[s, r]);
    let mut w = [0u32; N];
    let mut j = 0;
    let mut buf = [0u8; 168];
    while j < N {
        x.squeeze(&mut buf);
        for b in buf.chunks_exact(3) {
            let v = u32::from_le_bytes([b[0], b[1], b[2] & 0x7f, 0]);
            if v < Q && j < N {
                w[j] = v;
                j += 1;
            }
        }
    }
    w
}

/// O desafio: `τ` coeficientes ±1 e o resto zero.
fn sample_in_ball(ct: &[u8]) -> Poly {
    let mut x = Shake256::new();
    x.update(ct);
    let mut s = [0u8; 8];
    x.squeeze(&mut s);
    let mut signs = u64::from_le_bytes(s);
    let mut c = [0u32; N];
    for i in N - TAU..N {
        let j = loop {
            let mut b = [0u8];
            x.squeeze(&mut b);
            if usize::from(b[0]) <= i {
                break usize::from(b[0]);
            }
        };
        c[i] = c[j];
        c[j] = if signs & 1 == 0 { 1 } else { Q - 1 };
        signs >>= 1;
    }
    c
}

// --- Arredondamento (algoritmos 36 e 40) ----------------------------------

/// `(r1, r0)` com `r = r1·2γ2 + r0 mod q` e `-γ2 <= r0 <= γ2`, sem divisão
/// nem ramo (as constantes são as da implementação de referência; o teste
/// confere todo `r`).
#[allow(clippy::cast_possible_wrap, reason = "valores < 2^31")]
fn decompose(r: u32) -> (u32, i32) {
    let r1 = ((((r + 127) >> 7) * 1025 + (1 << 21)) >> 22) & 15;
    let r0 = r as i32 - (r1 * 2 * GAMMA2) as i32;
    let q = Q as i32;
    (r1, r0 - (((q / 2 - r0) >> 31) & q))
}

fn use_hint(r: u32, h: bool) -> u32 {
    match decompose(r) {
        (r1, _) if !h => r1,
        (r1, r0) if r0 > 0 => (r1 + 1) & 15,
        (r1, _) => r1.wrapping_sub(1) & 15,
    }
}

/// Todo coeficiente, centrado em zero, tem módulo menor que `bound`?
fn norm_below(w: &Poly, bound: u32) -> bool {
    let mut over = 0u32;
    for &x in w {
        // min(x, q - x), sem ramo.
        let neg = 0u32.wrapping_sub((Q / 2).wrapping_sub(x) >> 31);
        let abs = (x & !neg) | ((Q - x) & neg);
        over |= (bound - 1).wrapping_sub(abs) >> 31;
    }
    over == 0
}

// --- Verificação (algoritmos 3 e 8) ----------------------------------------

/// `tr = H(pk)`.
fn public_hash(pk: &[u8; PUBLIC_LEN]) -> [u8; 64] {
    let mut tr = [0u8; 64];
    shake256(&[pk], &mut tr);
    tr
}

/// `mu = H(tr ‖ M')`, com `M'` em pedaços.
fn message_rep(tr: &[u8; 64], m: &[&[u8]]) -> [u8; 64] {
    let mut x = Shake256::new();
    x.update(tr);
    for p in m {
        x.update(p);
    }
    let mut mu = [0u8; 64];
    x.squeeze(&mut mu);
    mu
}

/// `mu` da interface externa: `M' = 0 ‖ |ctx| ‖ ctx ‖ msg`. `None` se o
/// contexto passar de [`MAX_CONTEXT`].
fn message_rep_pure(tr: &[u8; 64], ctx: &[u8], msg: &[u8]) -> Option<[u8; 64]> {
    let len = u8::try_from(ctx.len()).ok()?;
    Some(message_rep(tr, &[&[0, len], ctx, msg]))
}

/// Confere `sig` de `msg` com a chave `pk` e o contexto `ctx`, que separa
/// os usos da mesma chave. Contexto maior que [`MAX_CONTEXT`] é recusado.
#[must_use]
pub fn verify(pk: &[u8; PUBLIC_LEN], ctx: &[u8], msg: &[u8], sig: &[u8; SIG_LEN]) -> bool {
    message_rep_pure(&public_hash(pk), ctx, msg).is_some_and(|mu| verify_mu(pk, &mu, sig))
}

#[allow(clippy::cast_possible_truncation, reason = "índices < K")]
fn verify_mu(pk: &[u8; PUBLIC_LEN], mu: &[u8; 64], sig: &[u8; SIG_LEN]) -> bool {
    let (rho, t1) = pk.split_at(32);
    let (ct, rest) = sig.split_at(CT_LEN);
    let Some((z_bytes, hint)) = rest.split_last_chunk::<HINT_LEN>() else {
        return false;
    };
    let Some(hint) = Hint::decode(hint) else {
        return false;
    };
    let mut z = [[0u32; N]; L];
    for (zi, b) in z.iter_mut().zip(z_bytes.chunks_exact(Z_POLY)) {
        *zi = unpack(b, Z_BITS, |v| csub(GAMMA1 + Q - v));
        if !norm_below(zi, GAMMA1 - BETA) {
            return false;
        }
        ntt(zi);
    }
    let mut minus_c = sample_in_ball(ct).map(|x| sub(0, x));
    ntt(&mut minus_c);
    let mut h = Shake256::new();
    h.update(mu);
    for (i, t1i) in t1.chunks_exact(T1_POLY).enumerate() {
        // w' = Â∘z - c∘t1·2^d
        let mut w = [0u32; N];
        for (j, zj) in z.iter().enumerate() {
            mul_acc(&mut w, &expand_a(rho, i as u8, j as u8), zj);
        }
        let mut t = unpack(t1i, T1_BITS, |v| v << D);
        ntt(&mut t);
        mul_acc(&mut w, &minus_c, &t);
        ntt_inv(&mut w);
        for (x, hx) in w.iter_mut().zip(hint.row(i)) {
            *x = use_hint(*x, hx);
        }
        let mut w1 = [0u8; W1_POLY];
        pack(&w, 4, |x| x, &mut w1);
        h.update(&w1);
    }
    let mut expected = [0u8; CT_LEN];
    h.squeeze(&mut expected);
    ct == expected
}

#[cfg(test)]
mod tests;
