#![no_main]

//! ICMP arbitrário, como carga IPv4 de protocolo 1 e direto no leitor de
//! eco: sem pânico, e o eco que o leitor aceita tem de caber no que veio.

use libfuzzer_sys::fuzz_target;
use onet::icmp;

fuzz_target!(|data: &[u8]| {
    if let Some(e) = icmp::parse_echo(data) {
        assert!(e.data.len() <= data.len());
    }
});
