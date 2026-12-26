//! Busca por palavras: BM25 em ponto fixo (ADR 0087, item 8). O índice é
//! derivado dos itens, então é montado a cada consulta e nunca vai ao disco.

use alloc::string::String;
use alloc::vec::Vec;

/// Frações em 16 bits.
const UM: u64 = 1 << 16;
/// `k1 = 1,2` e `b = 0,75`.
const K1: u64 = 78_643;
const B: u64 = 49_152;
const LN2: u64 = 45_426;

/// Palavras que quase todo texto tem, em pt-BR e en-US.
const VAZIAS: &[&str] = &[
    "a", "o", "as", "os", "um", "uma", "de", "do", "da", "dos", "das", "e", "em", "no", "na",
    "que", "com", "para", "por", "se", "me", "eu", "meu", "minha", "voce", "qual", "como", "the",
    "an", "of", "and", "to", "in", "on", "is", "it", "my", "i", "you", "what",
];

/// Minúscula sem acento, para `não` e `nao` serem a mesma palavra.
fn dobra(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        c => c,
    }
}

/// As palavras de um texto, sem as vazias.
#[must_use]
pub fn palavras(texto: &str) -> Vec<String> {
    texto
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .map(|p| p.chars().map(dobra).collect::<String>())
        .filter(|p| !VAZIAS.contains(&p.as_str()))
        .collect()
}

/// `ln(x)` em ponto fixo, para `x >= 1` (em 16 bits de fração).
fn ln(x: u64) -> u64 {
    let x = x.max(UM);
    let inteiro = u64::from(x.ilog2()) - 16;
    // A mantissa em [1, 2), e um bit da fração por quadrado.
    let mut m = x >> inteiro;
    let mut fracao = 0;
    for bit in (0..16).rev() {
        m = (m * m) >> 16;
        if m >= 2 * UM {
            fracao |= 1 << bit;
            m >>= 1;
        }
    }
    (((inteiro << 16) | fracao) * LN2) >> 16
}

/// As notas de `consulta` contra cada documento (as palavras dele), na ordem
/// dos documentos; 0 quer dizer que nenhuma palavra aparece.
#[must_use]
pub fn notas(consulta: &str, documentos: &[Vec<String>]) -> Vec<u64> {
    let mut termos = palavras(consulta);
    termos.sort_unstable();
    termos.dedup();
    let n = documentos.len() as u64;
    let total: u64 = documentos.iter().map(|d| d.len() as u64).sum();
    let media = (total * UM / n.max(1)).max(1);
    let mut notas = alloc::vec![0; documentos.len()];
    for termo in &termos {
        let conta = |d: &Vec<String>| d.iter().filter(|p| *p == termo).count() as u64;
        let tf: Vec<u64> = documentos.iter().map(conta).collect();
        let df = tf.iter().filter(|t| **t > 0).count() as u64;
        if df == 0 {
            continue;
        }
        let idf = ln(UM + (2 * (n - df) + 1) * UM / (2 * df + 1));
        for ((nota, tf), d) in notas.iter_mut().zip(tf).zip(documentos) {
            if tf == 0 {
                continue;
            }
            let relativo = (d.len() as u64 * UM) * UM / media;
            let norma = K1 * (UM - B + B * relativo / UM) / UM;
            let parte = tf * (K1 + UM) * UM / (tf * UM + norma);
            *nota += idf * parte / UM;
        }
    }
    notas
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_ln_bate_com_o_da_biblioteca() {
        for x in [1.0f64, 1.5, 2.0, 7.25, 1000.0, 65536.0] {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let achado = ln((x * 65536.0) as u64) as f64 / 65536.0;
            assert!((achado - x.ln()).abs() < 1e-3, "{x}: {achado}");
        }
    }

    #[test]
    fn acento_e_caixa_nao_separam() {
        assert_eq!(palavras("Não, É o CONTRATO!"), ["nao", "contrato"]);
    }

    #[test]
    fn a_palavra_rara_pesa_mais_e_o_texto_curto_ganha() {
        let docs: Vec<Vec<String>> = [
            "telha de zinco para o galpão norte e sul e leste",
            "telha ondulada",
            "telha",
            "contrato do galpão",
        ]
        .iter()
        .map(|d| palavras(d))
        .collect();
        let n = notas("telha galpão contrato", &docs);
        assert!(n[3] > n[0], "{n:?}");
        assert!(n[2] > n[1], "{n:?}");
        assert_eq!(notas("nada", &docs), [0; 4]);
        assert_eq!(notas("telha", &[]), [0; 0]);
    }
}
