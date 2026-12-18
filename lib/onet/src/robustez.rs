//! Entrada aleatória (gerador fixo, repetível) nos mesmos pontos que os alvos
//! de `fuzz/onet`: nada pode entrar em pânico. Não substitui o libFuzzer (que
//! guia a busca pela cobertura), mas pega o pânico óbvio em todo `cargo test`.

extern crate std;

use std::vec::Vec;

use crate::dns::{Name, parse_response};
use crate::eth::Mac;
use crate::frag::{MAX_DATAGRAM, Reassembler};
use crate::ip4::{self, Config};
use crate::policy::Policy;
use crate::stack::{Link, NoUpper, Stack};
use crate::tcp::Tcp;
use crate::{dhcp, icmp};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let n = usize::try_from(self.next() % (max as u64 + 1)).unwrap();
        (0..n).map(|_| self.next().to_le_bytes()[0]).collect()
    }
}

struct Sink;

impl Link for Sink {
    fn send(&mut self, _: &[u8]) -> bool {
        true
    }
}

const CFG: Config = Config {
    ip: [10, 0, 2, 15],
    mask: [255, 255, 255, 0],
    gateway: [10, 0, 2, 2],
};

#[test]
fn quadros_aleatorios_na_pilha() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut st = Stack::new(Mac([2, 0, 0, 0, 0, 1]));
    st.set_config(&mut Sink, CFG);
    let _ = st.tcp.listen(80, 2);
    let mut now = 1_000_000_000u64;
    for i in 0..20_000 {
        let mut f = r.bytes(200);
        // Metade com o Ethernet certo, para passar do filtro de quadro.
        if i % 2 == 0 && f.len() > 14 {
            f[..6].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
            f[12..14].copy_from_slice(if i % 4 == 0 { &[8, 0] } else { &[8, 6] });
            // E, no IPv4, um cabeçalho de 20 bytes que bate com o resto.
            if i % 4 == 0 && f.len() > 34 {
                f[14] = 0x45;
                let total = u16::try_from(f.len() - 14).unwrap();
                f[16..18].copy_from_slice(&total.to_be_bytes());
            }
        }
        let _ = st.input(&mut Sink, &mut NoUpper, &f, now);
        now += 3_000_000;
        st.tick(&mut Sink, now);
    }
}

#[test]
fn segmentos_tcp_aleatorios() {
    let mut r = Rng(0xDEAD_BEEF_CAFE_F00D);
    let (us, them) = ([10, 0, 2, 15], [10, 0, 2, 2]);
    let mut tcp = Tcp::new([7; 16]);
    tcp.set_ip(us);
    let mut now = 1_000_000_000u64;
    let _ = tcp.connect(them, 80, now, 1);
    let _ = tcp.listen(8080, 2);
    for _ in 0..20_000 {
        let seg = r.bytes(120);
        tcp.input(them, us, &seg, now);
        now += 2_000_000;
        tcp.poll(now);
        while tcp.pop_out().is_some() {}
    }
}

#[test]
fn icmp_dhcp_dns_e_remontagem_aleatorios() {
    let mut r = Rng(0x1234_5678_9ABC_DEF1);
    let mut c = dhcp::Client::new(Mac([2, 0, 0, 0, 0, 1]));
    let name = Name::new(b"exemplo.com").unwrap();
    let mut re = Reassembler::new();
    let mut out = [0u8; MAX_DATAGRAM];
    let mut now = 1_000_000_000u64;
    for _ in 0..20_000 {
        let m = r.bytes(300);
        let _ = icmp::parse_echo(&m);
        let _ = c.input(&m, now);
        let _ = c.poll(now, 5);
        let id = if m.len() >= 2 {
            u16::from_be_bytes([m[0], m[1]])
        } else {
            0
        };
        let _ = parse_response(&m, id, &name);
        if let Some((h, p)) = ip4::parse(&m)
            && h.is_fragment()
        {
            let _ = re.add(&h, p, now, &mut out);
        }
        now += 400_000_000;
        re.expire(now);
    }
}

#[test]
fn politicas_aleatorias() {
    let mut r = Rng(0x0F0F_1234_5555_AAAA);
    let alfabeto = b"connect=listen=tcpudp:*.0123456789/;-conns=rate=abcxyz";
    for _ in 0..20_000 {
        let n = usize::try_from(r.next() % 80).unwrap();
        let t: Vec<u8> = (0..n)
            .map(|_| alfabeto[usize::try_from(r.next()).unwrap() % alfabeto.len()])
            .collect();
        if let Ok(p) = Policy::parse(core::str::from_utf8(&t).unwrap()) {
            let _ = p.allows_name(crate::policy::Proto::Tcp, b"a.b", 80);
            let _ = p.allows_listen(80);
        }
    }
}

#[test]
fn ipv6_nd_e_icmpv6_aleatorios() {
    let mut r = Rng(0xD1B5_4A32_D192_ED03);
    let mut st = Stack::new(Mac([2, 0, 0, 0, 0, 1]));
    st.seed([7; 16]);
    st.start_ipv6();
    let mut now = 0u64;
    for _ in 0..3 {
        st.tick(&mut Sink, now);
        now += 1_000_000_001;
    }
    for i in 0..20_000 {
        let mut f = r.bytes(200);
        if f.len() > 54 {
            // Ethernet certo (nosso MAC ou multicast) e tipo IPv6.
            if i % 2 == 0 {
                f[..6].copy_from_slice(&[2, 0, 0, 0, 0, 1]);
            } else {
                f[..6].copy_from_slice(&[0x33, 0x33, 0, 0, 0, 1]);
            }
            f[12..14].copy_from_slice(&[0x86, 0xDD]);
            // Cabeçalho IPv6 que bate com o resto, ICMPv6 em metade deles.
            f[14] = 0x60;
            let plen = u16::try_from(f.len() - 54).unwrap();
            f[18..20].copy_from_slice(&plen.to_be_bytes());
            if i % 4 < 2 {
                f[20] = 58;
            }
        }
        let _ = st.input(&mut Sink, &mut NoUpper, &f, now);
        now += 1_000_000;
        if i % 16 == 0 {
            st.tick(&mut Sink, now);
        }
    }
}
