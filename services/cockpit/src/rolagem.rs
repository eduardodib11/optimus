//! Rolagem e mouse na Tarefa (T-847): a spec mais alta que a tela rola com
//! Page Up e Page Down, arrastando com o botão esquerdo, ou sozinha, para
//! mostrar o campo com o foco. Um clique sem arrasto escolhe o campo.
//!
//! O desenho devolve o [`Mapa`] do quadro; o `Cockpit` o usa para saber onde
//! o clique caiu e até onde dá para rolar.

use alloc::vec::Vec;

use forge::Rect;

use crate::atalhos::Acao;

/// Deslocamento, em pixels, a partir do qual o aperto vira arrasto.
const FOLGA: i32 = 4;

/// O que o último quadro pôs na tela.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mapa {
    /// Onde está cada linha clicável, em pixels da superfície, e o item dela.
    pub alvos: Vec<(Rect, usize)>,
    /// Quanto o quadro está rolado.
    pub rolagem: i32,
    /// O máximo que dá para rolar; zero se a spec cabe na tela.
    pub maximo: i32,
    /// Onde está o cartão da spec, sem o avanço de quando o ponteiro está
    /// sobre ele.
    pub cartao: Option<Rect>,
    /// O cartão do gráfico de fábrica, que muda a cada leitura (o `xtask`
    /// o deixa fora da comparação de pixels).
    pub grafico: Option<Rect>,
    /// A área que se mexe: nos quadros de animação só ela muda (o `xtask` a
    /// deixa fora da comparação de pixels).
    pub movel: Option<Rect>,
    /// Os atalhos e os botões de fixar e soltar, na ordem do Tab (T-877).
    pub botoes: Vec<(Rect, Acao)>,
}

impl Mapa {
    /// O item da linha em (`x`, `y`).
    #[must_use]
    pub fn item(&self, x: i32, y: i32) -> Option<usize> {
        let dentro = |r: &Rect| (r.x0..r.x1).contains(&x) && (r.y0..r.y1).contains(&y);
        self.alvos.iter().find(|(r, _)| dentro(r)).map(|a| a.1)
    }

    /// O botão em (`x`, `y`).
    #[must_use]
    pub fn botao(&self, x: i32, y: i32) -> Option<&Acao> {
        let dentro = |r: &Rect| (r.x0..r.x1).contains(&x) && (r.y0..r.y1).contains(&y);
        self.botoes.iter().find(|(r, _)| dentro(r)).map(|a| &a.1)
    }
}

/// O botão esquerdo apertado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Aperto {
    x: i32,
    y: i32,
    /// A linha anterior do ponteiro.
    ultimo: i32,
    arrastou: bool,
}

/// O que um evento do ponteiro pede.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Gesto {
    /// Nada.
    Nenhum,
    /// Rolar tantos pixels (positivo desce na spec).
    Rolar(i32),
    /// Um clique em (`x`, `y`).
    Clique(i32, i32),
}

/// Acompanha o botão esquerdo.
pub(crate) fn gesto(aperto: &mut Option<Aperto>, x: i32, y: i32, esquerdo: bool) -> Gesto {
    match (aperto.as_mut(), esquerdo) {
        (None, true) => {
            *aperto = Some(Aperto {
                x,
                y,
                ultimo: y,
                arrastou: false,
            });
            Gesto::Nenhum
        }
        (Some(a), true) => {
            a.arrastou |= (x - a.x).abs() >= FOLGA || (y - a.y).abs() >= FOLGA;
            if !a.arrastou {
                return Gesto::Nenhum;
            }
            // O conteúdo acompanha o ponteiro.
            let d = a.ultimo - y;
            a.ultimo = y;
            Gesto::Rolar(d)
        }
        (Some(a), false) => {
            let clique = (!a.arrastou).then_some((a.x, a.y));
            *aperto = None;
            clique.map_or(Gesto::Nenhum, |(x, y)| Gesto::Clique(x, y))
        }
        (None, false) => Gesto::Nenhum,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clique_e_arrasto() {
        let mut a = None;
        assert_eq!(gesto(&mut a, 10, 100, true), Gesto::Nenhum);
        assert_eq!(gesto(&mut a, 11, 101, true), Gesto::Nenhum);
        assert_eq!(gesto(&mut a, 11, 101, false), Gesto::Clique(10, 100));
        gesto(&mut a, 10, 100, true);
        assert_eq!(gesto(&mut a, 10, 60, true), Gesto::Rolar(40));
        assert_eq!(gesto(&mut a, 10, 70, true), Gesto::Rolar(-10));
        assert_eq!(gesto(&mut a, 10, 70, false), Gesto::Nenhum);
        assert_eq!(gesto(&mut a, 10, 70, false), Gesto::Nenhum);
    }
}
