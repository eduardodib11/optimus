use super::*;
use optcrypt::{ed25519, secret::Secret};

fn manifest() -> Manifest<'static> {
    Manifest {
        gguf_blake3: [9; 32],
        gguf_len: 100,
        min_ram_mib: 512,
        name: "sintetico",
        arch: "granite",
        quant: "misto",
        license: "Apache-2.0",
        evals: "",
    }
}

fn encoded() -> ([u8; MAX_MANIFEST], usize) {
    let mut b = [0; MAX_MANIFEST];
    let n = manifest().encode(&mut b).unwrap();
    (b, n)
}

fn header() -> Header {
    Header::new(encoded().1, 100, SIG_ED25519_LEN).unwrap()
}

#[test]
fn manifest_round_trip() {
    let (b, n) = encoded();
    assert_eq!(Manifest::parse(&b[..n]), Ok(manifest()));
}

#[test]
fn manifest_truncated_or_with_leftover_is_refused() {
    let (b, n) = encoded();
    for cut in 0..n {
        assert!(Manifest::parse(&b[..cut]).is_err(), "cortado em {cut}");
    }
    assert!(Manifest::parse(&b[..=n]).is_err());
}

#[test]
fn header_round_trip_and_gguf_aligned() {
    let h = header();
    assert_eq!(h.gguf_off, GGUF_ALIGN);
    assert_eq!(Header::parse(&h.encode(), h.file_len()), Ok(h));
}

#[test]
fn header_refuses_bad_sizes() {
    let h = header();
    let ok = h.encode();
    assert_eq!(Header::parse(&ok, h.file_len() - 1), Err(Error::Size));
    assert_eq!(Header::parse(&ok, h.file_len() + 1), Err(Error::Size));
    // Campo adulterado é recusado. O tamanho do manifesto (byte 8) não muda
    // o do arquivo: quem pega é a assinatura.
    for at in [0, 4, 6, 12, 16, 24, 32, 40, 44, 63] {
        let mut b = ok;
        b[at] ^= 1;
        assert!(Header::parse(&b, h.file_len()).is_err(), "byte {at}");
    }
    // Comprimento enorme não estoura a conta.
    let mut b = ok;
    b[24..32].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(Header::parse(&b, h.file_len()).is_err());
}

#[test]
fn signature_of_trusted_key_only_in_development() {
    let sk = Secret::take(&mut [1u8; 32]);
    let pk = ed25519::public_key(&sk);
    let (b, n) = encoded();
    let man = &b[..n];
    let sig = sign(&sk, man).unwrap();
    assert_eq!(verify(man, &sig, &[pk], Policy::Development), Ok(()));
    // ADR 0084, item 6: só Ed25519 não vale para release.
    assert_eq!(
        verify(man, &sig, &[pk], Policy::Release),
        Err(Error::HybridRequired)
    );
    assert_eq!(
        verify(man, &sig, &[[0; 32]], Policy::Development),
        Err(Error::Signature)
    );
    let mut other = b;
    other[0] ^= 1;
    assert_eq!(
        verify(&other[..n], &sig, &[pk], Policy::Development),
        Err(Error::Signature)
    );
    for cut in 0..sig.len() {
        assert!(verify(man, &sig[..cut], &[pk], Policy::Development).is_err());
    }
}
