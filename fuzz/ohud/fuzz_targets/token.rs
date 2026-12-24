#![no_main]

//! Token `instantaneo` arbitrário (T-746): o leitor não pode entrar em
//! pânico, e tudo o que ele aceita respeita os limites do formato.

use libfuzzer_sys::fuzz_target;
use ohud::token::{self, Snapshot};

fuzz_target!(|data: &[u8]| {
    match token::decode(data) {
        Ok(Snapshot::Table(t)) => {
            assert!(!t.columns.is_empty() && t.columns.len() <= ohud::MAX_COLUMNS);
            assert!(t.rows.len() <= ohud::MAX_POINTS);
            assert!(t.rows.iter().all(|r| r.len() == t.columns.len()));
        }
        Ok(Snapshot::Image {
            width,
            height,
            pixels,
        }) => {
            assert!(u32::from(width.max(height)) <= token::MAX_IMAGE_SIDE);
            assert_eq!(pixels.len(), usize::from(width) * usize::from(height));
        }
        Err(_) => {}
    }
});
