#![no_main]

//! Mensagens DHCP arbitrárias para o cliente em cada estado: sequência de
//! `poll` e `input`, sem pânico. Cada mensagem vem com o tamanho em dois
//! bytes na frente.

use libfuzzer_sys::fuzz_target;
use onet::dhcp::Client;
use onet::eth::Mac;

fuzz_target!(|data: &[u8]| {
    let mut c = Client::new(Mac([2, 0, 0, 0, 0, 1]));
    let mut now = 1_000_000_000u64;
    let mut rest = data;
    let _ = c.poll(now, 0x1111);
    while rest.len() >= 2 {
        let n = usize::from(u16::from_be_bytes([rest[0], rest[1]])) % 600;
        rest = &rest[2..];
        let (msg, tail) = rest.split_at(n.min(rest.len()));
        rest = tail;
        let _ = c.input(msg, now);
        now += 700_000_000;
        let _ = c.poll(now, 0x2222);
    }
});
