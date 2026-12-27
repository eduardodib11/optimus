//! Os atalhos da barra de baixo e os painéis fixados (T-877; ADR 0091, itens
//! 5 e 9). Um atalho de fábrica ou do usuário envia o pedido pela Conversa,
//! como se digitado. Uma sugestão da IA só preenche o campo: quem envia é o
//! usuário. Nada disso dá permissão a ninguém; o pedido passa pela política.

use alloc::string::String;
use alloc::vec::Vec;

/// Painéis que o usuário pode fixar; sobram 2 specs vivas para a IA.
pub const MAX_FIXADOS: usize = 6;
/// Atalhos que o usuário pode fixar.
pub const MAX_ATALHOS: usize = 6;
/// Sugestões da IA guardadas; as mais antigas saem.
pub const MAX_SUGESTOES: usize = 2;
/// Caracteres de uma sugestão: ela cabe inteira no campo da Cabine, para o
/// usuário ler tudo antes de enviar.
pub const MAX_SUGESTAO: usize = 80;

/// Os atalhos de fábrica: o rótulo e o pedido, que o `ai-router` resolve sem
/// modelo. Os primeiros saem mesmo na Cabine menor.
pub const FABRICA: [(&str, &str); 6] = [
    ("Estado do sistema", "status do sistema"),
    ("Meus arquivos", "liste meus arquivos"),
    ("Memória livre", "quanta memória livre"),
    ("Que horas são", "que horas são"),
    ("Sobre mim", "o que você sabe sobre mim"),
    ("Desfazer", "desfazer"),
];

/// O que um botão da tela faz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Acao {
    /// Envia o pedido pela Conversa (atalho de fábrica ou do usuário).
    Enviar(String),
    /// Só põe o texto no campo (sugestão da IA).
    Preencher(String),
    /// Larga um atalho do usuário.
    SoltarAtalho(String),
    /// Fixa a spec de `id`.
    Fixar(String),
    /// Solta a spec de `id`.
    Soltar(String),
}

/// Quem pôs um atalho na barra.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origem {
    Fabrica,
    Usuario,
    Ia,
}

/// Um atalho na barra.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Atalho<'a> {
    pub rotulo: &'a str,
    pub texto: &'a str,
    pub origem: Origem,
}

impl Atalho<'_> {
    /// O clique nele.
    pub fn acao(&self) -> Acao {
        let texto = String::from(self.texto);
        match self.origem {
            Origem::Fabrica | Origem::Usuario => Acao::Enviar(texto),
            Origem::Ia => Acao::Preencher(texto),
        }
    }
}

/// Os atalhos nos `n` lugares da barra, cada um com o seu. Os lugares são
/// fixos: os do usuário e os de fábrica enchem da esquerda, e as sugestões
/// ficam no fim, sem empurrar os outros.
pub(crate) fn lugares<'a>(
    n: usize,
    usuario: &'a [String],
    sugestoes: &'a [String],
) -> Vec<(usize, Atalho<'a>)> {
    let novas = sugestoes.len().min(if n >= 6 { 2 } else { 1 });
    let livres = n.saturating_sub(novas);
    // Se não cabem todos, ficam os fixados por último.
    let usuario = &usuario[usuario.len().saturating_sub(livres)..];
    let meus = usuario.iter().map(|t| Atalho {
        rotulo: t,
        texto: t,
        origem: Origem::Usuario,
    });
    let fabrica = FABRICA.iter().map(|&(rotulo, texto)| Atalho {
        rotulo,
        texto,
        origem: Origem::Fabrica,
    });
    let ia = sugestoes[sugestoes.len() - novas..].iter().map(|t| Atalho {
        rotulo: t,
        texto: t,
        origem: Origem::Ia,
    });
    meus.chain(fabrica)
        .take(livres)
        .enumerate()
        .chain((livres..).zip(ia))
        .collect()
}

/// A sugestão como entra no campo, ou `None` se ela pode esconder texto de
/// quem a lê: só o que a fonte mostra, numa linha de até [`MAX_SUGESTAO`].
#[must_use]
pub fn sugestao(texto: &str) -> Option<String> {
    let visivel = |c: char| {
        matches!(c, ' '..='~' | '\u{a1}'..='\u{ff}' | '‘' | '’' | '“' | '”' | '–' | '—' | '…' | '€')
            && c != '\u{ad}'
    };
    let palavras: Vec<&str> = texto.split(' ').filter(|p| !p.is_empty()).collect();
    let limpo = palavras.join(" ");
    let cabe = (1..=MAX_SUGESTAO).contains(&limpo.chars().count());
    (cabe && limpo.chars().all(visivel)).then_some(limpo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_a_sugestao_preenche_e_os_lugares_nao_andam() {
        let meus = [String::from("a"), String::from("b")];
        let ia = [String::from("x"), String::from("y")];
        for n in [4, 6] {
            let sem = lugares(n, &meus, &[]);
            let com = lugares(n, &meus, &ia);
            assert_eq!((sem.len(), com.len()), (n, n));
            let novas = if n == 6 { 2 } else { 1 };
            assert_eq!(sem[..n - novas], com[..n - novas]);
            for (i, a) in &com {
                let ia = a.origem == Origem::Ia;
                assert_eq!(ia, *i >= n - novas);
                assert_eq!(ia, matches!(a.acao(), Acao::Preencher(_)));
            }
            assert_eq!(com[n - 1].1.texto, "y", "a mais nova");
        }
        let muitos: Vec<String> = (0..MAX_ATALHOS).map(|i| alloc::format!("{i}")).collect();
        let quatro = lugares(4, &muitos, &[]);
        assert_eq!(quatro[0].1.texto, "2");
        assert!(quatro.iter().all(|(_, a)| a.origem == Origem::Usuario));
    }

    #[test]
    fn os_de_fabrica_nao_precisam_do_modelo() {
        let roteador = ai_router::Roteador::novo().unwrap();
        for (rotulo, texto) in FABRICA {
            let destino = roteador.roteia(texto);
            assert!(
                matches!(
                    destino,
                    ai_router::Destino::Plano(_) | ai_router::Destino::Desfazer
                ),
                "{rotulo}"
            );
        }
    }

    #[test]
    fn sugestao_nao_esconde_texto() {
        assert_eq!(
            sugestao("  liste   meus arquivos ").unwrap(),
            "liste meus arquivos"
        );
        assert_eq!(
            sugestao("o que há de “novo”? ação…").unwrap(),
            "o que há de “novo”? ação…"
        );
        for ruim in [
            "",
            "   ",
            "a\nb",
            "a\tb",
            "a\u{200b}b",
            "a\u{202e}b",
            "a\u{ad}b",
            "a\u{a0}b",
            "a\u{e0041}",
            "a\u{2028}b",
        ] {
            assert_eq!(sugestao(ruim), None, "{ruim:?}");
        }
        assert!(sugestao(&"a".repeat(MAX_SUGESTAO)).is_some());
        assert!(sugestao(&"a".repeat(MAX_SUGESTAO + 1)).is_none());
    }
}
