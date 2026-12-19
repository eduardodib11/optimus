#![no_main]

//! IPv6 arbitrário com o cabeçalho Ethernet já certo (destino o nosso MAC ou
//! multicast, tipo IPv6): a entrada chega direto ao IPv6, à remontagem, ao ND,
//! ao ICMPv6 e ao SLAAC. A pilha começa com o endereço local do enlace pronto
//! e roda o relógio entre os quadros, para o DAD e o RA terminarem.

use libfuzzer_sys::fuzz_target;
use onet::eth::Mac;
use onet::stack::{Link, NoUpper, Stack};

struct Sink;

impl Link for Sink {
    fn send(&mut self, _: &[u8]) -> bool {
        true
    }
}

const SEC: u64 = 1_000_000_000;

fuzz_target!(|data: &[u8]| {
    let Some((&kind, body)) = data.split_first() else {
        return;
    };
    let mut st = Stack::new(Mac([2, 0, 0, 0, 0, 1]));
    st.seed([7; 16]);
    st.start_ipv6();
    let mut now = 0u64;
    for _ in 0..3 {
        st.tick(&mut Sink, now);
        now += SEC + 1;
    }
    let dst: [u8; 6] = if kind & 1 == 0 {
        [2, 0, 0, 0, 0, 1]
    } else {
        [0x33, 0x33, 0, 0, 0, 1]
    };
    let mut frame = Vec::with_capacity(14 + body.len());
    frame.extend(dst);
    frame.extend([2, 0, 0, 0, 0, 9]);
    frame.extend([0x86, 0xDD]);
    frame.extend(body);
    // Duas vezes: a segunda vê o estado que a primeira deixou (fragmentos, RA).
    for _ in 0..2 {
        let _ = st.input(&mut Sink, &mut NoUpper, &frame, now);
        now += SEC / 10;
        st.tick(&mut Sink, now);
    }
});
