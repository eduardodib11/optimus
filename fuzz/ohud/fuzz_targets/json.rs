#![no_main]

//! JSON arbitrário: o leitor não pode entrar em pânico, a profundidade nunca
//! passa do limite e um documento aceito fecha todos os contêineres. A
//! semente é `seeds/json/`, cópia de `lib/ohud/testdata`; o noturno a copia
//! para `corpus/json/` antes de rodar.

use libfuzzer_sys::fuzz_target;
use ojson::{Parser, Token};

fuzz_target!(|data: &[u8]| {
    let Ok(mut p) = Parser::new(data) else {
        return;
    };
    let mut depth = 0usize;
    loop {
        match p.next_token() {
            Ok(Some(t)) => {
                match t {
                    Token::StartObject | Token::StartArray => depth += 1,
                    Token::EndObject | Token::EndArray => depth -= 1,
                    Token::Str(s) | Token::Key(s) => {
                        // Os escapes já foram conferidos: decodificar não falha.
                        assert_eq!(s.chars().map(char::len_utf8).sum::<usize>(), s.decoded_len());
                    }
                    _ => {}
                }
                assert!(depth <= ojson::MAX_DEPTH && depth == p.depth());
            }
            Ok(None) => {
                assert_eq!(depth, 0);
                break;
            }
            Err(_) => break,
        }
    }
});
