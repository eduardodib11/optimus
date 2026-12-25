#![no_main]

use libfuzzer_sys::fuzz_target;
use optfs_format::{EpochBlock, VolumeHeader};

// Nenhuma entrada pode causar pânico, e o que passa volta igual: o
// codificador só zera o HMAC, que fica fora da estrutura.
// A entrada vira o começo de um bloco zerado (o resto do formato exige zeros
// e o tamanho exato), senão quase tudo pararia no tamanho.
fuzz_target!(|data: &[u8]| {
    let mut b = [0u8; 4096];
    let n = data.len().min(b.len());
    b[..n].copy_from_slice(&data[..n]);
    if let Ok(h) = VolumeHeader::decode(&b) {
        assert_eq!(h.encode()[..4064], b[..4064]);
    }
    if let Ok(e) = EpochBlock::decode(&b) {
        assert_eq!(e.encode()[..4064], b[..4064]);
    }
});
