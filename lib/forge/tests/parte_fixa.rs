//! Aceite da T-871: um quadro que só muda o miolo, sobre a parte fixa
//! guardada, mistura menos pixels que o quadro inteiro. O contador é global,
//! então este é o único teste do processo.

#![cfg(feature = "contagem")]

use core::sync::atomic::Ordering::Relaxed;
use forge::{Canvas, Color, FillRule, Layer, MISTURADOS, Paint, Path, Point, Rect, Stop, TURN};
use forge::{Target, from_px};

const LADO: i32 = 128;

fn centro() -> Point {
    Point::new(from_px(LADO / 2), from_px(LADO / 2))
}

fn fixo(c: &mut Canvas<'_, '_>) {
    let cor = |pos, v| Stop {
        pos,
        color: Color::rgb(v, v, v),
    };
    let fundo = Paint::Radial {
        center: centro(),
        radius: from_px(LADO),
        stops: vec![cor(0, 40), cor(65536, 8)],
    };
    c.fill_rect(Rect::new(0, 0, LADO, LADO), &fundo);
}

fn vivo(c: &mut Canvas<'_, '_>, start: u32) {
    let mut p = Path::new();
    p.ring_sector(centro(), from_px(8), from_px(24), start, TURN / 3);
    let cor = Paint::Solid(Color::rgb(47, 212, 232));
    c.fill_path(&p, FillRule::NonZero, &cor);
}

/// Pixels misturados por `desenho`.
fn misturados(desenho: impl FnOnce()) -> u64 {
    let antes = MISTURADOS.load(Relaxed);
    desenho();
    MISTURADOS.load(Relaxed) - antes
}

#[test]
fn quadro_do_miolo_mistura_menos() {
    let mut px = vec![0u32; (LADO * LADO) as usize];
    let mut t = Target {
        pixels: &mut px,
        width: LADO,
        height: LADO,
        stride: LADO as usize,
    };
    let mut guardada = Layer::default();
    let inteiro = misturados(|| {
        fixo(&mut Canvas::new(&mut t));
        guardada.save(&t);
        vivo(&mut Canvas::new(&mut t), 0);
    });
    let miolo = Rect::new(40, 40, 88, 88);
    let quadro = misturados(|| {
        assert!(guardada.restore(&mut t, miolo));
        vivo(&mut Canvas::new(&mut t), TURN / 2);
    });
    assert!(quadro * 8 < inteiro, "{quadro} de {inteiro}");
}
