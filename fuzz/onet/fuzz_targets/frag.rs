#![no_main]

//! Fragmentos IPv4 arbitrários na remontagem limitada (ADR 0069, item 4):
//! cada pedaço vem com o tamanho em dois bytes na frente e passa pelo leitor
//! de IPv4; o que é fragmento entra na remontagem. Sem pânico, e o
//! datagrama remontado cabe no teto.

use libfuzzer_sys::fuzz_target;
use onet::frag::{MAX_DATAGRAM, Reassembler};
use onet::ip4;

fuzz_target!(|data: &[u8]| {
    let mut r = Reassembler::new();
    let mut out = [0u8; MAX_DATAGRAM];
    let mut now = 1_000_000_000u64;
    let mut rest = data;
    while rest.len() >= 2 {
        let n = usize::from(u16::from_be_bytes([rest[0], rest[1]])) % 1600;
        rest = &rest[2..];
        let (pkt, tail) = rest.split_at(n.min(rest.len()));
        rest = tail;
        if let Some((h, payload)) = ip4::parse(pkt)
            && h.is_fragment()
            && let Some((_, len)) = r.add(&h, payload, now, &mut out)
        {
            assert!(len <= MAX_DATAGRAM);
        }
        now += 100_000_000;
        r.expire(now);
        assert!(r.pending() <= onet::frag::SLOTS);
    }
});
