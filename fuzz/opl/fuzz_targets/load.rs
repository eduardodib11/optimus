#![no_main]

//! Binário arbitrário: o carregador e o avaliador não podem entrar em pânico.

use libfuzzer_sys::fuzz_target;

mod common;

fuzz_target!(|data: &[u8]| {
    if let Ok(policy) = opl::Policy::load(data) {
        common::evaluate(&policy, "a@b.com");
    }
});
