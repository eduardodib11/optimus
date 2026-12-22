//! Testes do parser: fonte sintética (cada recurso com valor conhecido),
//! as fontes reais da imagem e mutações dos dois.

#![allow(clippy::cast_possible_truncation, clippy::many_single_char_names)]

use alloc::vec::Vec;

use crate::testfont::{FULL, Opts, build};
use crate::{Error, Font, MAX_OUT, Sink, Substitution};

#[derive(Default, Debug, PartialEq, Eq)]
pub(crate) struct Rec(pub(crate) Vec<[i32; 5]>);

impl Sink for Rec {
    fn move_to(&mut self, x: i32, y: i32) {
        self.0.push([0, x, y, 0, 0]);
    }
    fn line_to(&mut self, x: i32, y: i32) {
        self.0.push([1, x, y, 0, 0]);
    }
    fn quad_to(&mut self, cx: i32, cy: i32, x: i32, y: i32) {
        self.0.push([2, cx, cy, x, y]);
    }
    fn close(&mut self) {
        self.0.push([3, 0, 0, 0, 0]);
    }
}

fn outline(f: &Font, g: u16) -> Rec {
    let mut r = Rec::default();
    f.outline(g, &mut r).unwrap();
    r
}

pub(crate) fn sub(f: &Font, tag: [u8; 4], g: &[u16]) -> Option<(Substitution, [u16; MAX_OUT])> {
    let mut out = [0; MAX_OUT];
    f.substitute(tag, g, &mut out).map(|s| (s, out))
}

#[test]
fn metricas_e_cmap() {
    for opts in [
        FULL,
        Opts {
            cmap12: false,
            ..FULL
        },
        Opts {
            loca_long: false,
            ..FULL
        },
    ] {
        let bytes = build(opts);
        let f = Font::parse(&bytes).unwrap();
        assert_eq!((f.units_per_em(), f.num_glyphs()), (1000, 9));
        assert_eq!((f.ascender(), f.descender(), f.line_gap()), (800, -200, 90));
        assert_eq!(f.glyph_id('A'), 1);
        assert_eq!(f.glyph_id('i'), 4);
        assert_eq!(f.glyph_id('Á'), 7);
        assert_eq!(f.glyph_id('Ж'), 8);
        assert_eq!(f.glyph_id('\u{301}'), 6);
        assert_eq!(f.glyph_id('z'), 0);
        assert_eq!(f.glyph_id('\u{1F600}'), u16::from(opts.cmap12));
        // `hmtx`: três métricas longas, o resto repete a última.
        assert_eq!((f.advance(0), f.advance(1), f.advance(2)), (500, 600, 700));
        assert_eq!(f.advance(8), 700);
        assert_eq!((f.left_side_bearing(2), f.left_side_bearing(8)), (10, 5));
        assert_eq!(f.advance(9), 0);
    }
}

#[test]
fn contornos_simples_e_implicitos() {
    let bytes = build(FULL);
    let f = Font::parse(&bytes).unwrap();
    assert_eq!(outline(&f, 0), Rec::default());
    assert_eq!(f.glyph_bounds(0), None);
    // Todos os pontos na curva: quatro segmentos retos.
    assert_eq!(
        outline(&f, 1).0,
        [
            [0, 0, 0, 0, 0],
            [1, 100, 0, 0, 0],
            [1, 100, 100, 0, 0],
            [1, 0, 100, 0, 0],
            [3, 0, 0, 0, 0],
        ]
    );
    assert_eq!(
        f.glyph_bounds(1).map(|b| (b.x_min, b.y_max)),
        Some((0, 100))
    );
    // Todos fora da curva: começa no ponto médio do último com o primeiro.
    assert_eq!(
        outline(&f, 2).0,
        [
            [0, 0, 50, 0, 0],
            [2, 0, 0, 50, 0],
            [2, 100, 0, 100, 50],
            [2, 100, 100, 50, 100],
            [2, 0, 100, 0, 50],
            [3, 0, 0, 0, 0],
        ]
    );
}

#[test]
fn composto_com_escala_e_deslocamento() {
    let bytes = build(FULL);
    let f = Font::parse(&bytes).unwrap();
    let r = outline(&f, 7).0;
    // `A` no lugar e o acento (0..20) pela metade, deslocado em (10, 120).
    assert_eq!(r.len(), 10);
    assert_eq!(r[5], [0, 10, 120, 0, 0]);
    assert_eq!(r[6], [1, 20, 120, 0, 0]);
    assert_eq!(r[7], [1, 20, 130, 0, 0]);
}

#[test]
fn kerning_gpos_e_kern_antigo() {
    let bytes = build(FULL);
    let f = Font::parse(&bytes).unwrap();
    assert_eq!(f.kerning(1, 2), -50); // formato 1
    assert_eq!(f.kerning(2, 1), -30); // formato 2, dentro de extensão
    assert_eq!(f.kerning(1, 1), 0);
    assert_eq!(f.kerning(2, 2), 0);
    assert_eq!(f.kerning(100, 2), 0);
    let bytes = build(Opts {
        layout: false,
        ..FULL
    });
    let f = Font::parse(&bytes).unwrap();
    // A subtabela de eixo cruzado (-99) não vale.
    assert_eq!(f.kerning(1, 2), -70);
    assert_eq!(f.kerning(2, 1), 0);
    assert_eq!(f.mark_offset(1, 6), None);
    assert_eq!(sub(&f, *b"liga", &[3, 4]), None);
}

#[test]
fn substituicoes() {
    let bytes = build(FULL);
    let f = Font::parse(&bytes).unwrap();
    let (s, out) = sub(&f, *b"liga", &[3, 4, 1]).unwrap();
    assert_eq!((s.consumed, s.produced, out[0]), (2, 1, 5));
    assert_eq!(sub(&f, *b"liga", &[3, 1]), None);
    assert_eq!(sub(&f, *b"liga", &[3]), None);
    assert_eq!(sub(&f, *b"liga", &[]), None);
    let (s, out) = sub(&f, *b"ccmp", &[7]).unwrap();
    assert_eq!(
        (s.consumed, s.produced, out[..2].to_vec()),
        (1, 2, [1, 6].to_vec())
    );
    let (s, out) = sub(&f, *b"ss01", &[1, 3]).unwrap();
    assert_eq!((s.consumed, s.produced, out[0]), (1, 1, 2)); // dentro de extensão
    assert_eq!(sub(&f, *b"ss01", &[3]), None);
    assert_eq!(sub(&f, *b"zzzz", &[1]), None);
}

#[test]
fn marca_sobre_base() {
    let bytes = build(FULL);
    let f = Font::parse(&bytes).unwrap();
    assert_eq!(f.mark_offset(1, 6), Some((40, 140)));
    assert_eq!(f.mark_offset(2, 6), None);
    assert_eq!(f.mark_offset(1, 3), None);
}

#[test]
fn recusas() {
    let good = build(FULL);
    let with = |at: usize, v: &[u8]| {
        let mut b = good.clone();
        b[at..at + v.len()].copy_from_slice(v);
        b
    };
    assert_eq!(
        Font::parse(&with(0, b"OTTO")).unwrap_err(),
        Error::UnsupportedCff
    );
    assert_eq!(
        Font::parse(&with(0, b"ttcf")).unwrap_err(),
        Error::UnsupportedFormat
    );
    assert_eq!(
        Font::parse(&with(0, b"abcd")).unwrap_err(),
        Error::Malformed
    );
    assert_eq!(Font::parse(&[]).unwrap_err(), Error::Malformed);
    assert_eq!(
        Font::parse(&good[..good.len() - 40]).unwrap_err(),
        Error::Malformed
    );
    // Renomeia `GPOS` (a primeira tabela, em ordem de etiqueta) para `fvar`.
    assert_eq!(
        Font::parse(&with(12, b"fvar")).unwrap_err(),
        Error::UnsupportedVariable
    );
    // Sem `cmap` (última na ordem de etiqueta: `maxp` troca por outra coisa).
    let mut b = good.clone();
    let n = usize::from(u16::from_be_bytes([b[4], b[5]]));
    let rec = (0..n)
        .map(|i| 12 + 16 * i)
        .find(|&r| &b[r..r + 4] == b"loca")
        .unwrap();
    b[rec..rec + 4].copy_from_slice(b"xxxx");
    assert_eq!(Font::parse(&b).unwrap_err(), Error::MissingTable);
    let huge = alloc::vec![0u8; crate::MAX_FONT_LEN + 1];
    assert_eq!(Font::parse(&huge).unwrap_err(), Error::TooLarge);
}

#[test]
fn glifo_fora_da_fonte_e_composto_circular() {
    let bytes = build(FULL);
    let f = Font::parse(&bytes).unwrap();
    let mut r = Rec::default();
    assert_eq!(f.outline(9, &mut r), Err(Error::Malformed));
    assert_eq!(f.glyph_bounds(9), None);
    // O glifo 7 passa a ser componente de si mesmo (o filho é o campo
    // `glyphIndex` do primeiro componente, em 14 bytes do glifo).
    let mut b = bytes.clone();
    let at = f.glyph_data(7).unwrap().as_ptr() as usize - bytes.as_ptr() as usize + 12;
    b[at..at + 2].copy_from_slice(&7u16.to_be_bytes());
    let f = Font::parse(&b).unwrap();
    assert_eq!(f.outline(7, &mut Rec::default()), Err(Error::TooLarge));
}

/// Gerador pseudoaleatório simples (xorshift), semente fixa.
pub(crate) struct Xs(pub(crate) u64);
impl Xs {
    pub(crate) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Percorre tudo o que a API expõe; só pode devolver erro, nunca entrar em
/// pânico nem ficar sem fim.
pub(crate) fn exercite(data: &[u8]) {
    let Ok(f) = Font::parse(data) else { return };
    let n = f.num_glyphs().min(300);
    let mut gs = Vec::new();
    for g in 0..n {
        let _ = f.outline(g, &mut Rec::default());
        let _ = f.glyph_bounds(g);
        let _ = (f.advance(g), f.left_side_bearing(g));
        gs.push(g);
        for h in 0..n.min(8) {
            let _ = f.kerning(g, h);
            let _ = f.mark_offset(g, h);
        }
    }
    for c in [
        'A',
        'f',
        'i',
        'Ж',
        'α',
        '\u{301}',
        '\u{1F600}',
        '\u{10FFFF}',
    ] {
        let _ = f.glyph_id(c);
    }
    for tag in [b"liga", b"ccmp", b"ss01", b"locl", b"calt"] {
        for w in gs.windows(3).take(200) {
            let _ = sub(&f, *tag, w);
        }
    }
}

#[test]
fn mutacoes_da_fonte_sintetica() {
    let mut rng = Xs(0x9E37_79B9_7F4A_7C15);
    for opts in [
        FULL,
        Opts {
            layout: false,
            cmap12: false,
            loca_long: false,
        },
    ] {
        let good = build(opts);
        exercite(&good);
        for _ in 0..4000 {
            let mut b = good.clone();
            for _ in 0..=rng.next() % 4 {
                let at = (rng.next() as usize) % b.len();
                b[at] = rng.next().to_le_bytes()[0];
            }
            if rng.next().is_multiple_of(8) {
                b.truncate((rng.next() as usize) % b.len());
            }
            exercite(&b);
        }
    }
}

/// A semente do fuzz (`fuzz/ofont/seeds/fonte/sintetica.ttf`) é a fonte de
/// teste; se `testfont` mudar, regenere com
/// `OFONT_REGENERA_SEMENTE=1 cargo test -p ofont semente_do_fuzz`.
#[test]
fn semente_do_fuzz_e_a_fonte_de_teste() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fuzz/ofont/seeds/fonte/sintetica.ttf"
    );
    let want = build(FULL);
    if std::env::var_os("OFONT_REGENERA_SEMENTE").is_some() {
        std::fs::write(path, &want).unwrap();
    }
    assert_eq!(std::fs::read(path).unwrap(), want);
}
