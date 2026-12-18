use onet::dns::Reply;

use super::*;

/// Resposta `A` de `name` (texto pontuado) com `id` e o endereço dado.
fn answer(id: u16, name: &str, addr: [u8; 4]) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend_from_slice(&id.to_be_bytes());
    m.extend_from_slice(&[0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0]);
    for l in name.split('.') {
        m.push(u8::try_from(l.len()).unwrap());
        m.extend_from_slice(l.as_bytes());
    }
    m.extend_from_slice(&[0, 0, 1, 0, 1]);
    m.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
    m.extend_from_slice(&addr);
    m
}

fn framed(m: &[u8]) -> Vec<u8> {
    let mut v = u16::try_from(m.len()).unwrap().to_be_bytes().to_vec();
    v.extend_from_slice(m);
    v
}

#[test]
fn a_consulta_leva_o_prefixo_de_tamanho() {
    let q = Query::new(0x1234, "dot.optimus.test").unwrap();
    let r = q.request();
    assert_eq!(usize::from(u16::from_be_bytes([r[0], r[1]])), r.len() - 2);
    assert_eq!(&r[2..4], &[0x12, 0x34]);
    assert_eq!(q.id(), 0x1234);
}

#[test]
fn nome_invalido_nao_vira_consulta() {
    assert!(Query::new(1, "").is_none());
    assert!(Query::new(1, &"a".repeat(80)).is_none());
}

#[test]
fn resposta_inteira_de_uma_vez() {
    let q = Query::new(7, "dot.optimus.test").unwrap();
    let wire = framed(&answer(7, "dot.optimus.test", [10, 9, 9, 9]));
    let mut r = Reader::new();
    assert_eq!(r.feed(&wire).unwrap(), wire.len());
    let Reply::Addrs { addrs, n, ttl } = q.check(r.message().unwrap()).unwrap() else {
        panic!("esperava endereços");
    };
    assert_eq!((n, ttl), (1, 60));
    assert_eq!(addrs[0], [10, 9, 9, 9]);
}

#[test]
fn resposta_em_pedacos_de_um_byte() {
    let q = Query::new(9, "dot.optimus.test").unwrap();
    let wire = framed(&answer(9, "dot.optimus.test", [1, 2, 3, 4]));
    let mut r = Reader::new();
    for (i, b) in wire.iter().enumerate() {
        assert!(r.message().is_none(), "completa antes da hora em {i}");
        assert_eq!(r.feed(core::slice::from_ref(b)).unwrap(), 1);
    }
    assert!(q.check(r.message().unwrap()).is_ok());
}

#[test]
fn duas_mensagens_seguidas_e_clear() {
    let a = framed(&answer(1, "dot.optimus.test", [1, 1, 1, 1]));
    let b = framed(&answer(2, "dot.optimus.test", [2, 2, 2, 2]));
    let mut both = a.clone();
    both.extend_from_slice(&b);
    let mut r = Reader::new();
    let used = r.feed(&both).unwrap();
    assert_eq!(used, a.len(), "só a primeira mensagem é consumida");
    assert!(r.message().is_some());
    r.clear();
    assert!(r.message().is_none());
    assert_eq!(r.feed(&both[used..]).unwrap(), b.len());
    assert!(r.message().is_some());
}

#[test]
fn id_errado_e_pergunta_errada_sao_recusados() {
    let q = Query::new(5, "dot.optimus.test").unwrap();
    assert_eq!(
        q.check(&answer(6, "dot.optimus.test", [1, 1, 1, 1])),
        Err(ParseError::WrongId)
    );
    assert_eq!(
        q.check(&answer(5, "outro.optimus.test", [1, 1, 1, 1])),
        Err(ParseError::QuestionMismatch)
    );
}

#[test]
fn prefixo_zero_ou_grande_demais_e_recusado() {
    let mut r = Reader::new();
    assert_eq!(r.feed(&[0, 0]), Err(FrameError::BadLength));
    let mut r = Reader::new();
    let big = u16::try_from(MAX_MSG + 1).unwrap().to_be_bytes();
    assert_eq!(r.feed(&big), Err(FrameError::BadLength));
    let mut r = Reader::new();
    let ok = u16::try_from(MAX_MSG).unwrap().to_be_bytes();
    assert_eq!(r.feed(&ok).unwrap(), 2);
}

#[test]
fn lixo_na_resposta_nao_entra_em_panico() {
    let q = Query::new(3, "dot.optimus.test").unwrap();
    for len in 0u8..40 {
        let junk: Vec<u8> = (0..len)
            .map(|i| i.wrapping_mul(37).wrapping_add(11))
            .collect();
        let _ = q.check(&junk);
    }
}
