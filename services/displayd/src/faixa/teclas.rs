//! Tecla para caractere, só para a senha digitada na faixa: o teclado ABNT2
//! nos códigos do conjunto 1 e só o ASCII imprimível. As teclas mortas dão o
//! próprio sinal (`~`, `^`, `` ` ``) sem compor, e o que não é ASCII (`ç`,
//! `´`) não dá nada.

/// Shift esquerdo e direito.
pub const SHIFTS: [u16; 2] = [0x2a, 0x36];
/// Apagar o último caractere.
pub const BACKSPACE: u16 = 0x0e;
/// Enter e Enter do teclado numérico.
pub const ENTERS: [u16; 2] = [0x1c, 0x11c];
/// Esc.
pub const ESC: u16 = 0x01;

/// Linhas do teclado: primeiro código, sem Shift e com Shift. `\0` não dá
/// caractere.
const ROWS: &[(u16, &[u8], &[u8])] = &[
    (0x02, b"1234567890-=", b"!@#$%\0&*()_+"),
    (0x10, b"qwertyuiop\0[", b"QWERTYUIOP`{"),
    (0x1e, b"asdfghjkl\0~'", b"ASDFGHJKL\0^\""),
    (0x2b, b"]zxcvbnm,.;", b"}ZXCVBNM<>:"),
    (0x39, b" ", b" "),
    (0x56, b"\\", b"|"),
    (0x73, b"/", b"?"),
];

/// O caractere da tecla `code`.
pub fn ascii(code: u16, shift: bool) -> Option<u8> {
    ROWS.iter().find_map(|&(first, plain, shifted)| {
        let row = if shift { shifted } else { plain };
        let at = code.checked_sub(first)?;
        row.get(usize::from(at)).copied().filter(|&c| c != 0)
    })
}

#[cfg(test)]
mod tests {
    use super::ascii;

    #[test]
    fn abnt2_cobre_o_ascii_imprimivel() {
        let all: Vec<u8> = (0..0x80)
            .flat_map(|c| [ascii(c, false), ascii(c, true)])
            .flatten()
            .collect();
        for c in b' '..=b'~' {
            assert!(all.contains(&c), "{:?} sem tecla", char::from(c));
        }
        assert_eq!(ascii(0x1e, true), Some(b'A'));
        assert_eq!(ascii(0x73, false), Some(b'/'));
        assert_eq!(ascii(0x27, false), None);
        assert_eq!(ascii(0x11c, false), None);
    }
}
