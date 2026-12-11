#![no_main]

//! O mesmo, com o cabeçalho Ethernet já certo (destino o nosso MAC, tipo
//! IPv4 ou ARP): a entrada chega direto ao IPv4, UDP, ICMP, TCP e ARP em vez
//! de morrer no filtro de quadro.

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
    let Some((&kind, body)) = data.split_first() else {
        return;
    };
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
    let ethertype: [u8; 2] = if kind & 1 == 0 {
        [0x08, 0x00]
    } else {
        [0x08, 0x06]
    };
    let mut frame = Vec::with_capacity(14 + body.len());
    frame.extend([2, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 9]);
    frame.extend(ethertype);
    frame.extend(body);
    let mut now = 1_000_000_000u64;
    // Duas vezes: a segunda vê o estado que a primeira deixou (ARP, TCP).
    for _ in 0..2 {
        let _ = st.input(&mut Sink, &mut NoUpper, &frame, now);
        now += 10_000_000;
        st.tick(&mut Sink, now);
    }
});
