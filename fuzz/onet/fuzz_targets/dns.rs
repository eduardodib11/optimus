#![no_main]

//! Resposta DNS arbitrária (entrada externa, ADR 0069, item 6): o leitor
//! confere ID, pergunta e cadeia de `CNAME`, e nunca entra em pânico, nem
//! com ponteiros de compressão em laço ou para frente.

use libfuzzer_sys::fuzz_target;
use onet::dns::{Name, Reply, parse_response};

fuzz_target!(|data: &[u8]| {
    let Some(name) = Name::new(b"exemplo.com") else {
        return;
    };
    // O ID esperado é o da própria entrada, para o leitor passar do cabeçalho.
    let id = if data.len() >= 2 {
        u16::from_be_bytes([data[0], data[1]])
    } else {
        0
    };
    if let Ok(Reply::Addrs { n, .. }) = parse_response(data, id, &name) {
        assert!((1..=4).contains(&n));
    }
    // Outro nome esperado: a pergunta tem de bater.
    if let Some(other) = Name::new(b"a.b.c") {
        let _ = parse_response(data, id, &other);
    }
});
