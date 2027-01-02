//! Assinatura e chave pública ML-DSA-65 hostis (T-551).
//!
//! A semente é a assinatura certa de `MENSAGEM`. O que o fuzzer muda nela
//! tem de ser recusado: aceitar outra seria uma forja, ou uma segunda
//! codificação da mesma assinatura.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use optcrypt::mldsa65::sign::SigningKey;
use optcrypt::mldsa65::{PUBLIC_LEN, SIG_LEN, verify};
use optcrypt::secret::Secret;

const CONTEXTO: &[u8] = b"fuzz";
const MENSAGEM: &[u8] = b"optimus";

static CERTA: LazyLock<([u8; PUBLIC_LEN], [u8; SIG_LEN])> = LazyLock::new(|| {
    let k = SigningKey::from_seed(&Secret::take(&mut [7; 32]));
    let sig = k.sign(CONTEXTO, MENSAGEM, &[0; 32]).unwrap();
    assert!(verify(k.public_key(), CONTEXTO, MENSAGEM, &sig));
    (*k.public_key(), sig)
});

fuzz_target!(|dados: &[u8]| {
    let (pk, certa) = &*CERTA;
    // O que falta na entrada vem da assinatura certa.
    let n = dados.len().min(SIG_LEN);
    let mut sig = *certa;
    sig[..n].copy_from_slice(&dados[..n]);
    assert_eq!(verify(pk, CONTEXTO, MENSAGEM, &sig), sig == *certa);
    // O que sobra troca o começo da chave pública.
    let resto = &dados[n..];
    let n = resto.len().min(PUBLIC_LEN);
    let mut outra = *pk;
    outra[..n].copy_from_slice(&resto[..n]);
    if outra != *pk {
        assert!(!verify(&outra, CONTEXTO, MENSAGEM, &sig));
    }
});
