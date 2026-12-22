#![no_main]

//! Fonte arbitrária: o parser não pode entrar em pânico nem demorar sem
//! limite, e tudo o que ele aceita tem de ser percorrível (contornos,
//! métricas, `cmap`, kerning, substituições e marcas). A semente é
//! `seeds/fonte/`, a fonte sintética de `lib/ofont/src/testfont.rs`; o
//! noturno a copia para `corpus/fonte/` antes de rodar.

use libfuzzer_sys::fuzz_target;
use ofont::{Font, MAX_OUT, Sink};

struct Contagem(usize);

impl Sink for Contagem {
    fn move_to(&mut self, _: i32, _: i32) {
        self.0 += 1;
    }
    fn line_to(&mut self, _: i32, _: i32) {
        self.0 += 1;
    }
    fn quad_to(&mut self, _: i32, _: i32, _: i32, _: i32) {
        self.0 += 1;
    }
    fn close(&mut self) {
        self.0 += 1;
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(f) = Font::parse(data) else { return };
    let n = f.num_glyphs().min(256);
    let mut glyphs = Vec::new();
    for g in 0..n {
        let mut c = Contagem(0);
        if f.outline(g, &mut c).is_ok() {
            // Contorno não vazio tem caixa; o inverso não vale.
            assert!(c.0 == 0 || f.glyph_bounds(g).is_some());
        }
        let _ = (f.advance(g), f.left_side_bearing(g));
        for h in 0..n.min(8) {
            let _ = (f.kerning(g, h), f.mark_offset(g, h));
        }
        glyphs.push(g);
    }
    for c in ['A', 'f', 'i', 'Ж', 'α', '\u{301}', '\u{1F600}', '\u{10FFFF}'] {
        assert!(f.glyph_id(c) < f.num_glyphs());
    }
    let mut out = [0; MAX_OUT];
    for tag in [b"liga", b"ccmp", b"locl", b"calt", b"ss01"] {
        for w in glyphs.windows(3).take(256) {
            if let Some(s) = f.substitute(*tag, w, &mut out) {
                assert!(s.consumed >= 1 && s.consumed <= w.len());
                assert!(s.produced >= 1 && s.produced <= MAX_OUT);
                assert!(out[..s.produced].iter().all(|&g| g < f.num_glyphs()));
            }
        }
    }
});
