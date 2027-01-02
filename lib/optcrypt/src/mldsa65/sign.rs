//! Geração de chaves e assinatura ML-DSA-65 (FIPS 204, algoritmos 1, 2, 6
//! e 7), só para ferramentas de host e testes: feature `assinar`.
//!
//! A chave secreta guardada é a semente de 32 bytes. A aritmética sobre
//! segredos não tem divisão nem ramo; as rejeições do laço de assinatura
//! dependem de valores que a FIPS 204 permite revelar.

use super::{
    BETA, CT_LEN, D, GAMMA1, GAMMA2, HINT_LEN, K, L, N, OMEGA, PUBLIC_LEN, Poly, Q, SIG_LEN,
    T1_BITS, T1_POLY, W1_POLY, Z_BITS, Z_POLY, add, csub, decompose, expand_a, message_rep_pure,
    mul, mul_acc, norm_below, ntt, ntt_inv, pack, public_hash, sample_in_ball, sub, unpack,
};
use crate::secret::{Secret, wipe};
use crate::sha3::{Shake256, shake256};

/// Bytes da semente (a chave secreta).
pub const SEED_LEN: usize = 32;
/// Maior módulo dos coeficientes secretos.
const ETA: u32 = 4;

/// Par de chaves expandido. Zerado ao sair de escopo.
pub struct SigningKey {
    pub(super) public: [u8; PUBLIC_LEN],
    pub(super) key: [u8; 32],
    pub(super) tr: [u8; 64],
    pub(super) s1: [Poly; L],
    pub(super) s2: [Poly; K],
    pub(super) t0: [Poly; K],
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        wipe(&mut self.key);
        wipe_polys(&mut self.s1);
        wipe_polys(&mut self.s2);
        wipe_polys(&mut self.t0);
    }
}

fn wipe_polys(p: &mut [Poly]) {
    for f in p.iter_mut() {
        f.fill(0);
    }
    core::hint::black_box(p);
}

/// `(t1, t0)` com `t = t1·2^d + t0 mod q` e `-2^(d-1) < t0 <= 2^(d-1)`.
pub(super) fn power2round(t: u32) -> (u32, u32) {
    let t1 = (t + (1 << (D - 1)) - 1) >> D;
    (t1, sub(t, t1 << D))
}

/// Polinômio com coeficientes em `[-η, η]` (algoritmo 31).
fn sample_bounded(rho: &[u8], n: u8) -> Poly {
    let mut x = Shake256::new();
    x.update(rho);
    x.update(&[n, 0]);
    let mut w = [0u32; N];
    let mut j = 0;
    while j < N {
        let mut b = [0u8];
        x.squeeze(&mut b);
        for v in [b[0] & 15, b[0] >> 4].map(u32::from) {
            if v <= 2 * ETA && j < N {
                w[j] = sub(ETA, v);
                j += 1;
            }
        }
    }
    w
}

/// Máscara `y` (algoritmo 34).
fn expand_mask(rho: &[u8; 64], n: u16) -> Poly {
    let mut b = [0u8; Z_POLY];
    shake256(&[rho, &n.to_le_bytes()], &mut b);
    let y = unpack(&b, Z_BITS, |v| csub(GAMMA1 + Q - v));
    wipe(&mut b);
    y
}

/// `f ∘ g` da NTT de volta à forma normal.
fn product(f: &Poly, g: &Poly) -> Poly {
    let mut p = [0u32; N];
    for ((r, x), y) in p.iter_mut().zip(f).zip(g) {
        *r = mul(*x, *y);
    }
    ntt_inv(&mut p);
    p
}

#[allow(clippy::large_stack_arrays, reason = "30 KiB, só na pilha do host")]
fn expand_matrix(rho: &[u8]) -> [[Poly; L]; K] {
    let mut a = [[[0u32; N]; L]; K];
    for (r, row) in (0u8..).zip(&mut a) {
        for (s, p) in (0u8..).zip(row) {
            *p = expand_a(rho, r, s);
        }
    }
    a
}

impl SigningKey {
    /// Expande a semente (algoritmo 6).
    #[must_use]
    pub fn from_seed(seed: &Secret<SEED_LEN>) -> Self {
        let mut h = [0u8; 128];
        #[allow(clippy::cast_possible_truncation, reason = "K e L < 256")]
        shake256(&[seed.expose(), &[K as u8, L as u8]], &mut h);
        let (rho, rest) = h.split_at(32);
        let (secret, key) = rest.split_at(64);
        let mut k = Self {
            public: [0; PUBLIC_LEN],
            key: [0; 32],
            tr: [0; 64],
            s1: [[0; N]; L],
            s2: [[0; N]; K],
            t0: [[0; N]; K],
        };
        k.key.copy_from_slice(key);
        for (n, p) in (0u8..).zip(k.s1.iter_mut().chain(&mut k.s2)) {
            *p = sample_bounded(secret, n);
        }
        let mut s1 = k.s1;
        s1.iter_mut().for_each(ntt);
        let (out_rho, out_t1) = k.public.split_at_mut(32);
        out_rho.copy_from_slice(rho);
        for (i, row) in expand_matrix(rho).iter().enumerate() {
            // t = Â∘s1 + s2
            let mut t = [0u32; N];
            for (a, s) in row.iter().zip(&s1) {
                mul_acc(&mut t, a, s);
            }
            ntt_inv(&mut t);
            for (j, x) in t.iter_mut().enumerate() {
                (*x, k.t0[i][j]) = power2round(add(*x, k.s2[i][j]));
            }
            let out = &mut out_t1[T1_POLY * i..T1_POLY * (i + 1)];
            pack(&t, T1_BITS, |x| x, out);
        }
        k.tr = public_hash(&k.public);
        wipe_polys(&mut s1);
        wipe(&mut h);
        k
    }

    /// A chave pública.
    #[must_use]
    pub const fn public_key(&self) -> &[u8; PUBLIC_LEN] {
        &self.public
    }

    /// Assina `msg` com o contexto `ctx`. `rnd` são 32 bytes aleatórios, ou
    /// zeros para a variante determinística (a mesma mensagem dá sempre a
    /// mesma assinatura, como pede uma imagem reproduzível). `None` se o
    /// contexto passar de [`super::MAX_CONTEXT`].
    #[must_use]
    pub fn sign(&self, ctx: &[u8], msg: &[u8], rnd: &[u8; 32]) -> Option<[u8; SIG_LEN]> {
        let mu = message_rep_pure(&self.tr, ctx, msg)?;
        let a = expand_matrix(&self.public[..32]);
        let (mut s1, mut s2, mut t0) = (self.s1, self.s2, self.t0);
        s1.iter_mut().chain(&mut s2).chain(&mut t0).for_each(ntt);
        let mut rho = [0u8; 64];
        shake256(&[&self.key, rnd, &mu], &mut rho);
        let mut kappa = 0u16;
        let sig = loop {
            if let Some(sig) = attempt(&a, &s1, &s2, &t0, &mu, &rho, kappa) {
                break sig;
            }
            #[allow(clippy::cast_possible_truncation, reason = "L = 5")]
            {
                kappa += L as u16;
            }
        };
        wipe_polys(&mut s1);
        wipe_polys(&mut s2);
        wipe_polys(&mut t0);
        wipe(&mut rho);
        Some(sig)
    }
}

/// Uma volta do laço do algoritmo 7; `None` se a tentativa é rejeitada.
fn attempt(
    a: &[[Poly; L]; K],
    s1: &[Poly; L],
    s2: &[Poly; K],
    t0: &[Poly; K],
    mu: &[u8; 64],
    rho: &[u8; 64],
    kappa: u16,
) -> Option<[u8; SIG_LEN]> {
    let mut y = [[0u32; N]; L];
    for (n, p) in (kappa..).zip(&mut y) {
        *p = expand_mask(rho, n);
    }
    let mut y_ntt = y;
    y_ntt.iter_mut().for_each(ntt);
    let mut w = [[0u32; N]; K];
    let mut h = Shake256::new();
    h.update(mu);
    for (wi, row) in w.iter_mut().zip(a) {
        for (p, q) in row.iter().zip(&y_ntt) {
            mul_acc(wi, p, q);
        }
        ntt_inv(wi);
        let mut w1 = [0u8; W1_POLY];
        pack(wi, 4, |x| decompose(x).0, &mut w1);
        h.update(&w1);
    }
    let mut sig = [0u8; SIG_LEN];
    let (ct, rest) = sig.split_at_mut(CT_LEN);
    let (z_out, hint) = rest.split_at_mut(Z_POLY * L);
    h.squeeze(ct);
    let mut c = sample_in_ball(ct);
    ntt(&mut c);

    let mut ok = true;
    for ((yi, si), out) in y.iter_mut().zip(s1).zip(z_out.chunks_exact_mut(Z_POLY)) {
        // z = y + c·s1
        let cs1 = product(&c, si);
        for (x, d) in yi.iter_mut().zip(&cs1) {
            *x = add(*x, *d);
        }
        ok &= norm_below(yi, GAMMA1 - BETA);
        pack(yi, Z_BITS, |x| sub(GAMMA1, x), out);
    }
    for (wi, si) in w.iter_mut().zip(s2) {
        // r0 = LowBits(w - c·s2)
        let cs2 = product(&c, si);
        for (x, d) in wi.iter_mut().zip(&cs2) {
            *x = sub(*x, *d);
            ok &= decompose(*x).1.unsigned_abs() < GAMMA2 - BETA;
        }
    }
    wipe_polys(&mut y);
    wipe_polys(&mut y_ntt);
    // Só daqui para a frente `z` e `w - c·s2` podem aparecer.
    if !ok {
        wipe_polys(&mut w);
        return None;
    }
    write_hints(&w, &c, t0, hint)?;
    Some(sig)
}

/// `MakeHint` e a codificação das dicas (algoritmos 39 e 20). `None` se
/// `c·t0` for grande demais ou passar de `ω` dicas.
fn write_hints(w: &[Poly; K], c: &Poly, t0: &[Poly; K], out: &mut [u8]) -> Option<()> {
    debug_assert_eq!(out.len(), HINT_LEN);
    let (pos, ends) = out.split_at_mut(OMEGA);
    let mut n = 0;
    for ((wi, ti), end) in w.iter().zip(t0).zip(ends) {
        let ct0 = product(c, ti);
        if !norm_below(&ct0, GAMMA2) {
            return None;
        }
        for (j, (x, d)) in (0u8..=255).zip(wi.iter().zip(&ct0)) {
            if decompose(add(*x, *d)).0 != decompose(*x).0 {
                *pos.get_mut(n)? = j;
                n += 1;
            }
        }
        *end = u8::try_from(n).ok()?;
    }
    Some(())
}
