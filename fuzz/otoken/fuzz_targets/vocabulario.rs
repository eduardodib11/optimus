#![no_main]

//! Vocabulário arbitrário (GGUF hostil): a carga recusa ou aceita sem pânico,
//! e o que ela aceita codifica sem pânico.
//!
//! Entrada: campos separados por `\n`. O primeiro é o texto; os que têm
//! espaço são merges; os outros, tokens, com o tipo no primeiro byte.

use libfuzzer_sys::fuzz_target;
use otoken::{Tokenizer, Vocab};

fuzz_target!(|data: &[u8]| {
    let Ok(data) = std::str::from_utf8(data) else {
        return;
    };
    // Índice hostil: recusa ou codifica sem pânico.
    if let Ok(t) = Tokenizer::unpack("dbrx", data.as_bytes()) {
        let _ = t.encode(data, &mut Vec::new());
    }
    let mut fields = data.split('\n');
    let text = fields.next().unwrap_or_default();

    // Começa com os 256 bytes, ou quase nenhum vocabulário passaria.
    let mut extra = 255;
    let mut tokens: Vec<String> = (0..=255u8)
        .map(|b| match b {
            b'!'..=b'~' | 0xa1..=0xac | 0xae..=0xff => char::from(b).to_string(),
            _ => {
                extra += 1;
                char::from_u32(extra).unwrap().to_string()
            }
        })
        .collect();
    let mut types = vec![1; 256];
    let mut merges = Vec::new();
    for field in fields {
        if field.contains(' ') {
            merges.push(field);
        } else {
            let mut chars = field.chars();
            types.push(chars.next().map_or(0, |c| c as i32 % 8));
            tokens.push(chars.as_str().into());
        }
    }

    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let Ok(t) = Tokenizer::new(&Vocab {
        model: "gpt2",
        pre: "dbrx",
        tokens: &tokens,
        token_types: &types,
        merges: &merges,
    }) else {
        return;
    };
    let mut ids = Vec::new();
    t.encode(text, &mut ids).unwrap();
    for id in ids {
        assert!(t.token_bytes(id).is_some());
    }
    for id in 0..t.len() as u32 {
        if let Some(name) = t.control_name(id) {
            assert!(t.control_id(name).is_some());
        }
    }

    // O índice empacotado dá os mesmos ids.
    let packed = t.pack();
    let again = Tokenizer::unpack("dbrx", &packed).expect("índice próprio");
    let mut same = Vec::new();
    again.encode(text, &mut same).unwrap();
    let mut ids = Vec::new();
    t.encode(text, &mut ids).unwrap();
    assert_eq!(same, ids);
});
