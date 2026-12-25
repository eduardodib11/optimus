//! Testes da T-720: os três arquivos de tema, a escala e as imagens de
//! referência de cada combinação.

// Contraste WCAG é conta de teste, no host.
#![allow(clippy::float_arithmetic, clippy::cast_precision_loss)]

use crate::*;
use alloc::string::{String, ToString};
use forge::{Canvas, Color, Face, Target, checksum};

const INTER: &[u8] = include_bytes!("../../../data/fonts/Inter-Regular.ttf");
const TEMAS: [(&str, &str); 3] = [
    ("optimus", include_str!("../../../data/themes/optimus.tema")),
    ("claro", include_str!("../../../data/themes/claro.tema")),
    (
        "contraste",
        include_str!("../../../data/themes/contraste.tema"),
    ),
];

fn tema(i: usize) -> Theme {
    Theme::parse(TEMAS[i].1).unwrap()
}

/// Luminância relativa (WCAG 2.2).
fn lum(c: Color) -> f64 {
    let ch = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.r) + 0.7152 * ch(c.g) + 0.0722 * ch(c.b)
}

fn contraste(a: Color, b: Color) -> f64 {
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn textos_e_estados_sao_legiveis_em_todos_os_temas() {
    for (i, (nome, _)) in TEMAS.iter().enumerate() {
        let t = tema(i);
        // 4,5:1 é o nível AA; o alto contraste exige o AAA (7:1).
        let min = if *nome == "contraste" { 7.0 } else { 4.5 };
        let textos = [t.text, t.text_dim, t.accent, t.accent_2, t.ok, t.alert];
        for fg in textos.into_iter().chain([t.copper, t.steel]) {
            for bg in [t.background, t.surface] {
                let c = contraste(fg, bg);
                assert!(c >= min, "{nome}: {fg:?} sobre {bg:?} dá {c:.2}");
            }
        }
    }
}

#[test]
fn arquivo_de_tema_invalido_e_recusado() {
    let bom = TEMAS[0].1;
    let n = bom.lines().count();
    let com = |extra: &str| Theme::parse(&[bom, extra].concat()).unwrap_err();
    let line = n + 1;
    assert_eq!(com("sem igual"), ThemeError::Syntax { line });
    assert_eq!(com("cor = #000000"), ThemeError::UnknownKey { line });
    assert_eq!(com("fundo = #000000"), ThemeError::DuplicateKey { line });
    assert_eq!(com("raio = 8"), ThemeError::DuplicateKey { line });
    for ruim in ["000000", "#00000", "#0000000", "#gg0000", "#+10000", "#ééé"] {
        let src = ["fundo = ", ruim].concat();
        assert_eq!(
            Theme::parse(&src),
            Err(ThemeError::BadValue { line: 1 }),
            "{ruim}"
        );
    }
    for ruim in [
        "raio = -1",
        "borda = 65",
        "raio = x",
        "vidro = 101",
        "profundidade = 65",
    ] {
        assert_eq!(
            Theme::parse(ruim),
            Err(ThemeError::BadValue { line: 1 }),
            "{ruim}"
        );
    }
    assert_eq!(Theme::parse(""), Err(ThemeError::MissingKey("fundo")));
    for chave in [
        "raio",
        "vidro",
        "profundidade",
        "cobre",
        "cobre-claro",
        "cobre-escuro",
        "aco",
        "aco-claro",
        "aco-escuro",
    ] {
        let sem: String = bom
            .lines()
            .filter(|l| l.split('=').next().map(str::trim) != Some(chave))
            .flat_map(|l| [l, "\n"])
            .collect();
        assert_eq!(Theme::parse(&sem), Err(ThemeError::MissingKey(chave)));
    }
    let longo: String = "#".repeat(MAX_THEME_LEN + 1);
    assert_eq!(Theme::parse(&longo), Err(ThemeError::TooLong));
}

#[test]
fn alto_contraste_nao_tem_vidro_degraus_nem_gradiente() {
    for (i, (nome, _)) in TEMAS.iter().enumerate() {
        let t = tema(i);
        if *nome == "contraste" {
            assert!(t.is_flat());
            assert_eq!((t.glass, t.depth), (100, 0));
            // Brilho e sombra iguais à base: o degradê do metal é chapado.
            assert_eq!([t.copper_light, t.copper_dark], [t.copper; 2]);
            assert_eq!([t.steel_light, t.steel_dark], [t.steel; 2]);
        } else {
            assert!(!t.is_flat());
            assert_eq!((t.glass, t.depth), (84, 4), "{nome}: ADR 0091, itens 7 e 8");
        }
    }
}

#[test]
fn escala_fica_entre_100_e_300_e_arredonda() {
    assert_eq!(Scale::new(0).percent(), 100);
    assert_eq!(Scale::new(9999).percent(), 300);
    assert_eq!(Scale::default(), Scale::new(100));
    let s = Scale::new(150);
    assert_eq!((s.px(1), s.px(-1), s.px(10), s.px(0)), (2, -2, 15, 0));
    assert_eq!(Scale::new(300).px(i32::MAX), MAX_DIM);
    assert_eq!(Scale::new(300).px(i32::MIN), -MAX_DIM);
}

/// Um painel com título, texto e três indicadores, nas cores do tema.
fn cena(th: &Theme) -> Tree {
    let mut t = Tree::new(Style {
        direction: Direction::Column,
        padding: Edges::all(8),
        gap: 6,
        background: Some(th.background),
        ..Style::default()
    });
    let painel = Style {
        direction: Direction::Column,
        padding: Edges::all(6),
        gap: 4,
        background: Some(th.surface),
        radius: th.radius,
        border: Some(Border {
            width: th.border_width,
            color: th.border,
        }),
        ..Style::default()
    };
    let p = t.add(t.root(), Kind::Box, painel).unwrap();
    for (texto, size, color) in [
        ("Optimus", 16, th.accent),
        ("Sistema em repouso", 12, th.text),
        ("Nuvem desligada", 10, th.text_dim),
    ] {
        let kind = Kind::Text {
            text: texto.to_string(),
            size,
            color,
        };
        t.add(p, kind, Style::default()).unwrap();
    }
    let linha = Style {
        height: Dim::Px(12),
        gap: 6,
        ..Style::default()
    };
    let l = t.add(t.root(), Kind::Box, linha).unwrap();
    for cor in [th.ok, th.accent_2, th.alert] {
        let s = Style {
            grow: 1,
            background: Some(cor),
            radius: th.radius / 2,
            ..Style::default()
        };
        t.add(l, Kind::Box, s).unwrap();
    }
    t
}

/// Desenha a cena de 200 x 110 px lógicos na escala dada.
fn render(th: &Theme, percent: u16) -> (i32, i32, alloc::vec::Vec<u32>) {
    let s = Scale::new(percent);
    let (w, h) = (s.px(200), s.px(110));
    let mut face = Face::new(ofont::Font::parse(INTER).unwrap(), 1 << 20);
    let mut t = cena(th).scaled(s);
    layout(&mut t, &face, w, h);
    let mut px = alloc::vec![0u32; (w * h) as usize];
    let mut tg = Target {
        pixels: &mut px,
        width: w,
        height: h,
        stride: w as usize,
    };
    paint(&t, &mut Canvas::new(&mut tg), &mut face);
    (w, h, px)
}

#[test]
fn escala_multiplica_o_layout() {
    let face = Face::new(ofont::Font::parse(INTER).unwrap(), 1 << 20);
    let th = tema(0);
    let logica = cena(&th);
    let mut t = logica.scaled(Scale::new(200));
    layout(&mut t, &face, 400, 220);
    let painel = t.rect(t.children(t.root())[0]).unwrap();
    let linha = t.rect(t.children(t.root())[1]).unwrap();
    assert_eq!((painel.x0, painel.y0, painel.x1), (16, 16, 384));
    assert_eq!((linha.y0 - painel.y1, linha.y1 - linha.y0), (12, 24));
    // A árvore lógica não muda.
    assert_eq!(logica.style(logica.root()).unwrap().gap, 6);
}

/// Somas das imagens: três temas (linhas) por 100, 200 e 300 % (colunas).
const REF: [[u64; 3]; 3] = [
    [
        0x3579_67e6_3730_afd8,
        0x6b2c_3cc4_7815_cdda,
        0x8184_5aef_d3f4_3186,
    ],
    [
        0xebb8_6b1d_df13_d6b4,
        0x5c6f_3eb3_2242_12af,
        0xbb68_bc07_65a4_457b,
    ],
    [
        0x6432_5a5a_4742_2148,
        0xd7a5_c128_0b2a_3c65,
        0xd2d4_6a9c_ae84_9818,
    ],
];

#[test]
fn tres_temas_nas_escalas_de_referencia() {
    let mut somas = [[0u64; 3]; 3];
    for (i, linha) in somas.iter_mut().enumerate() {
        for (soma, percent) in linha.iter_mut().zip([100, 200, 300]) {
            let (w, h, mut px) = render(&tema(i), percent);
            *soma = checksum(&Target {
                pixels: &mut px,
                width: w,
                height: h,
                stride: w as usize,
            });
        }
    }
    assert_eq!(somas, REF, "somas mudaram: {somas:#018x?}");
}
