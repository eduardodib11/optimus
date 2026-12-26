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

/// As notas de `consulta` contra cada texto, na ordem deles; 0 quer dizer que
/// nenhuma palavra aparece. Cada texto é partido uma vez e só as contagens
/// ficam: 2 MiB de itens não viram 2 MiB de palavras na memória.
#[must_use]
pub fn notas<'a>(consulta: &str, textos: impl Iterator<Item = &'a str>) -> Vec<u64> {
    let mut termos = palavras(consulta);
    termos.sort_unstable();
    termos.dedup();
    // De cada texto: o número de palavras e quantas vezes cada termo aparece.
    let docs: Vec<(u64, Vec<u64>)> = textos
        .map(|t| {
            let mut tf = alloc::vec![0; termos.len()];
            let mut tamanho = 0;
            for p in palavras(t) {
                tamanho += 1;
                if let Ok(i) = termos.binary_search(&p) {
                    tf[i] += 1;
                }
            }
            (tamanho, tf)
        })
        .collect();
    let n = docs.len() as u64;
    let total: u64 = docs.iter().map(|d| d.0).sum();
    let media = (total * UM / n.max(1)).max(1);
    let mut notas = alloc::vec![0; docs.len()];
    for i in 0..termos.len() {
        let df = docs.iter().filter(|d| d.1[i] > 0).count() as u64;
        if df == 0 {
            continue;
        }
        let idf = ln(UM + (2 * (n - df) + 1) * UM / (2 * df + 1));
        for (nota, (tamanho, tf)) in notas.iter_mut().zip(&docs) {
            let tf = tf[i];
            if tf == 0 {
                continue;
            }
            let relativo = (tamanho * UM) * UM / media;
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
        let docs = [
            "telha de zinco para o galpão norte e sul e leste",
            "telha ondulada",
            "telha",
            "contrato do galpão",
        ];
        let notas = |c| notas(c, docs.iter().copied());
        let n = notas("telha galpão contrato");
        assert!(n[3] > n[0], "{n:?}");
        assert!(n[2] > n[1], "{n:?}");
        assert_eq!(notas("nada"), [0; 4]);
        assert_eq!(super::notas("telha", [].into_iter()), [0; 0]);
    }
}
