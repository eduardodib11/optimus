//! Vetores do ACVP-Server (FIPS 204) e do Wycheproof, mais propriedades da
//! aritmética, dos arredondamentos e da codificação das dicas.

#![allow(clippy::cast_possible_truncation, reason = "valores dos testes cabem")]

use super::sign::{SigningKey, power2round};
use super::*;
use crate::secret::Secret;
use crate::testutil::{unhex, wycheproof};

fn arr<const L: usize>(s: &str) -> [u8; L] {
    unhex(s).try_into().unwrap()
}

fn h(b: &[u8]) -> Vec<u8> {
    crate::sha3::sha3_256(b).to_vec()
}

fn key(seed: &str) -> SigningKey {
    SigningKey::from_seed(&Secret::take(&mut arr(seed)))
}

const SK_LEN: usize = 4032;
const S_POLY: usize = 128;
const T0_POLY: usize = 416;

/// A chave expandida dos vetores (algoritmos 24 e 25). Só os testes a
/// usam: as ferramentas guardam a semente.
impl SigningKey {
    fn to_bytes(&self) -> [u8; SK_LEN] {
        let mut out = [0u8; SK_LEN];
        out[..32].copy_from_slice(&self.public_key()[..32]);
        out[32..64].copy_from_slice(&self.key);
        out[64..128].copy_from_slice(&self.tr);
        let (s, t0) = out[128..].split_at_mut(S_POLY * (K + L));
        for (p, b) in self.s1.iter().chain(&self.s2).zip(s.chunks_mut(S_POLY)) {
            pack(p, 4, |x| sub(4, x), b);
        }
        for (p, b) in self.t0.iter().zip(t0.chunks_mut(T0_POLY)) {
            pack(p, D, |x| sub(1 << (D - 1), x), b);
        }
        out
    }

    /// Sem `t1`, que a assinatura não usa.
    fn from_bytes(sk: &[u8; SK_LEN]) -> Self {
        let mut k = key(&"00".repeat(32));
        k.public[..32].copy_from_slice(&sk[..32]);
        k.key.copy_from_slice(&sk[32..64]);
        k.tr.copy_from_slice(&sk[64..128]);
        let (s, t0) = sk[128..].split_at(S_POLY * (K + L));
        for (p, b) in k.s1.iter_mut().chain(&mut k.s2).zip(s.chunks(S_POLY)) {
            *p = unpack(b, 4, |v| sub(4, v));
        }
        for (p, b) in k.t0.iter_mut().zip(t0.chunks(T0_POLY)) {
            *p = unpack(b, D, |v| sub(1 << (D - 1), v));
        }
        k
    }
}

/// Confere um arquivo convertido por `vetores/mldsa.py`; devolve quantos
/// casos viu.
fn confere(texto: &str) -> usize {
    let casos = wycheproof(texto);
    for c in &casos {
        let (id, ok) = (c.id, c.res == 'v');
        match (&c.grupo[..], &c.campos[..]) {
            (["keygen"], [seed, hpk, hsk]) => {
                let k = key(seed);
                assert_eq!(h(k.public_key()), unhex(hpk), "tc {id}");
                assert_eq!(h(&k.to_bytes()), unhex(hsk), "tc {id}");
            }
            (["siggen"], [sk, ctx, msg, rnd, hsig]) => {
                let k = SigningKey::from_bytes(&arr(sk));
                let sig = k.sign(&unhex(ctx), &unhex(msg), &arr(rnd)).unwrap();
                assert_eq!(h(&sig), unhex(hsig), "tc {id}");
            }
            (["semente"], [seed, hpk, ctx, msg, rnd, hsig]) => {
                let k = key(seed);
                let (ctx, msg) = (unhex(ctx), unhex(msg));
                assert_eq!(h(k.public_key()), unhex(hpk), "tc {id}");
                let sig = k.sign(&ctx, &msg, &arr(rnd));
                assert_eq!(sig.is_some(), ok, "tc {id}");
                if let Some(sig) = sig {
                    assert_eq!(h(&sig), unhex(hsig), "tc {id}");
                    assert!(verify(k.public_key(), &ctx, &msg, &sig), "tc {id}");
                }
            }
            // Chave ou assinatura de outro tamanho: o tipo não deixa passar.
            (["sigver", pk], [ctx, msg, sig]) => {
                let r = match (unhex(pk).try_into(), unhex(sig).try_into()) {
                    (Ok(pk), Ok(sig)) => verify(&pk, &unhex(ctx), &unhex(msg), &sig),
                    _ => false,
                };
                assert_eq!(r, ok, "tc {id}");
            }
            (["sigvermu", pk], [mu, sig]) => {
                assert_eq!(verify_mu(&arr(pk), &arr(mu), &arr(sig)), ok, "tc {id}");
            }
            (["sigverm", pk], [m, sig]) => {
                let pk = arr(pk);
                let mu = message_rep(&public_hash(&pk), &[&unhex(m)]);
                assert_eq!(verify_mu(&pk, &mu, &arr(sig)), ok, "tc {id}");
            }
            _ => panic!("tc {id}: seção {}", c.grupo[0]),
        }
    }
    casos.len()
}

#[test]
fn acvp() {
    let n = confere(include_str!("../../vetores/mldsa65_acvp.txt"));
    assert_eq!(n, 65);
}

#[test]
fn wycheproof_mldsa65() {
    let n = confere(include_str!("../../vetores/mldsa65_wycheproof.txt"));
    assert_eq!(n, 132);
}

/// O conjunto inteiro, gerado por `vetores/mldsa.py ... tudo` (não cabe no
/// repositório): `MLDSA_VETORES=arq1:arq2 cargo test -p optcrypt mldsa --
/// --ignored`.
#[test]
#[ignore = "pede os arquivos completos em MLDSA_VETORES"]
fn vetores_completos() {
    for arq in std::env::var("MLDSA_VETORES").unwrap().split(':') {
        let n = confere(&std::fs::read_to_string(arq).unwrap());
        println!("{arq}: {n} casos");
    }
}

#[test]
fn barrett() {
    let q = u64::from(Q);
    let max = (q - 1) * (q - 1);
    // Em volta de cada múltiplo de q, onde o quociente aproximado erra.
    for k in (0..q).step_by(1013).chain(q - 3000..q) {
        for x in (k * q).saturating_sub(3)..=k * q + 3 {
            if x <= max {
                assert_eq!(u64::from(reduce(x)), x % q, "{x}");
            }
        }
    }
    assert_eq!(u64::from(reduce(max)), max % q);
}

#[test]
fn ntt_ida_e_volta_e_produto() {
    let mut f = [0u32; N];
    let mut g = [0u32; N];
    for i in 0..N {
        f[i] = (i as u32 * 1_000_003 + 7) % Q;
        g[i] = (i as u32 * 77_777 + Q - 5) % Q;
    }
    // Produto em Z_q[X]/(X^256 + 1), pela definição.
    let mut certo = [0u64; N];
    for (i, x) in f.iter().enumerate() {
        for (j, y) in g.iter().enumerate() {
            let p = u64::from(*x) * u64::from(*y) % u64::from(Q);
            let k = (i + j) % N;
            let p = if i + j < N { p } else { u64::from(Q) - p };
            certo[k] = (certo[k] + p) % u64::from(Q);
        }
    }
    let ida = f;
    ntt(&mut f);
    let mut volta = f;
    ntt_inv(&mut volta);
    assert_eq!(volta, ida);
    ntt(&mut g);
    let mut p = [0u32; N];
    mul_acc(&mut p, &f, &g);
    ntt_inv(&mut p);
    assert_eq!(p.map(u64::from), certo);
}

/// Algoritmos 35, 36 e 40 pela definição, para todo `r` em `[0, q)`.
#[test]
fn arredondamentos_para_todo_r() {
    let q = i64::from(Q);
    let alfa = 2 * i64::from(GAMMA2);
    for r in 0..Q {
        let rp = i64::from(r);
        let mut r0 = rp % alfa;
        if r0 > alfa / 2 {
            r0 -= alfa;
        }
        let mut r1 = (rp - r0) / alfa;
        if rp - r0 == q - 1 {
            r1 = 0;
            r0 -= 1;
        }
        let (a1, a0) = decompose(r);
        assert_eq!((i64::from(a1), i64::from(a0)), (r1, r0), "{r}");
        assert_eq!(use_hint(r, false), a1);
        let passo = if r0 > 0 { 1 } else { -1 };
        assert_eq!(
            i64::from(use_hint(r, true)),
            (r1 + passo).rem_euclid(16),
            "{r}"
        );
        let (t1, t0) = power2round(r);
        let t0 = if t0 > Q / 2 {
            i64::from(t0) - q
        } else {
            i64::from(t0)
        };
        assert_eq!(i64::from(t1) * 8192 + t0, rp, "{r}");
        assert!(-4096 < t0 && t0 <= 4096, "{r}");
    }
}

#[test]
fn norma() {
    let com = |x: u32| {
        let mut f = [0u32; N];
        f[N - 1] = x;
        f
    };
    for x in [0, 1, 99, Q - 1, Q - 99] {
        assert!(norm_below(&com(x), 100), "{x}");
    }
    for x in [100, 101, Q / 2, Q / 2 + 1, Q - 101, Q - 100] {
        assert!(!norm_below(&com(x), 100), "{x}");
    }
}

/// Toda troca de um byte da assinatura, da mensagem ou do contexto é
/// recusada: a codificação é única, então nem as dicas têm folga.
#[test]
fn um_byte_trocado_e_recusado() {
    let k = key(&"07".repeat(32));
    let pk = k.public_key();
    let sig = k.sign(b"osi", b"manifesto", &[0; 32]).unwrap();
    assert!(verify(pk, b"osi", b"manifesto", &sig));
    assert!(!verify(pk, b"osj", b"manifesto", &sig));
    assert!(!verify(pk, b"", b"manifesto", &sig));
    assert!(!verify(pk, b"osi", b"manifestO", &sig));
    // O contexto não se confunde com o começo da mensagem.
    assert!(!verify(pk, b"os", b"imanifesto", &sig));
    let fim = SIG_LEN - HINT_LEN;
    for i in (0..CT_LEN)
        .chain((CT_LEN..fim).step_by(37))
        .chain(fim..SIG_LEN)
    {
        let mut ruim = sig;
        ruim[i] ^= 1;
        assert!(!verify(pk, b"osi", b"manifesto", &ruim), "byte {i}");
    }
    for i in (0..PUBLIC_LEN).step_by(97) {
        let mut outra = *pk;
        outra[i] ^= 1;
        assert!(!verify(&outra, b"osi", b"manifesto", &sig), "byte {i}");
    }
}

#[test]
fn contexto_no_limite() {
    let k = key(&"01".repeat(32));
    let sig = k.sign(&[9; 255], b"m", &[0; 32]).unwrap();
    assert!(verify(k.public_key(), &[9; 255], b"m", &sig));
    assert!(k.sign(&[9; 256], b"m", &[0; 32]).is_none());
    assert!(!verify(k.public_key(), &[9; 256], b"m", &sig));
}

/// Codificação da dica (algoritmo 21) sem passar pela assinatura.
#[test]
fn dicas_canonicas() {
    // Posições 3 e 9 no polinômio 0, 9 no 2 e 200 no 5.
    let mut y = [0u8; HINT_LEN];
    y[..4].copy_from_slice(&[3, 9, 9, 200]);
    y[OMEGA..].copy_from_slice(&[2, 2, 3, 3, 3, 4]);
    let hint = Hint::decode(&y).unwrap();
    let mut certo = [[false; N]; K];
    for (i, j) in [(0, 3), (0, 9), (2, 9), (5, 200)] {
        certo[i][j] = true;
    }
    for (i, linha) in certo.iter().enumerate() {
        assert_eq!(hint.row(i), *linha, "linha {i}");
    }
    for (onde, valor, motivo) in [
        (1, 3, "posição repetida"),
        (1, 2, "ordem decrescente"),
        (4, 1, "sobra diferente de zero"),
        (OMEGA + 1, 1, "limite que volta"),
        (OMEGA + 5, 56, "mais de ω dicas"),
        (OMEGA + 5, 255, "limite fora do vetor"),
    ] {
        let mut ruim = y;
        ruim[onde] = valor;
        assert!(Hint::decode(&ruim).is_none(), "{motivo}");
    }
    assert!(Hint::decode(&[0; HINT_LEN]).is_some());
}
