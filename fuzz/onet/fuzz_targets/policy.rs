#![no_main]

//! Texto de política `net:access:` arbitrário (vem do manifesto de um
//! serviço): o leitor recusa ou aceita, e o que aceita responde às perguntas
//! sem pânico.

use libfuzzer_sys::fuzz_target;
use onet::policy::{Policy, Proto};

fuzz_target!(|data: &[u8]| {
    let Ok(text) = core::str::from_utf8(data) else {
        return;
    };
    if let Ok(p) = Policy::parse(text) {
        let _ = p.allows_ip(Proto::Tcp, [10, 0, 2, 2], 80);
        let _ = p.allows_ip(Proto::Udp, [127, 0, 0, 1], 53);
        let _ = p.allows_name(Proto::Tcp, b"exemplo.com", 443);
        let _ = p.mentions_name(b"a.b.exemplo.com");
        let _ = p.allows_listen(8080);
        let _ = (p.max_sockets(), p.max_rate());
    }
});
