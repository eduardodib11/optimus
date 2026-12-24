//! Texto: shaping, hinting, cache e imagens de referência (fontes reais de
//! `data/fonts`, as mesmas que o `xtask check` confere por SHA-256).

use crate::*;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use ofont::Font;

const INTER: &[u8] = include_bytes!("../../../data/fonts/Inter-Regular.ttf");
const MONO: &[u8] = include_bytes!("../../../data/fonts/JetBrainsMono-Regular.ttf");

fn face(d: &'static [u8]) -> Face<'static> {
    Face::new(Font::parse(d).unwrap(), 1 << 20)
}

fn px(n: i32) -> Fx {
    from_px(n)
}

fn draw(f: &mut Face<'_>, text: &str, size: Fx, w: i32, h: i32) -> Vec<u32> {
    let mut buf = vec![0u32; (w * h) as usize];
    let mut t = Target {
        pixels: &mut buf,
        width: w,
        height: h,
        stride: w as usize,
    };
    let mut c = Canvas::new(&mut t);
    f.draw(
        &mut c,
        px(2),
        px(h * 3 / 4),
        text,
        Style::new(size),
        &Paint::Solid(Color::rgb(255, 255, 255)),
    );
    buf
}

fn pixels(w: i32, h: i32, f: impl FnOnce(&mut Canvas<'_, '_>)) -> Vec<u32> {
    let mut buf = vec![0u32; (w * h) as usize];
    let mut t = Target {
        pixels: &mut buf,
        width: w,
        height: h,
        stride: w as usize,
    };
    f(&mut Canvas::new(&mut t));
    buf
}

fn sum(buf: &[u32], w: i32, h: i32) -> u64 {
    let mut b = buf.to_vec();
    checksum(&Target {
        pixels: &mut b,
        width: w,
        height: h,
        stride: w as usize,
    })
}

const WHITE: Paint = Paint::Solid(Color::rgb(255, 255, 255));

#[test]
fn avanco_sem_kerning_nem_ligadura_e_a_soma_das_unidades() {
    let f = face(INTER);
    // Inter tem 2048 unidades por em: a 256 px cada unidade vale 1/8 de
    // pixel, exato em ponto fixo (32 unidades de Fx).
    assert_eq!(f.font().units_per_em(), 2048);
    let mut st = Style::new(MAX_SIZE);
    st.features = Features {
        ligatures: false,
        kerning: false,
        tabular: false,
    };
    let soma: i32 = "Hello"
        .chars()
        .map(|c| i32::from(f.font().advance(f.font().glyph_id(c))))
        .sum();
    assert_eq!(f.measure("Hello", st), 32 * soma);
}

#[test]
fn kerning_aproxima_o_par_av() {
    let f = face(INTER);
    let (a, v) = (f.font().glyph_id('A'), f.font().glyph_id('V'));
    assert!(f.font().kerning(a, v) < 0, "Inter deve ter kerning de A V");
    let mut sem = Style::new(px(32));
    sem.features.kerning = false;
    let com = Style::new(px(32));
    assert!(f.measure("AV", com) < f.measure("AV", sem));
    // O deslocamento do segundo glifo é exatamente o avanço + kerning.
    let s = f.shape("AV", Style::new(MAX_SIZE));
    let esperado = i32::from(f.font().advance(a)) + f.font().kerning(a, v);
    assert_eq!(s.glyphs[1].x, 32 * esperado);
}

#[test]
fn ccmp_compoe_letra_e_acento() {
    let f = face(INTER);
    let st = Style::new(px(20));
    // "e" + U+0301 vira o glifo de "é" (ccmp); iguala a letra pré-composta.
    let a = f.shape("e\u{301}", st);
    let b = f.shape("\u{e9}", st);
    assert_eq!(a, b);
    assert_eq!(a.glyphs.len(), 1);
}

#[test]
fn marca_combinante_sem_composta_vai_sobre_a_base_sem_avanco() {
    let f = face(INTER);
    let st = Style::new(MAX_SIZE);
    // Alfa + tonos: sem glifo composto para a sequência.
    let s = f.shape("\u{3b1}\u{301}", st);
    assert_eq!(s.glyphs.len(), 2);
    let alfa = f.font().advance(f.font().glyph_id('\u{3b1}'));
    // A marca não avança a caneta: o trecho tem o avanço só da base.
    assert_eq!(s.advance, 32 * i32::from(alfa));
    assert!(s.glyphs[1].y != 0 || s.glyphs[1].x != 0);
}

#[test]
fn controles_sao_ignorados_e_zwnj_quebra_ligadura() {
    let f = face(INTER);
    let st = Style::new(px(16));
    assert_eq!(f.shape("a\nb\t\u{ad}", st), f.shape("ab", st));
    assert_eq!(f.shape("", st), Shaped::default());
    // ZWNJ some do resultado.
    assert_eq!(f.shape("a\u{200c}b", st).glyphs.len(), 2);
}

#[test]
fn fonte_monoespacada_tem_avanco_fixo() {
    let f = face(MONO);
    let st = Style::new(px(14));
    let adv: Vec<u16> = "iW.m"
        .chars()
        .map(|c| f.font().advance(f.font().glyph_id(c)))
        .collect();
    assert!(adv[0] > 0 && adv.iter().all(|&a| a == adv[0]));
    let s = f.shape("iiWW.m", st);
    // Cada glifo cai na mesma coluna que 0, 1, 2... avanços (arredondado).
    let um = f.shape("i", st).advance;
    for (k, g) in s.glyphs.iter().enumerate() {
        let k = i32::try_from(k).unwrap();
        assert!((g.x - k * um).abs() <= k, "coluna {k}");
    }
}

#[test]
fn numeros_tabulares_tem_mesma_largura() {
    let f = face(INTER);
    let mut st = Style::new(px(16));
    st.features.tabular = true;
    assert_eq!(f.measure("1111", st), f.measure("0000", st));
}

#[test]
fn tamanho_e_limitado_e_trecho_longo_e_cortado() {
    let f = face(INTER);
    assert_eq!(
        f.measure("Hg", Style::new(0)),
        f.measure("Hg", Style::new(MIN_SIZE))
    );
    assert_eq!(
        f.measure("Hg", Style::new(i32::MAX)),
        f.measure("Hg", Style::new(MAX_SIZE))
    );
    let longo: String = core::iter::repeat_n('a', MAX_CHARS + 100).collect();
    assert_eq!(f.shape(&longo, Style::new(px(10))).glyphs.len(), MAX_CHARS);
}

#[test]
fn hinting_alinha_a_maiuscula_a_grade() {
    let mut f = face(INTER);
    let h = f.font().glyph_id('H');
    let cap = f.font().glyph_bounds(h).unwrap();
    for s in 9..=20 {
        let mask = f.glyph_mask(h, Style::new(px(s))).clone();
        // Pé na linha de base e topo na altura da maiúscula, em pixel inteiro.
        assert_eq!(mask.top() + mask.height(), 0, "base a {s} px");
        let alvo = (i64::from(cap.y_max) * i64::from(s) * 2 + 2048) / 4096;
        assert_eq!(i64::from(-mask.top()), alvo, "altura a {s} px");
        // Bordas na grade: nenhuma linha parcial em cima nem embaixo (a
        // primeira e a segunda linha são iguais, a última e a penúltima também).
        let w = mask.width() as usize;
        let d = mask.data();
        assert_eq!(d[..w], d[w..2 * w], "topo borrado a {s} px");
        assert_eq!(
            d[d.len() - w..],
            d[d.len() - 2 * w..d.len() - w],
            "pé a {s} px"
        );
    }
}

#[test]
fn hinting_nunca_apaga_haste_horizontal() {
    let mut f = face(INTER);
    // O travessão do "e" e da barra do "T" não somem em tamanho pequeno.
    for c in ['e', 'T', 'E', 'z', '='] {
        let g = f.font().glyph_id(c);
        for s in 8..=14 {
            let m = f.glyph_mask(g, Style::new(px(s)));
            assert!(m.width() > 0 && m.height() > 0, "{c} a {s} px");
            let linhas_cheias = m
                .data()
                .chunks(m.width() as usize)
                .filter(|r| r.iter().filter(|&&a| a >= 200).count() >= 3)
                .count();
            assert!(linhas_cheias >= 1, "{c} a {s} px sem haste horizontal");
        }
    }
}

#[test]
fn sem_hinting_o_glifo_nao_e_alinhado() {
    let mut f = face(INTER);
    let h = f.font().glyph_id('H');
    let mut st = Style::new(px(13));
    let com = f.glyph_mask(h, st).clone();
    st.hint = false;
    let sem = f.glyph_mask(h, st).clone();
    assert_ne!(com, sem);
}

#[test]
fn cache_acerta_na_segunda_vez_e_respeita_o_teto() {
    let mut f = face(INTER);
    let _ = draw(&mut f, "Optimus OS", px(16), 120, 24);
    let (h0, m0) = f.cache_stats();
    let _ = draw(&mut f, "Optimus OS", px(16), 120, 24);
    let (h1, m1) = f.cache_stats();
    assert_eq!(m1, m0, "segunda vez não desenha de novo");
    assert!(h1 > h0);

    // Teto pequeno: o cache nunca passa do teto mais a última entrada.
    let mut p = Face::new(Font::parse(INTER).unwrap(), 4096);
    for s in 10..40 {
        let _ = draw(&mut p, "Cache de glifos 0123456789", px(s), 400, 64);
        assert!(
            p.cached_bytes() <= 4096 + 64 + 64 * 64,
            "{}",
            p.cached_bytes()
        );
    }
    assert!(p.cached_glyphs() > 0);
    p.clear_cache();
    assert_eq!((p.cached_glyphs(), p.cached_bytes()), (0, 0));
}

#[test]
fn cache_remove_o_menos_recente() {
    let mut f = Face::new(Font::parse(INTER).unwrap(), 1 << 20);
    let (a, b) = (f.font().glyph_id('a'), f.font().glyph_id('b'));
    let (sa, sb) = (Style::new(px(20)), Style::new(px(21)));
    f.glyph_mask(a, sa);
    f.glyph_mask(b, sb);
    let um = f.cached_bytes();
    // Teto que só cabe uma das duas: ao inserir a terceira sai a mais antiga.
    let mut g = Face::new(Font::parse(INTER).unwrap(), um - 1);
    g.glyph_mask(a, sa);
    g.glyph_mask(b, sb);
    let (_, m) = g.cache_stats();
    g.glyph_mask(b, sb); // recente: ainda está
    assert_eq!(g.cache_stats().1, m);
    g.glyph_mask(a, sa); // foi removida: desenha de novo
    assert_eq!(g.cache_stats().1, m + 1);
}

#[test]
fn texto_respeita_recorte() {
    let mut f = face(INTER);
    let buf = pixels(80, 30, |c| {
        c.run(&[Command::PushClip(Rect::new(0, 0, 20, 30))]);
        f.draw(c, px(2), px(22), "Optimus", Style::new(px(20)), &WHITE);
    });
    let fora = (0..30).any(|y| (20..80).any(|x| buf[(y * 80 + x) as usize] != 0));
    let dentro = (0..30).any(|y| (0..20).any(|x| buf[(y * 80 + x) as usize] != 0));
    assert!(!fora && dentro);
}

#[test]
fn texto_com_gradiente_e_alfa() {
    let mut f = face(INTER);
    let meia = Paint::Solid(Color::rgba(255, 255, 255, 128));
    let buf = pixels(40, 24, |c| {
        f.draw(c, px(2), px(18), "H", Style::new(px(16)), &meia);
    });
    assert!(buf.iter().all(|&p| (p >> 24) <= 128));
    assert!(buf.iter().any(|&p| (p >> 24) >= 127));
}

#[test]
fn todos_os_glifos_desenham_sem_falhar() {
    for d in [INTER, MONO] {
        let mut f = Face::new(Font::parse(d).unwrap(), 1 << 20);
        let n = f.font().num_glyphs();
        for gid in 0..n {
            let _ = f.glyph_mask(gid, Style::new(px(12)));
            if gid % 64 == 0 {
                f.clear_cache();
            }
        }
    }
}

#[test]
fn metricas_de_linha() {
    let f = face(INTER);
    let m = f.metrics(Style::new(px(16)));
    assert!(m.ascent > 0 && m.descent > 0);
    assert_eq!(m.height(), m.ascent + m.descent + m.gap);
    // Em torno de 1,2 a 1,3 em para a linha do Inter.
    assert!(m.height() > px(18) && m.height() < px(22), "{}", m.height());
}

/// Imagens de referência: o mesmo texto, fonte e tamanho dão sempre os
/// mesmos pixels. Se mudar de propósito, atualize as somas.
#[test]
fn imagens_de_referencia() {
    let casos: [(&'static [u8], &str, i32, i32); 6] = [
        (INTER, "Optimus OS", 13, 0),
        (INTER, "Olá, mundo! 0123456789", 16, 0),
        (
            INTER,
            "\u{393}\u{3b5}\u{3b9}\u{3ac} \u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}",
            20,
            0,
        ),
        (INTER, "AV To fi e\u{301}", 32, 0),
        (MONO, "fn main() { let x = 42; }", 14, 0),
        (INTER, "Faixa de Confiança", 11, 0),
    ];
    let esperado: [u64; 6] = [
        0xaabc_e441_3aab_ed55,
        0xb250_0969_b03e_83e1,
        0x35c1_6f1f_aeee_80a9,
        0xc4fe_c227_18e8_167d,
        0x1cb8_4e51_6c5a_a3c5,
        0x4b07_831d_55a9_eb8d,
    ];
    let mut got = [0u64; 6];
    for (i, (d, t, s, _)) in casos.iter().enumerate() {
        let mut f = Face::new(Font::parse(d).unwrap(), 1 << 20);
        let (w, h) = (360, 56);
        let buf = pixels(w, h, |c| {
            f.draw(c, px(3), px(40), t, Style::new(px(*s)), &WHITE);
        });
        assert!(buf.iter().any(|&p| p != 0));
        got[i] = sum(&buf, w, h);
        // Deterministico: um segundo desenho, com cache quente, é igual.
        let again = pixels(w, h, |c| {
            f.draw(c, px(3), px(40), t, Style::new(px(*s)), &WHITE);
        });
        assert_eq!(sum(&again, w, h), got[i]);
    }
    assert_eq!(got, esperado);
}
