use super::*;

#[test]
fn pin_em_hexadecimal() {
    let hex = "00ff10Ab".repeat(8);
    let pin = parse_pin(&hex).unwrap();
    assert_eq!(&pin[..4], &[0x00, 0xff, 0x10, 0xab]);
    assert_eq!(pin[28..], pin[..4]);
}

#[test]
fn pin_invalido() {
    assert_eq!(parse_pin(""), None);
    assert_eq!(parse_pin(&"0".repeat(63)), None);
    assert_eq!(parse_pin(&"0".repeat(65)), None);
    assert_eq!(parse_pin(&"g".repeat(64)), None);
}

#[test]
fn codigos_de_falha_sao_grossos() {
    use ox509::verify::VerifyError;
    assert_eq!(code_of(Error::Tls12Only), code::TLS12_ONLY);
    assert_eq!(code_of(Error::PeerAlert(70)), code::TLS12_ONLY);
    assert_eq!(code_of(Error::HandshakeFailure), code::NO_COMMON);
    assert_eq!(code_of(Error::Revoked), code::REVOCATION);
    assert_eq!(code_of(Error::StapleRequired), code::REVOCATION);
    assert_eq!(
        code_of(Error::Certificate(VerifyError::Expired)),
        code::CLOCK
    );
    assert_eq!(
        code_of(Error::Certificate(VerifyError::NameMismatch)),
        code::CERTIFICATE
    );
    assert_eq!(code_of(Error::BadCertificate), code::CERTIFICATE);
    // Falhas de cifra e de assinatura não dizem o motivo (ADR 0070, item 11).
    for e in [
        Error::BadRecordMac,
        Error::DecryptError,
        Error::Decode,
        Error::Internal,
    ] {
        assert_eq!(code_of(e), code::OTHER, "{e:?}");
    }
}
