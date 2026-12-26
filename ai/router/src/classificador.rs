//! Classificador linear sobre n-gramas de caracteres, todo em inteiros (ADR
//! 0081, item 4). Pontuação positiva acima da margem é conversa; o resto,
//! inclusive a dúvida, é planejar.
//!
//! Formato do modelo: `ORM1`, margem (`i32`), viés (`i32`) e [`BALDES`] pesos
//! `i16`, tudo little-endian.

use crate::texto::normaliza;

/// Baldes da tabela de n-gramas (33 KiB; o teto da ADR é 1 MiB).
pub const BALDES: usize = 1 << 14;
/// Começo do arquivo.
pub const MAGIA: &[u8; 4] = b"ORM1";
/// Bytes do arquivo.
pub const TAMANHO: usize = 12 + 2 * BALDES;

/// Chama `f` com o balde de cada n-grama de 2 a 4 caracteres e de cada
/// palavra do texto normalizado.
pub fn caracteristicas(texto: &str, mut f: impl FnMut(usize)) {
    fn balde(b: &[u8], sal: u32) -> usize {
        // FNV-1a.
        let h = b.iter().fold(0x811c_9dc5 ^ sal, |h, &c| {
            (h ^ u32::from(c)).wrapping_mul(0x0100_0193)
        });
        h as usize % BALDES
    }
    let n = normaliza(texto);
    let b = n.as_bytes();
    for tamanho in 2..=4 {
        for g in b.windows(tamanho) {
            f(balde(g, 0));
        }
    }
    for p in n.split_whitespace() {
        f(balde(p.as_bytes(), 1));
    }
    // A primeira palavra diz muito ("abra", "what").
    if let Some(p) = n.split_whitespace().next() {
        f(balde(p.as_bytes(), 2));
    }
}

/// O modelo lido, sem cópia.
#[derive(Debug, Clone, Copy)]
pub struct Modelo<'a> {
    margem: i32,
    vies: i32,
    pesos: &'a [u8],
}

impl<'a> Modelo<'a> {
    /// `None` se o tamanho ou a magia não conferem.
    #[must_use]
    pub fn le(b: &'a [u8]) -> Option<Self> {
        if b.len() != TAMANHO || b.get(..4) != Some(MAGIA) {
            return None;
        }
        Some(Self {
            margem: i32::from_le_bytes(b.get(4..8)?.try_into().ok()?),
            vies: i32::from_le_bytes(b.get(8..12)?.try_into().ok()?),
            pesos: b.get(12..)?,
        })
    }

    /// A soma dos pesos dos n-gramas, mais o viés.
    #[must_use]
    pub fn pontua(&self, texto: &str) -> i64 {
        let mut soma = i64::from(self.vies);
        caracteristicas(texto, |i| {
            if let Some(&[a, b]) = self.pesos.get(2 * i..2 * i + 2) {
                soma += i64::from(i16::from_le_bytes([a, b]));
            }
        });
        soma
    }

    /// `true` só quando o modelo tem certeza de que é conversa.
    #[must_use]
    pub fn conversa(&self, texto: &str) -> bool {
        self.pontua(texto) > i64::from(self.margem)
    }
}
