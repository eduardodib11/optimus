#![no_main]

//! Gramática e texto arbitrários: ler, avançar e mascarar não pode entrar em
//! pânico nem estourar a pilha, e o que a máscara permite o autômato aceita.
//! A entrada é a gramática, um byte zero e o texto.

use libfuzzer_sys::fuzz_target;
use ogbnf::{Grammar, Mask, Matcher, Vocabulary};

fuzz_target!(|data: &[u8]| {
    let mut parts = data.splitn(2, |&b| b == 0);
    let source = parts.next().unwrap_or_default();
    let text = parts.next().unwrap_or_default();
    let Ok(grammar) = Grammar::parse(source) else {
        return;
    };
    let Ok(mut matcher) = Matcher::new(&grammar) else {
        return;
    };
    let pieces: [&[u8]; 8] = [b"a", b"\"", b"{\"", b"\xc3", b"\xa7\"}", b"  ", b"\n", b"123"];
    let vocabulary = Vocabulary::new((0u32..).zip(pieces));
    let mut mask = Mask::default();
    let mut taken: Vec<&[u8]> = Vec::new();
    for token in text.chunks(3).take(32) {
        if matcher.stop(taken.len() as u32, 32).is_some()
            || matcher.mask(&vocabulary, &mut mask).is_err()
        {
            return;
        }
        if let Some(id) = mask.iter().next() {
            let mut copy = Matcher::new(&grammar).expect("já passou uma vez");
            for t in &taken {
                assert_ne!(copy.accept(t), Ok(false));
            }
            assert_ne!(copy.accept(pieces[id as usize]), Ok(false));
        }
        if matcher.accept(token) != Ok(true) {
            return;
        }
        taken.push(token);
    }
});
