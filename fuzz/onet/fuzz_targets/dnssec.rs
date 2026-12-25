//! Validador DNSSEC (T-854): as respostas das zonas de teste, com os bytes
//! trocados pelo fuzzer (ou inteiras trocadas), nunca causam pânico e não
//! passam por seguras com outro endereço.

#![no_main]

use libfuzzer_sys::fuzz_target;
use onet::dns::{Name, Reply};
use onet::dnssec::{Anchor, Cache, Progress, Validator};

const ZONES: &[u8] = include_bytes!("../../../lib/onet/testdata/dnssec/zonas.bin");
/// A âncora de `gerar.py`.
const ANCHOR: Anchor<'static> = Anchor {
    key_tag: 49957,
    alg: 13,
    digest_type: 2,
    digest: &[
        0xef, 0x2e, 0x3d, 0x9f, 0x10, 0x1b, 0x5e, 0xd3, 0x91, 0x45, 0x10, 0x2b, 0x8f, 0x8f, 0x70,
        0x28, 0x05, 0x4d, 0x71, 0x55, 0x6a, 0xad, 0xc7, 0xdf, 0x09, 0xbb, 0x0c, 0x15, 0x57, 0xf9,
        0x67, 0x0d,
    ],
};
const NAMES: [&str; 6] = [
    "eco.optimus.test",
    "apelido.optimus.test",
    "nada.tres.test",
    "um.curinga.optimus.test",
    "a.filha.aberta.test",
    "eco.velho.optimus.test",
];

fn question(msg: &[u8]) -> &[u8] {
    let mut at = 12;
    while msg[at] != 0 {
        at += 1 + usize::from(msg[at]);
    }
    &msg[12..at + 3]
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, mut edits)) = data.split_first() else {
        return;
    };
    let name = NAMES[usize::from(pick) % NAMES.len()];
    let mut v = Validator::new(&Name::new(name.as_bytes()).unwrap());
    let mut cache = Cache::new();
    loop {
        let (q, t) = v.pending();
        let mut zones = ZONES;
        let mut msg = None;
        while let [a, b, rest @ ..] = zones {
            let (m, rest) = rest.split_at(usize::from(u16::from_be_bytes([*a, *b])));
            let qn = question(m);
            if qn[..qn.len() - 2] == *q && qn[qn.len() - 2..] == t.to_be_bytes() {
                msg = Some(m.to_vec());
                break;
            }
            zones = rest;
        }
        let Some(mut msg) = msg else { return };
        // Três bytes por troca (posição e valor); posição `0xFFFF` passa à
        // resposta seguinte.
        while let [a, b, x, rest @ ..] = edits {
            edits = rest;
            let at = usize::from(u16::from_be_bytes([*a, *b]));
            if at == 0xFFFF {
                break;
            }
            let at = at % msg.len();
            msg[at] ^= x;
        }
        if !v.accept(&msg, 0x1234) {
            return;
        }
        match v.step(&[ANCHOR], &mut cache, 1_798_145_800) {
            Progress::Query(..) => {}
            Progress::Secure(Reply::Addrs { addrs, .. }) => {
                assert!(matches!(addrs[0], [10, 0, 2, 2 | 7]));
                return;
            }
            _ => return,
        }
    }
});
