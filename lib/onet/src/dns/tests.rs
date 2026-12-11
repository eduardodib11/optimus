extern crate std;

use std::vec::Vec;

use super::*;

fn name(t: &str) -> Name {
    Name::new(t.as_bytes()).unwrap()
}

/// Resposta com a pergunta de `q` e os registros dados (já codificados).
fn reply(id: u16, flags: u16, q: &str, answers: &[Vec<u8>]) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend(id.to_be_bytes());
    m.extend(flags.to_be_bytes());
    m.extend(1u16.to_be_bytes());
    m.extend(u16::try_from(answers.len()).unwrap().to_be_bytes());
    m.extend([0u8; 4]);
    for l in q.split('.') {
        m.push(u8::try_from(l.len()).unwrap());
        m.extend(l.bytes());
    }
    m.push(0);
    m.extend(1u16.to_be_bytes());
    m.extend(1u16.to_be_bytes());
    for a in answers {
        m.extend(a);
    }
    m
}

/// Registro com nome por ponteiro para a pergunta (offset 12).
fn rr(ty: u16, ttl: u32, rdata: &[u8]) -> Vec<u8> {
    let mut r = vec![0xC0, 12];
    r.extend(ty.to_be_bytes());
    r.extend(1u16.to_be_bytes());
    r.extend(ttl.to_be_bytes());
    r.extend(u16::try_from(rdata.len()).unwrap().to_be_bytes());
    r.extend(rdata);
    r
}

const OK: u16 = 0x8180;

#[test]
fn consulta_tem_o_formato_do_rfc() {
    let mut out = [0u8; 64];
    let n = build_query(0xABCD, &name("Exemplo.com."), &mut out).unwrap();
    let want: Vec<u8> = [
        &[0xAB, 0xCD, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0][..],
        &[7],
        b"exemplo",
        &[3],
        b"com",
        &[0, 0, 1, 0, 1],
    ]
    .concat();
    assert_eq!(&out[..n], &want[..]);
    assert!(build_query(1, &name("a.b"), &mut [0u8; 10]).is_none());
}

#[test]
fn nomes_invalidos_sao_recusados() {
    for t in ["", ".", "a..b", "-.a b", "a b.com", "a/b"] {
        assert!(Name::new(t.as_bytes()).is_none(), "{t}");
    }
    assert!(Name::new(&[b'a'; 64]).is_none());
    assert!(Name::new(b"a.b.").is_some());
}

#[test]
fn resposta_com_enderecos() {
    let m = reply(
        7,
        OK,
        "exemplo.com",
        &[rr(1, 300, &[1, 2, 3, 4]), rr(1, 60, &[5, 6, 7, 8])],
    );
    match parse_response(&m, 7, &name("exemplo.com")).unwrap() {
        Reply::Addrs { addrs, n, ttl } => {
            assert_eq!((n, ttl), (2, 60));
            assert_eq!(&addrs[..2], &[[1, 2, 3, 4], [5, 6, 7, 8]]);
        }
        r => panic!("{r:?}"),
    }
}

#[test]
fn id_errado_e_ignorado() {
    let m = reply(7, OK, "exemplo.com", &[rr(1, 300, &[1, 2, 3, 4])]);
    assert_eq!(
        parse_response(&m, 8, &name("exemplo.com")),
        Err(ParseError::WrongId)
    );
}

#[test]
fn pergunta_diferente_e_recusada() {
    let m = reply(7, OK, "outro.com", &[rr(1, 300, &[1, 2, 3, 4])]);
    assert_eq!(
        parse_response(&m, 7, &name("exemplo.com")),
        Err(ParseError::QuestionMismatch)
    );
}

#[test]
fn nao_resposta_e_recusada() {
    let m = reply(7, 0x0100, "exemplo.com", &[]);
    assert_eq!(
        parse_response(&m, 7, &name("exemplo.com")),
        Err(ParseError::NotAnswer)
    );
}

#[test]
fn nxdomain_truncada_e_falha() {
    let n = name("exemplo.com");
    let m = reply(7, 0x8183, "exemplo.com", &[]);
    assert_eq!(parse_response(&m, 7, &n), Ok(Reply::NxDomain));
    let m = reply(7, 0x8380, "exemplo.com", &[]);
    assert_eq!(parse_response(&m, 7, &n), Ok(Reply::Truncated));
    let m = reply(7, 0x8182, "exemplo.com", &[]);
    assert_eq!(parse_response(&m, 7, &n), Ok(Reply::Failure(2)));
    let m = reply(7, OK, "exemplo.com", &[]);
    assert_eq!(parse_response(&m, 7, &n), Ok(Reply::NoData));
}

#[test]
fn registro_de_fora_da_cadeia_e_ignorado() {
    // Um servidor falso empurra um `A` de outro nome (envenenamento): não
    // entra, porque não está na cadeia que parte do nome pedido.
    let mut other = vec![5];
    other.extend(b"falso");
    other.push(0);
    other.extend(1u16.to_be_bytes());
    other.extend(1u16.to_be_bytes());
    other.extend(60u32.to_be_bytes());
    other.extend(4u16.to_be_bytes());
    other.extend([6, 6, 6, 6]);
    let m = reply(7, OK, "exemplo.com", &[other, rr(1, 300, &[1, 2, 3, 4])]);
    match parse_response(&m, 7, &name("exemplo.com")).unwrap() {
        Reply::Addrs { addrs, n, .. } => assert_eq!((n, addrs[0]), (1, [1, 2, 3, 4])),
        r => panic!("{r:?}"),
    }
}

#[test]
fn cname_e_seguido() {
    // exemplo.com CNAME www.exemplo.com; www.exemplo.com A 9.9.9.9
    let mut target = vec![3];
    target.extend(b"www");
    target.extend([0xC0, 12]);
    let cname = rr(5, 120, &target);
    let mut a = vec![3];
    a.extend(b"www");
    a.extend([0xC0, 12]);
    a.extend(1u16.to_be_bytes());
    a.extend(1u16.to_be_bytes());
    a.extend(500u32.to_be_bytes());
    a.extend(4u16.to_be_bytes());
    a.extend([9, 9, 9, 9]);
    let m = reply(7, OK, "exemplo.com", &[cname, a]);
    match parse_response(&m, 7, &name("exemplo.com")).unwrap() {
        Reply::Addrs { addrs, n, ttl } => assert_eq!((n, addrs[0], ttl), (1, [9, 9, 9, 9], 120)),
        r => panic!("{r:?}"),
    }
}

#[test]
fn ponteiro_para_frente_ou_em_laco_e_malformado() {
    let n = name("exemplo.com");
    let mut m = reply(7, OK, "exemplo.com", &[rr(1, 1, &[1, 2, 3, 4])]);
    // O nome do registro aponta para ele mesmo.
    let at = m.len() - 16;
    m[at] = 0xC0;
    m[at + 1] = u8::try_from(at).unwrap();
    assert_eq!(parse_response(&m, 7, &n), Err(ParseError::Malformed));
}

#[test]
fn truncada_no_meio_nunca_entra_em_panico() {
    let n = name("exemplo.com");
    let m = reply(7, OK, "exemplo.com", &[rr(1, 300, &[1, 2, 3, 4])]);
    for cut in 0..m.len() {
        let _ = parse_response(&m[..cut], 7, &n);
    }
    // Qualquer byte alterado também não derruba o leitor.
    for i in 0..m.len() {
        let mut x = m.clone();
        x[i] ^= 0xFF;
        let _ = parse_response(&x, 7, &n);
    }
}
