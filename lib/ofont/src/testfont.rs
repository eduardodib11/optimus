//! Fonte sintética mínima para os testes e a semente do fuzz: monta os bytes
//! de uma fonte TrueType pequena com cada recurso que o parser lê.
//!
//! Glifos: 0 `.notdef` (vazio); 1 `A` (quadrado de pontos na curva); 2 `B`
//! (quadrado só com pontos fora da curva); 3 `f`; 4 `i`; 5 `fi`; 6 acento
//! (U+0301); 7 `Á` (composto de `A` e do acento, com escala); 8 `Ж`
//! (U+0416, só para o cmap).

use alloc::vec;
use alloc::vec::Vec;

#[derive(Default)]
struct Buf(Vec<u8>);

impl Buf {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn i16(&mut self, v: i16) -> &mut Self {
        self.u16(v.cast_unsigned())
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend_from_slice(v);
        self
    }
}

/// Glifo simples com coordenadas de 16 bits (sem as formas curtas).
fn simple(contours: &[&[(i16, i16, bool)]]) -> Vec<u8> {
    let pts: Vec<_> = contours.iter().flat_map(|c| c.iter().copied()).collect();
    let mut b = Buf::default();
    let x_min = pts.iter().map(|p| p.0).min().unwrap_or(0);
    let y_min = pts.iter().map(|p| p.1).min().unwrap_or(0);
    let x_max = pts.iter().map(|p| p.0).max().unwrap_or(0);
    let y_max = pts.iter().map(|p| p.1).max().unwrap_or(0);
    b.i16(i16::try_from(contours.len()).unwrap());
    b.i16(x_min).i16(y_min).i16(x_max).i16(y_max);
    let mut end = 0u16;
    for c in contours {
        end += u16::try_from(c.len()).unwrap();
        b.u16(end - 1);
    }
    b.u16(0); // sem instruções
    for p in &pts {
        b.u8(u8::from(p.2));
    }
    let mut prev = 0;
    for p in &pts {
        b.i16(p.0 - prev);
        prev = p.0;
    }
    prev = 0;
    for p in &pts {
        b.i16(p.1 - prev);
        prev = p.1;
    }
    b.0
}

const SQUARE: [(i16, i16, bool); 4] = [
    (0, 0, true),
    (100, 0, true),
    (100, 100, true),
    (0, 100, true),
];
const ROUND: [(i16, i16, bool); 4] = [
    (0, 0, false),
    (100, 0, false),
    (100, 100, false),
    (0, 100, false),
];

/// `Á`: `A` no lugar e o acento deslocado em (10, 120) e com escala 0,5.
fn composite() -> Vec<u8> {
    let mut b = Buf::default();
    b.i16(-1).i16(0).i16(0).i16(110).i16(170);
    // ARG_1_AND_2_ARE_WORDS | ARGS_ARE_XY_VALUES | MORE_COMPONENTS
    b.u16(0x0023).u16(1).i16(0).i16(0);
    // ARG_1_AND_2_ARE_WORDS | ARGS_ARE_XY_VALUES | WE_HAVE_A_SCALE
    b.u16(0x000B).u16(6).i16(10).i16(120).i16(0x2000);
    b.0
}

/// Opções do que a fonte de teste contém.
#[derive(Clone, Copy)]
pub struct Opts {
    /// `cmap` com formato 12 (senão só o formato 4).
    pub cmap12: bool,
    /// `loca` longo.
    pub loca_long: bool,
    /// `GPOS` e `GSUB` (senão, tabela `kern` antiga).
    pub layout: bool,
}

pub const FULL: Opts = Opts {
    cmap12: true,
    loca_long: true,
    layout: true,
};

fn coverage(glyphs: &[u16]) -> Vec<u8> {
    let mut b = Buf::default();
    b.u16(1).u16(u16::try_from(glyphs.len()).unwrap());
    for &g in glyphs {
        b.u16(g);
    }
    b.0
}

/// Subtabela de ajuste de pares, formato 1: `A` seguido de `B` desloca -50.
fn pair1() -> Vec<u8> {
    let mut b = Buf::default();
    b.u16(1).u16(12).u16(4).u16(0).u16(1).u16(18);
    // cobertura em 12 (6 bytes), conjunto de pares em 18
    b.bytes(&coverage(&[1]));
    b.u16(1).u16(2).i16(-50);
    b.0
}

/// Segunda subtabela do mesmo lookup com o par (1, 2): não vale, porque a
/// primeira que casa encerra o lookup.
fn pair1_sombra() -> Vec<u8> {
    let mut b = pair1();
    let n = b.len();
    b[n - 2..].copy_from_slice(&(-7i16).to_be_bytes());
    b
}

/// Subtabela de ajuste de pares, formato 2: classe 1 (`B`) seguida da
/// classe 1 (`A`) desloca -30; os outros pares 0.
fn pair2() -> Vec<u8> {
    let mut b = Buf::default();
    // cabeçalho: formato, cobertura, vf1, vf2, classdef1, classdef2, n1, n2
    b.u16(2).u16(24).u16(4).u16(0).u16(30).u16(38).u16(2).u16(2);
    // registros: 2x2 valores de 1 campo (8 bytes) em 16
    b.i16(0).i16(0).i16(0).i16(-30);
    // cobertura em 24 ({B}), classdef1 em 30, classdef2 em 38
    b.bytes(&coverage(&[2]));
    b.u16(1).u16(2).u16(1).u16(1); // classdef 1: B -> 1
    b.u16(1).u16(1).u16(1).u16(1); // classdef 1: A -> 1
    b.0
}

fn mark_base() -> Vec<u8> {
    let mut b = Buf::default();
    // formato, markCoverage, baseCoverage, classes, markArray, baseArray
    b.u16(1).u16(12).u16(18).u16(1).u16(24).u16(36);
    b.bytes(&coverage(&[6])); // 12..18
    b.bytes(&coverage(&[1])); // 18..24
    b.u16(1).u16(0).u16(6); // markArray em 24: 1 marca, classe 0, âncora em +6
    b.u16(1).i16(20).i16(-10); // âncora da marca (12 bytes de array + 6)
    b.u16(1).u16(4); // baseArray em 36: 1 base, âncora em +4
    b.u16(1).i16(60).i16(130); // âncora da base
    b.0
}

fn lookup_list(lookups: &[(u16, Vec<Vec<u8>>)]) -> Vec<u8> {
    let mut head = Buf::default();
    head.u16(u16::try_from(lookups.len()).unwrap());
    let mut body = Buf::default();
    let base = 2 + 2 * lookups.len();
    for (ty, subs) in lookups {
        head.u16(u16::try_from(base + body.0.len()).unwrap());
        body.u16(*ty).u16(0).u16(u16::try_from(subs.len()).unwrap());
        let sub_base = 6 + 2 * subs.len();
        let mut at = sub_base;
        for s in subs {
            body.u16(u16::try_from(at).unwrap());
            at += s.len();
        }
        for s in subs {
            body.bytes(s);
        }
    }
    head.bytes(&body.0);
    head.0
}

/// Envolve uma subtabela de tipo `real` numa extensão (tipo `ext`).
fn extension(real: u16, sub: &[u8]) -> Vec<u8> {
    let mut b = Buf::default();
    b.u16(1).u16(real).u32(8).bytes(sub);
    b.0
}

fn feature_list(features: &[(&[u8; 4], &[u16])]) -> Vec<u8> {
    let mut head = Buf::default();
    head.u16(u16::try_from(features.len()).unwrap());
    let mut body = Buf::default();
    let base = 2 + 6 * features.len();
    for (tag, lookups) in features {
        head.bytes(*tag)
            .u16(u16::try_from(base + body.0.len()).unwrap());
        body.u16(0).u16(u16::try_from(lookups.len()).unwrap());
        for &l in *lookups {
            body.u16(l);
        }
    }
    head.bytes(&body.0);
    head.0
}

fn layout_table(features: &[u8], lookups: &[u8]) -> Vec<u8> {
    let mut b = Buf::default();
    // versão 1.0, script list vazia em 10, características e lookups depois
    let feat_off = 10 + 2;
    b.u16(1)
        .u16(0)
        .u16(10)
        .u16(u16::try_from(feat_off).unwrap());
    b.u16(u16::try_from(feat_off + features.len()).unwrap());
    b.u16(0); // script list: 0 scripts
    b.bytes(features).bytes(lookups);
    b.0
}

fn gpos() -> Vec<u8> {
    let lookups = lookup_list(&[
        (2, vec![pair1(), pair1_sombra()]),
        (9, vec![extension(2, &pair2())]),
        (4, vec![mark_base()]),
    ]);
    // Como nas fontes reais, mais de um registro `kern` (um por script)
    // aponta para os mesmos lookups.
    layout_table(
        &feature_list(&[(b"kern", &[0, 1]), (b"kern", &[1, 0]), (b"mark", &[2])]),
        &lookups,
    )
}

fn gsub() -> Vec<u8> {
    // ligadura f + i -> fi
    let mut lig = Buf::default();
    lig.u16(1).u16(8).u16(1).u16(14);
    // cobertura em 8 (6 bytes)
    lig.bytes(&coverage(&[3]));
    lig.u16(1).u16(4); // conjunto em 14: 1 ligadura em +4
    lig.u16(5).u16(2).u16(4); // fi, 2 componentes, o segundo é `i`
    // múltipla: Á -> A + acento
    let mut mult = Buf::default();
    mult.u16(1).u16(8).u16(1).u16(14);
    mult.bytes(&coverage(&[7]));
    mult.u16(2).u16(1).u16(6);
    // simples (delta +1): A -> B, dentro de uma extensão
    let mut single = Buf::default();
    single.u16(1).u16(6).i16(1);
    single.bytes(&coverage(&[1]));
    let lookups = lookup_list(&[
        (4, vec![lig.0]),
        (2, vec![mult.0]),
        (7, vec![extension(1, &single.0)]),
    ]);
    layout_table(
        &feature_list(&[(b"liga", &[0]), (b"ccmp", &[1]), (b"ss01", &[2])]),
        &lookups,
    )
}

fn cmap(opts: Opts) -> Vec<u8> {
    // (ponto de código, glifo), em ordem crescente
    let map: [(u32, u16); 7] = [
        (0x41, 1),
        (0x42, 2),
        (0x66, 3),
        (0x69, 4),
        (0x301, 6),
        (0xC1, 7),
        (0x416, 8),
    ];
    let mut sorted = map;
    sorted.sort_unstable();
    // formato 4: um segmento por entrada mais o final, com delta
    let mut f4 = Buf::default();
    let segs = sorted.len() + 1;
    let seg_x2 = u16::try_from(2 * segs).unwrap();
    f4.u16(4)
        .u16(u16::try_from(16 + 8 * segs).unwrap())
        .u16(0)
        .u16(seg_x2);
    f4.u16(0).u16(0).u16(0);
    for (cp, _) in &sorted {
        f4.u16(u16::try_from(*cp).unwrap());
    }
    f4.u16(0xFFFF).u16(0);
    for (cp, _) in &sorted {
        f4.u16(u16::try_from(*cp).unwrap());
    }
    f4.u16(0xFFFF);
    for (cp, g) in &sorted {
        f4.u16(g.wrapping_sub(u16::try_from(*cp).unwrap()));
    }
    f4.u16(1);
    for _ in 0..segs {
        f4.u16(0);
    }
    let mut f12 = Buf::default();
    f12.u16(12)
        .u16(0)
        .u32(u32::try_from(16 + 12 * (sorted.len() + 1)).unwrap())
        .u32(0);
    f12.u32(u32::try_from(sorted.len() + 1).unwrap());
    for (cp, g) in &sorted {
        f12.u32(*cp).u32(*cp).u32(u32::from(*g));
    }
    f12.u32(0x1_F600).u32(0x1_F600).u32(1);
    let mut b = Buf::default();
    if opts.cmap12 {
        b.u16(0)
            .u16(2)
            .u16(3)
            .u16(1)
            .u32(20)
            .u16(3)
            .u16(10)
            .u32(u32::try_from(20 + f4.0.len()).unwrap());
        b.bytes(&f4.0).bytes(&f12.0);
    } else {
        b.u16(0).u16(1).u16(3).u16(1).u32(12);
        b.bytes(&f4.0);
    }
    b.0
}

/// Os bytes da fonte de teste.
#[allow(clippy::too_many_lines)]
pub fn build(opts: Opts) -> Vec<u8> {
    let glyphs: [Vec<u8>; 9] = [
        vec![],
        simple(&[&SQUARE]),
        simple(&[&ROUND]),
        simple(&[&[(10, 0, true), (30, 0, true), (30, 90, true), (10, 90, true)]]),
        simple(&[&[(10, 0, true), (30, 0, true), (30, 70, true), (10, 70, true)]]),
        simple(&[&[(0, 0, true), (80, 0, true), (80, 90, true), (0, 90, true)]]),
        simple(&[&[(0, 0, true), (20, 0, true), (20, 20, true), (0, 20, true)]]),
        composite(),
        vec![],
    ];
    let mut glyf = Buf::default();
    let mut offsets = vec![0u32];
    for g in &glyphs {
        glyf.bytes(g);
        while glyf.0.len() % 4 != 0 {
            glyf.u8(0);
        }
        offsets.push(u32::try_from(glyf.0.len()).unwrap());
    }
    let mut loca = Buf::default();
    for o in &offsets {
        if opts.loca_long {
            loca.u32(*o);
        } else {
            loca.u16(u16::try_from(o / 2).unwrap());
        }
    }
    let mut head = Buf::default();
    head.u32(0x0001_0000)
        .u32(0)
        .u32(0)
        .u32(0x5F0F_3CF5)
        .u16(0)
        .u16(1000);
    head.bytes(&[0; 16]).i16(0).i16(0).i16(110).i16(170);
    head.u16(0)
        .u16(8)
        .i16(2)
        .i16(i16::from(opts.loca_long))
        .i16(0);
    let mut hhea = Buf::default();
    hhea.u32(0x0001_0000).i16(800).i16(-200).i16(90);
    hhea.bytes(&[0; 24]).u16(3);
    let mut maxp = Buf::default();
    maxp.u32(0x0001_0000).u16(9);
    maxp.bytes(&[0; 26]);
    let mut hmtx = Buf::default();
    hmtx.u16(500).i16(0).u16(600).i16(0).u16(700).i16(10);
    for _ in 3..9 {
        hmtx.i16(5);
    }
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap(opts)),
        (b"glyf", glyf.0),
        (b"head", head.0),
        (b"hhea", hhea.0),
        (b"hmtx", hmtx.0),
        (b"loca", loca.0),
        (b"maxp", maxp.0),
    ];
    if opts.layout {
        tables.push((b"GPOS", gpos()));
        tables.push((b"GSUB", gsub()));
    } else {
        // `kern` antigo: um par (A, B) = -70 e um par de eixo cruzado ignorado
        let mut k = Buf::default();
        k.u16(0).u16(2);
        k.u16(0)
            .u16(20)
            .u16(1)
            .u16(1)
            .u16(0)
            .u16(0)
            .u16(0)
            .u16(1)
            .u16(2)
            .i16(-70);
        k.u16(0)
            .u16(20)
            .u16(0x0005)
            .u16(1)
            .u16(0)
            .u16(0)
            .u16(0)
            .u16(1)
            .u16(2)
            .i16(-99);
        tables.push((b"kern", k.0));
    }
    tables.sort_by_key(|t| *t.0);
    let mut out = Buf::default();
    out.u32(0x0001_0000)
        .u16(u16::try_from(tables.len()).unwrap())
        .u16(0)
        .u16(0)
        .u16(0);
    let mut at = 12 + 16 * tables.len();
    for (tag, t) in &tables {
        out.bytes(*tag)
            .u32(0)
            .u32(u32::try_from(at).unwrap())
            .u32(u32::try_from(t.len()).unwrap());
        at += t.len().next_multiple_of(4);
    }
    for (_, t) in &tables {
        out.bytes(t);
        while out.0.len() % 4 != 0 {
            out.u8(0);
        }
    }
    out.0
}
