#![no_main]

//! Quadros Ethernet arbitrários na pilha inteira: cada quadro vem com o
//! tamanho em dois bytes na frente, e a pilha (com uma escuta TCP aberta)
//! nunca pode entrar em pânico, nem com sequências de quadros.

use libfuzzer_sys::fuzz_target;
use onet::eth::Mac;
use onet::ip4::Config;
use onet::stack::{Link, NoUpper, Stack};

struct Sink;

impl Link for Sink {
    fn send(&mut self, _: &[u8]) -> bool {
        true
    }
}

fuzz_target!(|data: &[u8]| {
    let mut st = Stack::new(Mac([2, 0, 0, 0, 0, 1]));
    st.set_config(
        &mut Sink,
        Config {
            ip: [10, 0, 2, 15],
            mask: [255, 255, 255, 0],
            gateway: [10, 0, 2, 2],
        },
    );
    let _ = st.tcp.listen(80, 2);
    let mut now = 1_000_000_000u64;
    let mut rest = data;
    while rest.len() >= 2 {
        let n = usize::from(u16::from_be_bytes([rest[0], rest[1]])) % 1600;
        rest = &rest[2..];
        let (frame, tail) = rest.split_at(n.min(rest.len()));
        rest = tail;
        let _ = st.input(&mut Sink, &mut NoUpper, frame, now);
        now += 10_000_000;
        st.tick(&mut Sink, now);
    }
});
