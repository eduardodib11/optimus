//! Testes com as fontes reais de `data/fonts` (as mesmas que o `xtask check`
//! confere por SHA-256).

#![allow(clippy::cast_possible_truncation, clippy::many_single_char_names)]

use alloc::vec::Vec;

use crate::Font;
use crate::tests::{Rec, exercite, sub};

const FONTES: [(&str, &[u8]); 4] = [
    (
        "Inter-Regular",
        include_bytes!("../../../data/fonts/Inter-Regular.ttf"),
    ),
    (
        "Inter-Medium",
        include_bytes!("../../../data/fonts/Inter-Medium.ttf"),
    ),
    (
        "Inter-SemiBold",
        include_bytes!("../../../data/fonts/Inter-SemiBold.ttf"),
    ),
    (
        "JetBrainsMono-Regular",
        include_bytes!("../../../data/fonts/JetBrainsMono-Regular.ttf"),
    ),
];

fn fonte(nome: &str) -> Font<'static> {
    let (_, d) = FONTES.iter().find(|(n, _)| *n == nome).unwrap();
    Font::parse(d).unwrap()
}

/// FNV-1a do fluxo de comandos de um glifo.
fn hash(f: &Font, c: char) -> u64 {
    let mut r = Rec::default();
    f.outline(f.glyph_id(c), &mut r).unwrap();
    r.0.iter()
        .flatten()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, &v| {
            (h ^ u64::from(v.cast_unsigned())).wrapping_mul(0x100_0000_01b3)
        })
}

#[test]
fn todo_glifo_das_quatro_fontes_tem_contorno_valido() {
    for (nome, d) in FONTES {
        let f = Font::parse(d).unwrap();
        for g in 0..f.num_glyphs() {
            f.outline(g, &mut Rec::default())
                .unwrap_or_else(|e| panic!("{nome}: glifo {g}: {e:?}"));
        }
    }
}

#[test]
fn latim_grego_e_cirilico_cobertos() {
    for (nome, d) in FONTES {
        let f = Font::parse(d).unwrap();
        for (alfabeto, faixa) in [
            ("latim", 0x20..=0x7E),
            ("latim-1", 0xA1..=0xFF),
            ("grego", 0x391..=0x3C9),
            ("cirílico", 0x410..=0x44F),
        ] {
            for cp in faixa {
                let c = char::from_u32(cp).unwrap();
                // U+00AD (hífen suave) e U+03A2 (não atribuído) não têm glifo.
                if cp != 0xAD && cp != 0x3A2 {
                    assert_ne!(f.glyph_id(c), 0, "{nome}: {alfabeto} U+{cp:04X}");
                }
            }
        }
    }
}

#[test]
fn metricas_conhecidas() {
    let f = fonte("Inter-Regular");
    assert_eq!(
        (f.units_per_em(), f.ascender(), f.descender()),
        (2048, 1984, -494)
    );
    assert_eq!(f.advance(f.glyph_id('A')), 1413);
    let m = fonte("JetBrainsMono-Regular");
    assert_eq!(
        (m.units_per_em(), m.ascender(), m.descender()),
        (1000, 1020, -300)
    );
    // Monoespaçada: todo avanço de letra é igual.
    assert!(('a'..='z').all(|c| m.advance(m.glyph_id(c)) == 600));
    // Pesos diferentes têm contornos diferentes para a mesma letra.
    assert_ne!(hash(&f, 'A'), hash(&fonte("Inter-Medium"), 'A'));
}

#[test]
fn kerning_e_substituicoes_do_inter() {
    let f = fonte("Inter-Regular");
    let (a, v) = (f.glyph_id('A'), f.glyph_id('V'));
    assert_eq!((f.kerning(a, v), f.kerning(v, a)), (-420, -420));
    // `calt`: a seta `->` vira um glifo só.
    let seta = [f.glyph_id('-'), f.glyph_id('>')];
    let (s, out) = sub(&f, *b"calt", &seta).unwrap();
    assert_eq!((s.consumed, s.produced), (2, 1));
    assert!(out[0] < f.num_glyphs() && out[0] != 0);
    // `tnum`: algarismos tabulares (substituição simples, um para um).
    let um = f.glyph_id('1');
    let (s, out) = sub(&f, *b"tnum", &[um]).unwrap();
    assert_eq!((s.consumed, s.produced), (1, 1));
    assert_ne!(out[0], um);
    // Marca combinante sobre `a`.
    assert_eq!(
        f.mark_offset(f.glyph_id('a'), f.glyph_id('\u{301}')),
        Some((311, 0))
    );
    // Fonte monoespaçada: sem kerning.
    let m = fonte("JetBrainsMono-Regular");
    assert_eq!(m.kerning(m.glyph_id('A'), m.glyph_id('V')), 0);
}

#[test]
fn contornos_de_referencia() {
    // Somas FNV do fluxo de comandos de cada glifo; mudam se o parser mudar
    // o contorno que emite (ou se o arquivo de fonte for trocado).
    let esperado: [(&str, char, u64); 8] = [
        ("Inter-Regular", 'A', 0x0636_4681_7365_7bd0),
        ("Inter-Regular", 'g', 0x23d8_6c9e_c906_7750),
        ("Inter-Regular", 'é', 0x50c5_8f7f_a770_62ad),
        ("Inter-Regular", 'Я', 0xb080_2a35_287f_7ee4),
        ("Inter-Regular", 'α', 0xcd76_efca_31d4_e797),
        ("Inter-SemiBold", 'g', 0xec7f_7a69_0117_da1b),
        ("JetBrainsMono-Regular", 'g', 0x5e09_385f_dcbe_0969),
        ("JetBrainsMono-Regular", 'Ж', 0x6515_5fbc_7adb_7116),
    ];
    for (nome, c, h) in esperado {
        assert_eq!(hash(&fonte(nome), c), h, "{nome} {c}");
    }
}

#[test]
fn mutacoes_das_fontes_reais() {
    let mut rng = crate::tests::Xs(0xD1B5_4A32_D192_ED03);
    for (_, d) in FONTES {
        exercite(d);
        for _ in 0..10 {
            let mut b: Vec<u8> = d.to_vec();
            for _ in 0..=rng.next() % 8 {
                let at = (rng.next() as usize) % b.len();
                b[at] = rng.next().to_le_bytes()[0];
            }
            exercite(&b);
        }
    }
}
