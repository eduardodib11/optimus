#![no_main]

//! Segmentos TCP arbitrários numa conexão aberta por nós e numa escuta: o
//! automato, a janela, as opções e a reordenação não podem entrar em
//! pânico. Cada segmento vem com o tamanho em dois bytes na frente.

use libfuzzer_sys::fuzz_target;
use onet::tcp::{Read, Tcp};

const US: [u8; 4] = [10, 0, 2, 15];
const THEM: [u8; 4] = [10, 0, 2, 2];

fuzz_target!(|data: &[u8]| {
    let mut tcp = Tcp::new([7; 16]);
    tcp.set_ip(US);
    let mut now = 1_000_000_000u64;
    let conn = tcp.connect(THEM, 80, now, 0x1234).ok();
    let _ = tcp.listen(8080, 2);
    let mut rest = data;
    let mut buf = [0u8; 2048];
    while rest.len() >= 2 {
        let n = usize::from(u16::from_be_bytes([rest[0], rest[1]])) % 1600;
        rest = &rest[2..];
        let (seg, tail) = rest.split_at(n.min(rest.len()));
        rest = tail;
        // O segmento vem do servidor ou de um cliente da escuta.
        tcp.input(THEM, US, seg, now);
        now += 5_000_000;
        tcp.poll(now);
        while tcp.pop_out().is_some() {}
        if let Some(c) = conn {
            let _ = tcp.write(c, b"dados", now);
            while let Ok(Read::Data(_)) = tcp.read(c, &mut buf) {}
        }
    }
});
