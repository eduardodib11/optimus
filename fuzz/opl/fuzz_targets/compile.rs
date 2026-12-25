#![no_main]

//! Texto de política arbitrário: o compilador não pode entrar em pânico, e o
//! que ele aceita sempre carrega e avalia. A semente é `seeds/compile/`,
//! cópia de `ai/opl/testdata`.

use libfuzzer_sys::fuzz_target;

mod common;

fuzz_target!(|data: &[u8]| {
    let Ok(source) = core::str::from_utf8(data) else {
        return;
    };
    if let Ok(bytes) = opl::compile(source) {
        let policy = opl::Policy::load(&bytes).expect("o que compila carrega");
        common::evaluate(&policy, source);
    }
});
