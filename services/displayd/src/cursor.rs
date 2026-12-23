//! O cursor do mouse (T-745): uma seta que o compositor desenha sobre os
//! clientes e **antes** da Faixa de Confiança, que passa por cima dela. A
//! ponta é o pixel do canto superior esquerdo.

/// Largura, em pixels (escala 1).
pub const WIDTH: u32 = 12;
/// Altura, em pixels.
pub const HEIGHT: u32 = 19;

/// `X` é o contorno preto, `.` o miolo branco.
const SHAPE: [&[u8; WIDTH as usize]; HEIGHT as usize] = [
    b"X           ",
    b"XX          ",
    b"X.X         ",
    b"X..X        ",
    b"X...X       ",
    b"X....X      ",
    b"X.....X     ",
    b"X......X    ",
    b"X.......X   ",
    b"X........X  ",
    b"X.........X ",
    b"X......XXXXX",
    b"X...X..X    ",
    b"X..XX..X    ",
    b"X.X  X..X   ",
    b"XX   X..X   ",
    b"X     X..X  ",
    b"      X..X  ",
    b"       XX   ",
];

/// Os pixels em `ARGB8888` pré-multiplicado.
pub static PIXELS: [[u8; 4]; (WIDTH * HEIGHT) as usize] = {
    let mut out = [[0; 4]; (WIDTH * HEIGHT) as usize];
    let mut i = 0;
    while i < out.len() {
        out[i] = match SHAPE[i / WIDTH as usize][i % WIDTH as usize] {
            b'X' => [0, 0, 0, 0xff],
            b'.' => [0xff; 4],
            _ => [0; 4],
        };
        i += 1;
    }
    out
};
