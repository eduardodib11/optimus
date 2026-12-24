#![no_main]

use libfuzzer_sys::fuzz_target;
use optfs_format::{EpochBlock, VolumeHeader};

// Nenhuma entrada pode causar pânico, e o que passa volta igual: o
// codificador só zera o HMAC, que fica fora da estrutura.
fuzz_target!(|data: &[u8]| {
    if let Ok(h) = VolumeHeader::decode(data) {
        assert_eq!(h.encode()[..4064], data[..4064]);
    }
    if let Ok(e) = EpochBlock::decode(data) {
        assert_eq!(e.encode()[..4064], data[..4064]);
    }
});
