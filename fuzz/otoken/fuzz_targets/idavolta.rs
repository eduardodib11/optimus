#![no_main]

//! Ida e volta: com qualquer tabela de merges, decodificar os tokens devolve
//! o texto byte a byte, e nenhum texto vira token de controle.
//!
//! Entrada: o pré-tokenizador, a quantidade de merges, um par de bytes por
//! merge e o texto em UTF-8.

use libfuzzer_sys::fuzz_target;
use otoken::{Tokenizer, Vocab};

/// Byte no alfabeto do GPT-2.
fn alphabet() -> Vec<String> {
    let mut extra = 255;
    (0..=255u8)
        .map(|b| match b {
            b'!'..=b'~' | 0xa1..=0xac | 0xae..=0xff => char::from(b).to_string(),
            _ => {
                extra += 1;
                char::from_u32(extra).unwrap().to_string()
            }
        })
        .collect()
}

fuzz_target!(|data: &[u8]| {
    let [pre, n, data @ ..] = data else { return };
    let pairs = usize::from(*n).min(data.len() / 2);
    let (pairs, text) = data.split_at(2 * pairs);
    let Ok(text) = std::str::from_utf8(text) else {
        return;
    };

    // Cada par junta dois tokens que já existem; o resultado vira token, a
    // não ser um em cada quatro, para exercitar a volta aos bytes.
    let mut tokens = alphabet();
    let mut merges = Vec::new();
    for p in pairs.chunks_exact(2) {
        let a = tokens[usize::from(p[0]) % tokens.len()].clone();
        let b = tokens[usize::from(p[1]) % tokens.len()].clone();
        merges.push(format!("{a} {b}"));
        if p[0] % 4 != 0 && a.len() + b.len() <= 64 {
            tokens.push(a + &b);
        }
    }
    let mut types = vec![1; tokens.len()];
    let first_control = tokens.len() as u32;
    for (name, kind) in [("<|fim|>", 3), ("<think>", 4)] {
        tokens.push(name.into());
        types.push(kind);
    }

    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let merges: Vec<&str> = merges.iter().map(String::as_str).collect();
    let t = Tokenizer::new(&Vocab {
        model: "gpt2",
        pre: if pre % 2 == 0 {
            "dbrx"
        } else {
            "granite-docling"
        },
        tokens: &tokens,
        token_types: &types,
        merges: &merges,
    })
    .expect("vocabulário válido");

    let mut ids = Vec::new();
    t.encode(text, &mut ids).unwrap();
    let mut back = Vec::new();
    for id in ids {
        assert!(id < first_control);
        back.extend_from_slice(t.token_bytes(id).expect("token comum"));
    }
    assert_eq!(back, text.as_bytes());
});
