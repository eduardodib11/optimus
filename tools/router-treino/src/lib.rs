//! Perceptron com média, só em inteiros e sem sorteio: os mesmos dados dão o
//! mesmo modelo, byte a byte.

use ai_router::classificador::{BALDES, MAGIA, TAMANHO, caracteristicas};

/// Passadas pelos dados de treino.
const EPOCAS: usize = 20;

/// Os exemplos de um `.tsv`: `true` para conversa.
///
/// # Errors
/// A primeira linha que não é `conversa<tab>…` nem `planejar<tab>…`.
pub fn exemplos(fonte: &str) -> Result<Vec<(bool, &str)>, String> {
    fonte
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.split_once('\t') {
            Some(("conversa", t)) => Ok((true, t)),
            Some(("planejar", t)) => Ok((false, t)),
            _ => Err(format!("linha sem classe: {l}")),
        })
        .collect()
}

/// O arquivo do modelo treinado em `dados`.
#[must_use]
pub fn treina(dados: &[(bool, &str)]) -> Vec<u8> {
    let listas: Vec<(i64, Vec<usize>)> = dados
        .iter()
        .map(|&(conversa, texto)| {
            let mut i = Vec::new();
            caracteristicas(texto, |b| i.push(b));
            (if conversa { 1 } else { -1 }, i)
        })
        .collect();
    // Alterna as classes, para a ordem do arquivo não pesar.
    let (a, b): (Vec<_>, Vec<_>) = listas.iter().partition(|e| e.0 > 0);
    let ordem: Vec<&(i64, Vec<usize>)> = (0..a.len().max(b.len()))
        .flat_map(|i| [a.get(i), b.get(i)].into_iter().flatten().copied())
        .collect();
    // O último peso é o viés.
    let mut w = vec![0i64; BALDES + 1];
    let mut soma = vec![0i64; BALDES + 1];
    let mut passo = 1i64;
    for _ in 0..EPOCAS {
        for (y, feats) in &ordem {
            let s: i64 = w[BALDES] + feats.iter().map(|&i| w[i]).sum::<i64>();
            if s * y <= 0 {
                for &i in feats.iter().chain(std::iter::once(&BALDES)) {
                    w[i] += y;
                    soma[i] += y * passo;
                }
            }
            passo += 1;
        }
    }
    // Média em ponto fixo (8 bits), presa a `i16`.
    let media: Vec<i64> = w
        .iter()
        .zip(&soma)
        .map(|(&w, &s)| (w * passo - s) * 256 / passo)
        .collect();
    let pico = media.iter().map(|v| v.abs()).max().unwrap_or(0).max(1);
    let escala = |v: i64| v * i64::from(i16::MAX) / pico.max(i64::from(i16::MAX));
    let vies = escala(media[BALDES]);
    let pontos: Vec<i64> = listas
        .iter()
        .map(|(_, f)| vies + f.iter().map(|&i| escala(media[i])).sum::<i64>())
        .collect();
    // "Na dúvida, planejar": a margem é um oitavo da pontuação típica.
    let tipica = pontos.iter().map(|p| p.abs()).sum::<i64>()
        / i64::try_from(pontos.len().max(1)).unwrap_or(1);
    let mut out = Vec::with_capacity(TAMANHO);
    out.extend_from_slice(MAGIA);
    out.extend_from_slice(&i32::try_from(tipica / 8).unwrap_or(i32::MAX).to_le_bytes());
    out.extend_from_slice(&i32::try_from(vies).unwrap_or(0).to_le_bytes());
    for &v in &media[..BALDES] {
        out.extend_from_slice(&i16::try_from(escala(v)).unwrap_or(0).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREINO: &str = include_str!("../../../data/router/treino.tsv");

    #[test]
    fn modelo_do_repositorio_esta_em_dia() {
        let novo = treina(&exemplos(TREINO).unwrap());
        assert!(
            novo == ai_router::PESOS,
            "data/router/modelo.bin está velho: rode `cargo run -p router-treino`"
        );
    }
}
