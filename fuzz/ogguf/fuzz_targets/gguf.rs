#![no_main]

//! Arquivo arbitrário: o leitor não pode entrar em pânico, e o que ele
//! aceita tem de ser percorrível (metadados, arrays e dados dos tensores).
//! A semente é `seeds/gguf/`; copie-a para `corpus/gguf/` antes de rodar.

use libfuzzer_sys::fuzz_target;
use ogguf::Gguf;

fuzz_target!(|data: &[u8]| {
    let Ok(g) = Gguf::parse(data) else { return };
    for (key, v) in g.metadata() {
        assert!(g.get(key).is_some());
        if let Some(a) = v.as_array() {
            assert_eq!(a.iter().count(), a.len());
        }
        let _ = (v.as_u32(), v.as_f32(), v.as_bool(), v.as_str());
    }
    for t in g.tensors() {
        assert!(g.tensor(t.name()).is_some());
        let elements: usize = t.dims().iter().product();
        let kind = t.kind();
        assert_eq!(
            t.data().len(),
            elements / kind.block_len() * kind.block_bytes()
        );
    }
});
