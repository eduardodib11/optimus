//! Raiz quadrada, ângulos, setor de anel e parte fixa guardada (T-871).

use crate::*;
use alloc::vec;
use alloc::vec::Vec;

const L: i32 = 64;

fn alvo(px: &mut [u32]) -> Target<'_> {
    Target {
        pixels: px,
        width: L,
        height: L,
        stride: L as usize,
    }
}

fn render(f: impl FnOnce(&mut Canvas<'_, '_>)) -> Vec<u32> {
    let mut px = vec![0u32; (L * L) as usize];
    f(&mut Canvas::new(&mut alvo(&mut px)));
    px
}

fn setor(inner: i32, outer: i32, start: u32, sweep: u32) -> Vec<u32> {
    render(|c| {
        let mut p = Path::new();
        let centro = Point::new(from_px(32), from_px(32));
        p.ring_sector(centro, from_px(inner), from_px(outer), start, sweep);
        let branco = Paint::Solid(Color::rgb(255, 255, 255));
        c.fill_path(&p, FillRule::NonZero, &branco);
    })
}

/// Área coberta, em pixels.
fn area(px: &[u32]) -> u32 {
    px.iter().map(|p| p >> 24).sum::<u32>() / 255
}

fn alfa(px: &[u32], x: i32, y: i32) -> u32 {
    px[(y * L + x) as usize] >> 24
}

#[test]
fn raiz_quadrada_e_o_piso() {
    let casos = (0..4096).chain((2..64).flat_map(|b| {
        let p = 1u64 << b;
        [p - 1, p, p + 1]
    }));
    for n in casos.chain([u64::MAX]) {
        let r = u128::from(isqrt(n));
        assert!(
            r * r <= u128::from(n) && (r + 1) * (r + 1) > u128::from(n),
            "{n}"
        );
    }
}

#[test]
fn seno_e_cosseno_nos_eixos_e_na_diagonal() {
    const UM: i64 = 1 << 30;
    let perto = |a: i64, b: i64| (a - b).abs() < 200;
    for (ang, s, c) in [(0, 0, UM), (1, UM, 0), (2, 0, -UM), (3, -UM, 0), (4, 0, UM)] {
        let (a, b) = sin_cos(ang * TURN / 4);
        assert!(perto(a, s) && perto(b, c), "{ang}: {a} {b}");
    }
    let (s, c) = sin_cos(TURN / 8);
    assert!(perto(s, 759_250_125) && perto(c, 759_250_125), "{s} {c}");
}

#[test]
fn setor_cobre_so_o_seu_quarto() {
    // Do topo, no sentido do relógio: o primeiro quarto é o de cima à direita.
    let px = setor(10, 30, 0, TURN / 4);
    assert_eq!(alfa(&px, 46, 17), 255);
    for (x, y) in [(17, 17), (17, 46), (46, 46), (35, 29)] {
        assert_eq!(alfa(&px, x, y), 0, "({x}, {y})");
    }
    // π (30² - 10²) / 4 = 628,3.
    assert!((626..=630).contains(&area(&px)), "{}", area(&px));
}

#[test]
fn volta_inteira_e_um_anel_sem_emenda() {
    let px = setor(10, 30, TURN / 3, TURN);
    assert_eq!(alfa(&px, 32, 32), 0);
    // π (30² - 10²) = 2513.
    assert!((2505..=2516).contains(&area(&px)), "{}", area(&px));
    // Quatro setores de um quarto somam o mesmo anel.
    let quartos: u32 = (0..4)
        .map(|i| area(&setor(10, 30, i * TURN / 4, TURN / 4)))
        .sum();
    assert!(quartos.abs_diff(area(&px)) <= 4, "{quartos}");
}

#[test]
fn fatia_passa_pelo_topo_e_vazios_nao_desenham() {
    let px = setor(0, 30, TURN - TURN / 8, TURN / 4);
    assert_eq!(alfa(&px, 32, 16), 255);
    assert_eq!(alfa(&px, 32, 48), 0);
    assert_eq!(area(&setor(10, 30, 0, 0)), 0);
    assert_eq!(area(&setor(30, 10, 0, TURN)), 0);
}

#[test]
fn arco_curto_respeita_o_erro_de_corda() {
    // Raio de 30 px e 2500/65536 de volta pedem 1,9 segmento: vão 2.
    assert!(crate::arc::passos(from_px(30), 2500) >= 2);
}

#[test]
fn imagem_de_referencia_do_setor() {
    let mut px = setor(12, 28, TURN / 16, TURN * 5 / 8);
    assert_eq!(checksum(&alvo(&mut px)), 3_168_314_650_050_704_165);
}

/// O fundo que não muda e o miolo que muda, como no núcleo do Cockpit.
fn fixo(c: &mut Canvas<'_, '_>) {
    let centro = Point::new(from_px(32), from_px(32));
    let stops = vec![
        Stop {
            pos: 0,
            color: Color::rgb(20, 40, 60),
        },
        Stop {
            pos: 65536,
            color: Color::rgb(5, 8, 12),
        },
    ];
    let fundo = Paint::Radial {
        center: centro,
        radius: from_px(48),
        stops,
    };
    c.fill_rect(Rect::new(0, 0, L, L), &fundo);
}

fn vivo(c: &mut Canvas<'_, '_>, start: u32) {
    let mut p = Path::new();
    p.ring_sector(
        Point::new(from_px(32), from_px(32)),
        from_px(4),
        from_px(12),
        start,
        TURN / 3,
    );
    let cor = Paint::Solid(Color::rgb(47, 212, 232));
    c.fill_path(&p, FillRule::NonZero, &cor);
}

#[test]
fn parte_fixa_guardada_da_o_mesmo_quadro() {
    let miolo = Rect::new(19, 19, 45, 45);
    let mut guardada = Layer::default();
    let mut px = vec![0u32; (L * L) as usize];
    {
        let mut t = alvo(&mut px);
        assert!(!guardada.restore(&mut t, miolo), "nada guardado");
        fixo(&mut Canvas::new(&mut t));
        guardada.save(&t);
        vivo(&mut Canvas::new(&mut t), 0);
        assert!(guardada.restore(&mut t, miolo));
        vivo(&mut Canvas::new(&mut t), TURN / 2);
    }
    let inteiro = render(|c| {
        fixo(c);
        vivo(c, TURN / 2);
    });
    assert_eq!(px, inteiro);
    let mut outro = vec![0u32; 16];
    let mut menor = Target {
        pixels: &mut outro,
        width: 4,
        height: 4,
        stride: 4,
    };
    assert!(!guardada.restore(&mut menor, miolo));
}
