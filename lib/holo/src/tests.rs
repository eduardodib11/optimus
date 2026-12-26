//! Testes: layout exato, animação, redução de movimento e imagem de
//! referência por soma de verificação.

use crate::*;
use alloc::string::ToString;
use alloc::vec;
use forge::{Canvas, Color, Face, Rect, Target, checksum};

const INTER: &[u8] = include_bytes!("../../../data/fonts/Inter-Regular.ttf");

/// Medidor fixo: 8 px por caractere, altura igual ao tamanho.
struct Fixed;
impl Measure for Fixed {
    fn text(&self, text: &str, size: i32) -> (i32, i32) {
        (8 * text.chars().count() as i32, size)
    }
}

fn boxed(w: i32, h: i32) -> Style {
    Style {
        width: Dim::Px(w),
        height: Dim::Px(h),
        ..Style::default()
    }
}

fn rect(t: &Tree, id: NodeId) -> Rect {
    t.rect(id).unwrap()
}

fn r(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
    Rect::new(x0, y0, x1, y1)
}

#[test]
fn linha_com_crescer_reparte_o_resto_sem_perder_pixel() {
    let mut t = Tree::new(Style::default());
    let root = t.root();
    let mk = |g| Style {
        grow: g,
        height: Dim::Px(10),
        ..Style::default()
    };
    let a = t.add(root, Kind::Box, mk(1)).unwrap();
    let b = t.add(root, Kind::Box, mk(1)).unwrap();
    let c = t.add(root, Kind::Box, mk(1)).unwrap();
    layout(&mut t, &Fixed, 100, 10);
    // 100 / 3 = 33 com resto 1, que vai ao primeiro.
    assert_eq!(rect(&t, a), r(0, 0, 34, 10));
    assert_eq!(rect(&t, b), r(34, 0, 67, 10));
    assert_eq!(rect(&t, c), r(67, 0, 100, 10));
}

#[test]
fn crescer_proporcional_e_base() {
    let mut t = Tree::new(Style {
        gap: 10,
        ..Style::default()
    });
    let root = t.root();
    let a = t
        .add(
            root,
            Kind::Box,
            Style {
                basis: Dim::Px(20),
                grow: 1,
                ..Style::default()
            },
        )
        .unwrap();
    let b = t
        .add(
            root,
            Kind::Box,
            Style {
                basis: Dim::Px(20),
                grow: 3,
                ..Style::default()
            },
        )
        .unwrap();
    layout(&mut t, &Fixed, 130, 5);
    // livre = 130 - 40 - 10 = 80 → 20 e 60.
    assert_eq!(rect(&t, a), r(0, 0, 40, 5));
    assert_eq!(rect(&t, b), r(50, 0, 130, 5));
}

#[test]
fn encolher_proporcional_a_base() {
    let mut t = Tree::new(Style::default());
    let root = t.root();
    let a = t.add(root, Kind::Box, boxed(100, 4)).unwrap();
    let b = t.add(root, Kind::Box, boxed(50, 4)).unwrap();
    layout(&mut t, &Fixed, 90, 4);
    // faltam 60: 40 e 20.
    assert_eq!(rect(&t, a), r(0, 0, 60, 4));
    assert_eq!(rect(&t, b), r(60, 0, 90, 4));
}

#[test]
fn coluna_com_padding_margem_e_gap() {
    let mut t = Tree::new(Style {
        direction: Direction::Column,
        padding: Edges::all(5),
        gap: 3,
        ..Style::default()
    });
    let root = t.root();
    let a = t
        .add(
            root,
            Kind::Box,
            Style {
                height: Dim::Px(10),
                margin: Edges {
                    l: 2,
                    t: 1,
                    r: 4,
                    b: 1,
                },
                ..Style::default()
            },
        )
        .unwrap();
    let b = t.add(root, Kind::Box, boxed(20, 10)).unwrap();
    layout(&mut t, &Fixed, 60, 60);
    // a estica no cruzado: 60 - 10 - 2 - 4 = 44.
    assert_eq!(rect(&t, a), r(7, 6, 51, 16));
    assert_eq!(
        rect(&t, b),
        r(5, 5 + 1 + 10 + 1 + 3, 25, 5 + 1 + 10 + 1 + 3 + 10)
    );
}

#[test]
fn justificacao_no_eixo_principal() {
    let casos = [
        (Justify::Start, [0, 20, 40]),
        (Justify::Center, [20, 40, 60]),
        (Justify::End, [40, 60, 80]),
        (Justify::SpaceBetween, [0, 40, 80]),
        (Justify::SpaceAround, [6, 39, 72]),
        (Justify::SpaceEvenly, [10, 40, 70]),
    ];
    for (j, xs) in casos {
        let mut t = Tree::new(Style {
            justify: j,
            ..Style::default()
        });
        let root = t.root();
        let ids: alloc::vec::Vec<_> = (0..3)
            .map(|_| t.add(root, Kind::Box, boxed(20, 5)).unwrap())
            .collect();
        layout(&mut t, &Fixed, 100, 5);
        let got: alloc::vec::Vec<i32> = ids.iter().map(|&i| rect(&t, i).x0).collect();
        assert_eq!(got, xs, "{j:?}");
    }
}

#[test]
fn alinhamento_cruzado() {
    for (a, y0, y1) in [
        (Align::Start, 0, 10),
        (Align::Center, 20, 30),
        (Align::End, 40, 50),
        (Align::Stretch, 0, 50),
    ] {
        let mut t = Tree::new(Style {
            align: a,
            ..Style::default()
        });
        let root = t.root();
        let s = if a == Align::Stretch {
            Style {
                width: Dim::Px(10),
                ..Style::default()
            }
        } else {
            boxed(10, 10)
        };
        let c = t.add(root, Kind::Box, s).unwrap();
        layout(&mut t, &Fixed, 100, 50);
        assert_eq!(rect(&t, c), r(0, y0, 10, y1), "{a:?}");
    }
}

#[test]
fn align_self_vence_o_do_pai() {
    let mut t = Tree::new(Style {
        align: Align::Start,
        ..Style::default()
    });
    let root = t.root();
    let c = t
        .add(
            root,
            Kind::Box,
            Style {
                align_self: Some(Align::End),
                ..boxed(10, 10)
            },
        )
        .unwrap();
    layout(&mut t, &Fixed, 100, 50);
    assert_eq!(rect(&t, c), r(0, 40, 10, 50));
}

#[test]
fn texto_e_tamanho_natural_aninhado() {
    let mut t = Tree::new(Style {
        align: Align::Start,
        ..Style::default()
    });
    let root = t.root();
    let card = t
        .add(
            root,
            Kind::Box,
            Style {
                padding: Edges::all(4),
                direction: Direction::Column,
                align: Align::Start,
                ..Style::default()
            },
        )
        .unwrap();
    let a = t
        .add(
            card,
            Kind::Text {
                text: "abcd".to_string(),
                size: 12,
                color: Color::rgb(255, 255, 255),
            },
            Style::default(),
        )
        .unwrap();
    let b = t
        .add(
            card,
            Kind::Text {
                text: "ab".to_string(),
                size: 10,
                color: Color::rgb(255, 255, 255),
            },
            Style::default(),
        )
        .unwrap();
    layout(&mut t, &Fixed, 200, 100);
    assert_eq!(rect(&t, card), r(0, 0, 32 + 8, 22 + 8));
    assert_eq!(rect(&t, a), r(4, 4, 36, 16));
    assert_eq!(rect(&t, b), r(4, 16, 20, 26));
}

#[test]
fn borda_conta_como_enchimento() {
    let mut t = Tree::new(Style {
        border: Some(Border {
            width: 2,
            color: Color::rgb(1, 2, 3),
        }),
        padding: Edges::all(1),
        ..Style::default()
    });
    let root = t.root();
    let c = t.add(root, Kind::Box, boxed(5, 5)).unwrap();
    layout(&mut t, &Fixed, 50, 50);
    assert_eq!(rect(&t, c), r(3, 3, 8, 8));
}

#[test]
fn limites_viram_erro_nunca_pânico() {
    let mut t = Tree::new(Style::default());
    let mut p = t.root();
    for _ in 1..MAX_DEPTH {
        p = t.add(p, Kind::Box, Style::default()).unwrap();
    }
    assert_eq!(t.add(p, Kind::Box, Style::default()), Err(Error::TooDeep));
    let mut t = Tree::new(Style::default());
    let root = t.root();
    for _ in 1..MAX_NODES {
        t.add(root, Kind::Box, Style::default()).unwrap();
    }
    assert_eq!(
        t.add(root, Kind::Box, Style::default()),
        Err(Error::TooManyNodes)
    );
    let txt = Tree::add_text_parent_test();
    assert_eq!(txt, Err(Error::BadNode));
}

impl Tree {
    fn add_text_parent_test() -> Result<NodeId, Error> {
        let mut t = Tree::new(Style::default());
        let x = t.add(
            t.root(),
            Kind::Text {
                text: "a".to_string(),
                size: 8,
                color: Color::rgb(0, 0, 0),
            },
            Style::default(),
        )?;
        t.add(x, Kind::Box, Style::default())
    }
}

#[test]
fn tamanhos_enormes_sao_limitados() {
    let mut t = Tree::new(Style::default());
    let root = t.root();
    let c = t.add(root, Kind::Box, boxed(i32::MAX, -5)).unwrap();
    layout(&mut t, &Fixed, i32::MAX, 10);
    let rc = rect(&t, c);
    assert!(rc.x1 <= MAX_DIM && rc.y1 >= rc.y0);
}

#[test]
fn easing_nos_extremos_e_no_meio() {
    for e in [
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
    ] {
        assert_eq!(e.apply(0), 0);
        assert_eq!(e.apply(65536), 65536);
        assert_eq!(e.apply(-9), 0);
        assert_eq!(e.apply(1 << 40), 65536);
    }
    assert_eq!(Easing::Linear.apply(32768), 32768);
    assert_eq!(Easing::EaseIn.apply(32768), 16384);
    assert_eq!(Easing::EaseOut.apply(32768), 49152);
    assert_eq!(Easing::EaseInOut.apply(32768), 32768);
}

fn tween(node: NodeId) -> Tween {
    Tween {
        node,
        prop: Prop::OffsetX,
        from: 0,
        to: 100,
        duration_ms: 200,
        easing: Easing::Linear,
    }
}

#[test]
fn animacao_passa_pelos_quadros_e_termina() {
    let mut t = Tree::new(Style::default());
    let root = t.root();
    let mut a = Animator::new(false);
    a.start(&mut t, tween(root), 1000);
    assert_eq!(t.style(root).unwrap().offset.0, 0);
    assert!(a.tick(&mut t, 1050));
    assert_eq!(t.style(root).unwrap().offset.0, 25);
    assert!(a.tick(&mut t, 1100));
    assert_eq!(t.style(root).unwrap().offset.0, 50);
    assert!(!a.tick(&mut t, 1200));
    assert_eq!(t.style(root).unwrap().offset.0, 100);
    assert_eq!(a.active(), 0);
}

#[test]
fn reducao_de_movimento_vai_direto_ao_final() {
    let mut t = Tree::new(Style::default());
    let root = t.root();
    let mut a = Animator::new(true);
    a.start(&mut t, tween(root), 0);
    assert_eq!(t.style(root).unwrap().offset.0, 100);
    assert_eq!(a.active(), 0);
    assert!(!a.tick(&mut t, 50));
    assert_eq!(t.style(root).unwrap().offset.0, 100);
}

#[test]
fn nova_animacao_substitui_a_anterior_e_opacidade_e_limitada() {
    let mut t = Tree::new(Style::default());
    let root = t.root();
    let mut a = Animator::new(false);
    a.start(&mut t, tween(root), 0);
    a.start(
        &mut t,
        Tween {
            to: 40,
            ..tween(root)
        },
        0,
    );
    assert_eq!(a.active(), 1);
    a.start(
        &mut t,
        Tween {
            prop: Prop::Opacity,
            from: -50,
            to: 900,
            duration_ms: 0,
            ..tween(root)
        },
        0,
    );
    assert_eq!(t.style(root).unwrap().opacity, 255);
    a.tick(&mut t, 400);
    assert_eq!(t.style(root).unwrap().offset.0, 40);
}

fn cena() -> Tree {
    let mut t = Tree::new(Style {
        direction: Direction::Column,
        padding: Edges::all(8),
        gap: 6,
        background: Some(Color::rgb(10, 20, 40)),
        ..Style::default()
    });
    let root = t.root();
    let bar = t
        .add(
            root,
            Kind::Box,
            Style {
                height: Dim::Px(24),
                padding: Edges {
                    l: 6,
                    t: 4,
                    r: 6,
                    b: 4,
                },
                background: Some(Color::rgb(30, 60, 90)),
                radius: 6,
                border: Some(Border {
                    width: 1,
                    color: Color::rgb(0, 200, 255),
                }),
                ..Style::default()
            },
        )
        .unwrap();
    t.add(
        bar,
        Kind::Text {
            text: "Optimus".to_string(),
            size: 14,
            color: Color::rgb(230, 240, 255),
        },
        Style::default(),
    )
    .unwrap();
    let row = t
        .add(
            root,
            Kind::Box,
            Style {
                grow: 1,
                gap: 6,
                ..Style::default()
            },
        )
        .unwrap();
    for (i, g) in [1, 2, 1].into_iter().enumerate() {
        t.add(
            row,
            Kind::Box,
            Style {
                grow: g,
                background: Some(Color::rgb(60 + 40 * i as u8, 80, 120)),
                radius: 4,
                clip: true,
                ..Style::default()
            },
        )
        .unwrap();
    }
    t
}

fn render(t: &mut Tree) -> u64 {
    let face = Face::new(ofont::Font::parse(INTER).unwrap(), 1 << 20);
    layout(t, &face, 160, 90);
    let mut face = face;
    let mut px = vec![0u32; 160 * 90];
    let mut tg = Target {
        pixels: &mut px,
        width: 160,
        height: 90,
        stride: 160,
    };
    let mut c = Canvas::new(&mut tg);
    paint(t, &mut c, &mut face);
    checksum(&tg)
}

#[test]
fn layout_da_cena_e_fixo() {
    let mut t = cena();
    render(&mut t);
    let kids: alloc::vec::Vec<_> = t.children(t.children(t.root())[1]).to_vec();
    let rs: alloc::vec::Vec<_> = kids.iter().map(|&k| rect(&t, k)).collect();
    // Linha: x de 8 a 152, altura de 90 - 16 - 24 - 6 = 44, gap 6 → 132 / 4 = 33.
    assert_eq!(
        rs,
        vec![r(8, 38, 41, 82), r(47, 38, 113, 82), r(119, 38, 152, 82)]
    );
}

#[test]
fn imagem_de_referencia_e_estavel() {
    let a = render(&mut cena());
    assert_eq!(a, render(&mut cena()));
    assert_eq!(a, REF_CENA, "soma da cena mudou: {a:#018x}");
    let mut t = cena();
    t.style_mut(t.root()).unwrap().offset = (3, 0);
    assert_ne!(render(&mut t), a);
    let mut t = cena();
    t.style_mut(t.root()).unwrap().opacity = 128;
    assert_ne!(render(&mut t), a);
    let mut t = cena();
    t.style_mut(t.root()).unwrap().hidden = true;
    let vazio = render(&mut t);
    let mut px = vec![0u32; 160 * 90];
    let tg = Target {
        pixels: &mut px,
        width: 160,
        height: 90,
        stride: 160,
    };
    assert_eq!(vazio, checksum(&tg));
}

const REF_CENA: u64 = 0x9e57_e5d8_d429_ce8f;

fn grafico(points: &[u16], base: u16, area: bool) -> Vec<u32> {
    let mut t = Tree::new(Style {
        align: Align::Start,
        ..Style::default()
    });
    let kind = Kind::Plot {
        points: points.to_vec(),
        base,
        area,
        stroke: 2,
        color: Color::rgb(255, 255, 255),
    };
    t.add(t.root(), kind, boxed(20, 10)).unwrap();
    layout(&mut t, &Fixed, 24, 12);
    let mut face = Face::new(ofont::Font::parse(INTER).unwrap(), 1 << 20);
    let mut pixels = vec![0u32; 24 * 12];
    let mut alvo = Target {
        pixels: &mut pixels,
        width: 24,
        height: 12,
        stride: 24,
    };
    let mut c = Canvas::new(&mut alvo);
    c.clear(Color::rgb(0, 0, 0));
    paint(&t, &mut c, &mut face);
    pixels
}

#[test]
fn grafico_de_linha_e_de_area() {
    const PRETO: u32 = 0xff00_0000;
    let em = |p: &[u32], x: usize, y: usize| p[y * 24 + x];
    let linha = grafico(&[500, 500], 0, false);
    let area = grafico(&[500, 500], 0, true);
    // A linha passa no meio; só a área preenche até a base.
    for p in [&linha, &area] {
        assert_eq!(em(p, 10, 4), 0xffff_ffff);
        assert_eq!(em(p, 10, 1), PRETO);
    }
    assert_eq!(em(&linha, 10, 7), PRETO);
    assert_ne!(em(&area, 10, 7), PRETO);
    assert_ne!(em(&area, 10, 7), 0xffff_ffff);
    // Nada passa do retângulo do nó (20 x 10), nem nos extremos.
    let extremos = grafico(&[0, 1000, u16::MAX, 0], 0, true);
    for y in 0..12 {
        for x in 0..24 {
            if x >= 20 || y >= 10 {
                assert_eq!(em(&extremos, x, y), PRETO, "({x}, {y})");
            }
        }
    }
    // Um ponto só vira reta de ponta a ponta; nenhum, nada.
    assert_eq!(grafico(&[500], 0, false), linha);
    assert!(grafico(&[], 0, true).iter().all(|&p| p == PRETO));
}

#[test]
fn barras_num_no_so_e_encolhem_para_caber() {
    const PRETO: u32 = 0xff00_0000;
    const BRANCO: u32 = 0xffff_ffff;
    let desenho = |largura: i32| {
        let mut t = Tree::new(Style {
            align: Align::Start,
            ..Style::default()
        });
        let kind = Kind::Bars {
            heights: vec![10, 4],
            width: 3,
            gap: 2,
            color: Color::rgb(255, 255, 255),
        };
        t.add(t.root(), kind, boxed(largura, 10)).unwrap();
        layout(&mut t, &Fixed, 24, 12);
        assert_eq!(t.len(), 2);
        let mut face = Face::new(ofont::Font::parse(INTER).unwrap(), 1 << 20);
        let mut pixels = vec![0u32; 24 * 12];
        let mut alvo = Target {
            pixels: &mut pixels,
            width: 24,
            height: 12,
            stride: 24,
        };
        let mut c = Canvas::new(&mut alvo);
        c.clear(Color::rgb(0, 0, 0));
        paint(&t, &mut c, &mut face);
        pixels
    };
    let linha = |p: &[u32], y: usize| p[y * 24..y * 24 + 10].to_vec();
    let cheio = desenho(20);
    // Duas barras de 3 px com 2 de vão, apoiadas embaixo.
    let (p, b) = (PRETO, BRANCO);
    assert_eq!(linha(&cheio, 0), [b, b, b, p, p, p, p, p, p, p]);
    assert_eq!(linha(&cheio, 9), [b, b, b, p, p, b, b, b, p, p]);
    // Em 6 px cada uma fica com 2, e nada passa do nó.
    let justo = desenho(6);
    assert_eq!(linha(&justo, 9), [b, b, p, p, b, b, p, p, p, p]);
}

#[test]
fn borda_por_partes_igual_ao_traco_inteiro() {
    const L: i32 = 64;
    let cor = Color::rgba(200, 120, 40, 180);
    for (w, h, radius, width) in [
        (60, 60, 0, 1),
        (60, 40, 8, 1),
        (50, 60, 6, 3),
        (20, 9, 4, 2),
        (7, 60, 12, 1),
    ] {
        let tela = |f: &dyn Fn(&mut Canvas<'_, '_>)| {
            let mut pixels = vec![0u32; (L * L) as usize];
            let mut alvo = Target {
                pixels: &mut pixels,
                width: L,
                height: L,
                stride: L as usize,
            };
            let mut c = Canvas::new(&mut alvo);
            c.clear(Color::rgb(0, 0, 0));
            f(&mut c);
            pixels
        };
        let mut t = Tree::new(Style {
            align: Align::Start,
            ..Style::default()
        });
        let estilo = Style {
            radius,
            border: Some(Border { width, color: cor }),
            ..boxed(w, h)
        };
        t.add(t.root(), Kind::Box, estilo).unwrap();
        layout(&mut t, &Fixed, L, L);
        let partes = tela(&|c| {
            let mut face = Face::new(ofont::Font::parse(INTER).unwrap(), 1 << 20);
            paint(&t, c, &mut face);
        });
        let meia = forge::from_px(width) / 2;
        let inteiro = tela(&|c| {
            let caminho = forge::Path::rounded_rect(
                meia,
                meia,
                forge::from_px(w) - 2 * meia,
                forge::from_px(h) - 2 * meia,
                forge::from_px(radius),
            );
            c.stroke_path(&caminho, forge::from_px(width), &forge::Paint::Solid(cor));
        });
        assert!(partes == inteiro, "{w}x{h} raio {radius} borda {width}");
    }
}
