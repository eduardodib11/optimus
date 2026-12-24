#![no_main]

//! HTML arbitrário: o conversor não pode entrar em pânico, a saída é UTF-8
//! dentro do buffer e sem controle além de `\n` e `\t`. O primeiro byte
//! escolhe a codificação e o segundo o tamanho do buffer.

use libfuzzer_sys::fuzz_target;
use ohttp::html::{Charset, to_text};

fuzz_target!(|input: &[u8]| {
    let [charset, cap, html @ ..] = input else {
        return;
    };
    let charset = match charset % 3 {
        0 => Charset::Utf8,
        1 => Charset::Windows1252,
        _ => Charset::Unknown,
    };
    let mut out = vec![0u8; usize::from(*cap) * 8];
    let t = to_text(html, charset, &mut out);
    let text = core::str::from_utf8(&out[..t.len]).expect("UTF-8");
    assert!(
        text.chars()
            .all(|c| !c.is_control() || c == '\n' || c == '\t')
    );
});
