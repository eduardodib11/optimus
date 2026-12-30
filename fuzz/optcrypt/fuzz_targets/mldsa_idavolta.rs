//! Ida e volta do ML-DSA-65 (T-551): semente, contexto e mensagem quaisquer
//! dão uma assinatura que confere, e que não confere com um bit trocado.

#![no_main]

use libfuzzer_sys::fuzz_target;
use optcrypt::mldsa65::sign::SigningKey;
use optcrypt::mldsa65::{MAX_CONTEXT, SIG_LEN, verify};
use optcrypt::secret::Secret;

fuzz_target!(|dados: &[u8]| {
    // 32 bytes de semente, 2 do bit a trocar, 1 do tamanho do contexto.
    let Some((cab, resto)) = dados.split_first_chunk::<35>() else {
        return;
    };
    let mut semente = [0; 32];
    semente.copy_from_slice(&cab[..32]);
    let (ctx, msg) = resto.split_at(usize::from(cab[34]).min(resto.len()));
    let k = SigningKey::from_seed(&Secret::take(&mut semente));
    let mut sig = k.sign(ctx, msg, &[0; 32]).unwrap();
    assert!(verify(k.public_key(), ctx, msg, &sig));
    let bit = usize::from(u16::from_le_bytes([cab[32], cab[33]])) % (8 * SIG_LEN);
    sig[bit / 8] ^= 1 << (bit % 8);
    assert!(!verify(k.public_key(), ctx, msg, &sig));
    let longo = [0; MAX_CONTEXT + 1];
    assert!(k.sign(&longo, msg, &[0; 32]).is_none());
});
