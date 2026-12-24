//! Testes: cobertura exata, regras de preenchimento, recorte, gradientes e
//! imagens de referência por soma de verificação.

use crate::*;
use alloc::vec;
use alloc::vec::Vec;

const W: i32 = 64;
const H: i32 = 48;

fn render(f: impl FnOnce(&mut Canvas<'_, '_>)) -> Vec<u32> {
    let mut px = vec![0u32; (W * H) as usize];
    let mut t = Target {
        pixels: &mut px,
        width: W,
        height: H,
        stride: W as usize,
    };
    let mut c = Canvas::new(&mut t);
    f(&mut c);
    px
}

fn sum(px: &[u32]) -> u64 {
    let mut p = px.to_vec();
    let t = Target {
        pixels: &mut p,
        width: W,
        height: H,
        stride: W as usize,
    };
    checksum(&t)
}

fn alpha(px: &[u32], x: i32, y: i32) -> u32 {
    px[(y * W + x) as usize] >> 24
}

const WHITE: Paint = Paint::Solid(Color::rgb(255, 255, 255));

#[test]
fn retangulo_inteiro_cobre_exatamente() {
    let px = render(|c| c.fill_rect(Rect::new(2, 3, 10, 7), &WHITE));
    assert_eq!(px.iter().filter(|&&p| p == 0xFFFF_FFFF).count(), 8 * 4);
    assert_eq!(px.iter().filter(|&&p| p != 0).count(), 8 * 4);
}

#[test]
fn caminho_alinhado_a_grade_e_cobertura_total() {
    let px = render(|c| {
        c.fill_path(
            &Path::rect(from_px(4), from_px(4), from_px(8), from_px(8)),
            FillRule::NonZero,
            &WHITE,
        );
    });
    assert_eq!(px.iter().filter(|&&p| p == 0xFFFF_FFFF).count(), 64);
    assert_eq!(px.iter().filter(|&&p| p != 0).count(), 64);
}

#[test]
fn meio_pixel_da_meia_cobertura() {
    // Retângulo de x=4.5 a 6.5: bordas com 50 % de cobertura.
    let px = render(|c| {
        c.fill_path(
            &Path::rect(4 * ONE + 128, from_px(2), 2 * ONE, from_px(1)),
            FillRule::NonZero,
            &WHITE,
        );
    });
    assert_eq!(alpha(&px, 4, 2), 128);
    assert_eq!(alpha(&px, 5, 2), 255);
    assert_eq!(alpha(&px, 6, 2), 128);
    assert_eq!(alpha(&px, 3, 2), 0);
    assert_eq!(alpha(&px, 7, 2), 0);
}

#[test]
fn par_impar_fura_e_nao_nulo_nao() {
    let mut p = Path::rect(from_px(2), from_px(2), from_px(20), from_px(20));
    // Mesmo sentido do externo: o nao-nulo preenche o miolo, o par-ímpar fura.
    let inner = Path::rect(from_px(8), from_px(8), from_px(8), from_px(8));
    for poly in inner.flatten() {
        p.move_to(poly.pts[0].x, poly.pts[0].y);
        for q in &poly.pts[1..] {
            p.line_to(q.x, q.y);
        }
        p.close();
    }
    let nz = render(|c| c.fill_path(&p, FillRule::NonZero, &WHITE));
    let eo = render(|c| c.fill_path(&p, FillRule::EvenOdd, &WHITE));
    assert_eq!(alpha(&nz, 12, 12), 255);
    assert_eq!(alpha(&eo, 12, 12), 0);
    assert_eq!(alpha(&eo, 4, 4), 255);
}

#[test]
fn recorte_limita_o_desenho() {
    let px = render(|c| {
        c.run(&[
            Command::PushClip(Rect::new(5, 5, 8, 8)),
            Command::FillRect(Rect::new(0, 0, W, H), WHITE),
            Command::PopClip,
        ]);
    });
    assert_eq!(px.iter().filter(|&&p| p != 0).count(), 9);
    assert_eq!(alpha(&px, 5, 5), 255);
    assert_eq!(alpha(&px, 8, 8), 0);
}

#[test]
fn forma_fora_do_alvo_nao_quebra() {
    let px = render(|c| {
        c.fill_path(
            &Path::ellipse(from_px(-100), from_px(-100), from_px(400), from_px(400)),
            FillRule::NonZero,
            &WHITE,
        );
    });
    // O círculo gigante cobre o alvo inteiro, sem borda.
    assert!(px.iter().all(|&p| p == 0xFFFF_FFFF));
    let px = render(|c| {
        c.fill_path(
            &Path::rect(from_px(-30), from_px(10), from_px(200), from_px(3)),
            FillRule::NonZero,
            &WHITE,
        );
    });
    assert_eq!(px.iter().filter(|&&p| p != 0).count(), (W * 3) as usize);
}

#[test]
fn alfa_pre_multiplicado_e_mistura() {
    let px = render(|c| {
        c.clear(Color::rgb(0, 0, 255));
        c.fill_rect(
            Rect::new(0, 0, 4, 4),
            &Paint::Solid(Color::rgba(255, 0, 0, 128)),
        );
    });
    // 128 de vermelho sobre azul opaco: r = 128, b = 255 * (1 - 128/255).
    let p = px[0];
    assert_eq!(p >> 24, 255);
    assert_eq!((p >> 16) & 255, 128);
    assert_eq!(p & 255, 127);
}

#[test]
fn gradientes() {
    let stops = vec![
        Stop {
            pos: 0,
            color: Color::rgb(0, 0, 0),
        },
        Stop {
            pos: 65536,
            color: Color::rgb(255, 255, 255),
        },
    ];
    let lin = Paint::Linear {
        from: Point::new(0, 0),
        to: Point::new(from_px(W), 0),
        stops: stops.clone(),
    };
    let px = render(|c| c.fill_rect(Rect::new(0, 0, W, 1), &lin));
    let g = |x: usize| (px[x] >> 8) & 255;
    assert!(g(0) < 5 && g(63) > 250);
    assert!((0..63).all(|x| g(x) <= g(x + 1)));
    let rad = Paint::Radial {
        center: Point::new(from_px(32), from_px(24)),
        radius: from_px(20),
        stops,
    };
    let px = render(|c| c.fill_rect(Rect::new(0, 0, W, H), &rad));
    assert!((px[(24 * W + 32) as usize] >> 8) & 255 < 16);
    assert_eq!(px[0], 0xFFFF_FFFF);
}

#[test]
fn traco_tem_a_largura_pedida() {
    let mut p = Path::new();
    p.move_to(from_px(4), from_px(10))
        .line_to(from_px(40), from_px(10));
    let px = render(|c| c.stroke_path(&p, from_px(4), &WHITE));
    // 36 de comprimento × 4 de largura, alinhado à grade.
    assert_eq!(px.iter().filter(|&&p| p != 0).count(), 36 * 4);
    assert_eq!(alpha(&px, 10, 8), 255);
    assert_eq!(alpha(&px, 10, 12), 0);
}

#[test]
fn deterministico() {
    let draw = |c: &mut Canvas<'_, '_>| {
        c.fill_path(
            &Path::rounded_rect(from_px(3), from_px(3), from_px(40), from_px(30), from_px(8)),
            FillRule::NonZero,
            &Paint::Solid(Color::rgba(10, 200, 90, 220)),
        );
    };
    assert_eq!(sum(&render(draw)), sum(&render(draw)));
}

#[test]
fn imagem_escala_recorta_e_recusa_tamanho_errado() {
    let mut pixels = [0u32; 16];
    let mut t = Target {
        pixels: &mut pixels,
        width: 4,
        height: 4,
        stride: 4,
    };
    let mut c = Canvas::new(&mut t);
    c.draw_image(Rect::new(0, 0, 4, 4), &[1, 2, 3], 2, 2);
    c.run(&[Command::PushClip(Rect::new(0, 0, 4, 2))]);
    c.draw_image(Rect::new(0, 0, 4, 4), &[1, 2, 3, 4], 2, 2);
    let topo = [1, 1, 2, 2].map(|p| 0xff00_0000 | p);
    assert_eq!(pixels[..4], topo);
    assert_eq!(pixels[4..8], topo);
    assert_eq!(pixels[8..], [0; 8]);
}

/// Imagem de referência: composição com retângulo arredondado, elipse com
/// gradiente radial, curva traçada e recorte. A soma de verificação vale em
/// qualquer máquina (só inteiros).
fn cena(c: &mut Canvas<'_, '_>) {
    c.clear(Color::rgb(16, 20, 32));
    let grad = Paint::Radial {
        center: Point::new(from_px(40), from_px(24)),
        radius: from_px(18),
        stops: vec![
            Stop {
                pos: 0,
                color: Color::rgb(255, 240, 160),
            },
            Stop {
                pos: 65536,
                color: Color::rgba(200, 60, 20, 90),
            },
        ],
    };
    let mut curva = Path::new();
    curva
        .move_to(from_px(4), from_px(40))
        .quad_to(from_px(20), from_px(4), from_px(34), from_px(30))
        .cubic_to(
            Point::new(from_px(40), from_px(44)),
            Point::new(from_px(52), from_px(40)),
            Point::new(from_px(60), from_px(34)),
        );
    c.run(&[
        Command::FillPath(
            Path::rounded_rect(from_px(2), from_px(2), from_px(36), from_px(24), from_px(7)),
            FillRule::NonZero,
            Paint::Solid(Color::rgba(40, 140, 220, 200)),
        ),
        Command::FillPath(
            Path::ellipse(from_px(22), from_px(6), from_px(36), from_px(36)),
            FillRule::NonZero,
            grad,
        ),
        Command::PushClip(Rect::new(0, 20, W, H)),
        Command::StrokePath(curva, from_px(3), Paint::Solid(Color::rgb(240, 240, 255))),
        Command::PopClip,
    ]);
}

#[test]
fn imagem_de_referencia() {
    assert_eq!(sum(&render(cena)), REFERENCIA_CENA);
}

const REFERENCIA_CENA: u64 = 15_570_253_764_313_852_488;
