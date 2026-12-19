#![no_main]

//! ICMPv6 arbitrário direto no leitor, com um cabeçalho IPv6 de ND (255
//! saltos) e outro de outro tipo: sem pânico.

use libfuzzer_sys::fuzz_target;
use onet::ip6;

fuzz_target!(|data: &[u8]| {
    let Some((&hop, body)) = data.split_first() else {
        return;
    };
    let h = ip6::Header {
        traffic_class: 0,
        flow_label: 0,
        next: 58,
        hop_limit: if hop & 1 == 0 { 255 } else { hop },
        src: [0xfe, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1],
        dst: ip6::ALL_NODES,
        frag: None,
    };
    let _ = onet::icmp6::parse(&h, body);
});
