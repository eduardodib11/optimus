#![no_main]

//! Texto arbitrário no forge: o shaping e o desenho não podem entrar em
//! pânico, a largura medida tem de bater com o avanço desenhado e cada
//! máscara tem de caber no seu tamanho. A fonte é a Inter da imagem, que
//! já passa pela conferência de SHA-256 do `xtask check`. O primeiro byte
//! escolhe o tamanho; o resto é o texto (UTF-8 com substituição).

use forge::{Canvas, Color, Face, Paint, Style, Target, from_px};
use libfuzzer_sys::fuzz_target;
use ofont::Font;

const INTER: &[u8] = include_bytes!("../../../data/fonts/Inter-Regular.ttf");

fuzz_target!(|data: &[u8]| {
    let Some((&tam, resto)) = data.split_first() else {
        return;
    };
    let Ok(font) = Font::parse(INTER) else { return };
    let mut face = Face::new(font, 1 << 16);
    let texto = String::from_utf8_lossy(resto);
    let style = Style::new(from_px(i32::from(tam % 64) + 1));

    let medida = face.measure(&texto, style);
    let mut buf = vec![0u32; 256 * 64];
    let mut t = Target {
        pixels: &mut buf,
        width: 256,
        height: 64,
        stride: 256,
    };
    let mut c = Canvas::new(&mut t);
    let avanco = face.draw(
        &mut c,
        from_px(2),
        from_px(48),
        &texto,
        style,
        &Paint::Solid(Color::rgb(255, 255, 255)),
    );
    assert_eq!(medida, avanco);
    assert!(face.cached_bytes() <= 1 << 16);
});
