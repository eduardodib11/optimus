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

/// Uma rede que entrega um só evento, o do `netd` antes de conectar.
struct UmEvento(Option<[u8; 2]>);

impl Net for UmEvento {
    fn pop(&mut self, buf: &mut [u8]) -> Result<Option<(u16, usize)>, Broken> {
        Ok(self.0.take().map(|e| {
            buf[..2].copy_from_slice(&e);
            (EVENT, 2)
        }))
    }

    fn push(&mut self, _data: &[u8]) -> bool {
        true
    }
}

struct Mudo;

impl App for Mudo {
    fn pop(&mut self, _buf: &mut [u8]) -> Result<Option<(u16, usize)>, Broken> {
        Ok(None)
    }

    fn fits(&mut self, _len: usize) -> bool {
        true
    }

    fn push(&mut self, _kind: u16, _data: &[u8]) -> bool {
        true
    }
}

#[test]
fn falha_de_nome_tem_o_proprio_motivo() {
    static VAZIO: [u8; 4] = [0; 4];
    // `netd`: 1 recusada; 5 nome não resolveu; 6 rebinding; 7 DNS seguro fora.
    for (arg, motivo) in [
        (1, code::NET),
        (5, code::NAME),
        (6, code::NAME),
        (7, code::NAME),
    ] {
        let params = Params {
            name: ox509::verify::ServerName::Dns("exemplo.com"),
            anchors: ox509::verify::Anchors::parse(&VAZIO[..0]).unwrap(),
            now: 0,
            pin: Some([0; 32]),
            ocsp: OcspPolicy::Opportunistic,
        };
        let mut s = Session::new(&params, 0, &mut |b| b.fill(7));
        s.step(1, &mut UmEvento(Some([net_event::ERROR, arg])), &mut Mudo);
        assert_eq!(s.code(), motivo, "argumento {arg}");
    }
}
