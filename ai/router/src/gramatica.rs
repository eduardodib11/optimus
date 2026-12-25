//! A gramática fixa de comandos de `data/router/comandos.txt`.
//!
//! Cada bloco começa em `[nome]`, tem uma ou mais frases `> …` e o plano OPS
//! que elas devolvem. Numa frase, `(a|b)` é uma das palavras, `[a|b]` é
//! opcional e `{x}` pega uma ou mais palavras do pedido, que entram no plano
//! no lugar de `{x}` escapadas como texto do OPS. `{n}` é o mesmo, mas só
//! pega uma conta (dígitos e operadores): "quanto é a taxa?" não é conta.

use alloc::string::String;
use alloc::vec::Vec;

use crate::texto::dobra;

/// Maior pedido, em palavras, que a gramática olha.
const MAX_PALAVRAS: usize = 64;

#[derive(Debug)]
enum Peca {
    /// Uma das palavras; `true` se pode faltar.
    Palavra(Vec<String>, bool),
    /// `{x}`, ou `{n}` com `true`.
    Captura(bool),
}

#[derive(Debug)]
struct Comando {
    frases: Vec<Vec<Peca>>,
    plano: String,
}

/// Os comandos lidos.
#[derive(Debug)]
pub struct Gramatica(Vec<Comando>);

fn peca(p: &str) -> Option<Peca> {
    match p {
        "{x}" => return Some(Peca::Captura(false)),
        "{n}" => return Some(Peca::Captura(true)),
        _ => {}
    }
    let (corpo, opcional) = match (p.strip_prefix('('), p.strip_prefix('[')) {
        (Some(c), _) => (c.strip_suffix(')')?, false),
        (_, Some(c)) => (c.strip_suffix(']')?, true),
        _ => (p, false),
    };
    let palavras: Vec<String> = corpo.split('|').map(dobra).collect();
    let vazia = palavras.iter().any(String::is_empty);
    (!vazia).then_some(Peca::Palavra(palavras, opcional))
}

/// Uma frase que casou: o trecho de `{x}`, se ela tem captura.
struct Casou(Option<(usize, usize)>);

/// Casa `pecas` com as palavras inteiras.
fn casa(pecas: &[Peca], palavras: &[String], de: usize) -> Option<Casou> {
    let Some((p, resto)) = pecas.split_first() else {
        return (de == palavras.len()).then_some(Casou(None));
    };
    match p {
        Peca::Palavra(opcoes, opcional) => {
            if palavras.get(de).is_some_and(|w| opcoes.contains(w))
                && let Some(r) = casa(resto, palavras, de + 1)
            {
                return Some(r);
            }
            if *opcional {
                casa(resto, palavras, de)
            } else {
                None
            }
        }
        // A captura mais curta que deixa o resto casar. Só há uma por frase.
        Peca::Captura(conta) => (de + 1..=palavras.len())
            .filter(|&ate| !conta || palavras.get(de..ate).is_some_and(e_conta))
            .find_map(|ate| casa(resto, palavras, ate).map(|_| Casou(Some((de, ate))))),
    }
}

fn e_conta(palavras: &[String]) -> bool {
    let mut c = palavras.iter().flat_map(|p| p.chars());
    c.clone().any(|c| c.is_ascii_digit())
        && c.all(|c| c.is_ascii_digit() || "+-*/().,x%^".contains(c))
}

/// `valor` como o miolo de um texto do OPS; `None` se o OPS o recusaria.
fn escapa(valor: &str) -> Option<String> {
    let mut s = String::new();
    for c in valor.chars() {
        match c {
            '"' => s.push_str("\\\""),
            '\\' => s.push_str("\\\\"),
            c if c.is_control() => return None,
            '\u{2028}'
            | '\u{2029}'
            | '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}' => return None,
            c => s.push(c),
        }
    }
    Some(s)
}

/// O trecho original das palavras `de..ate`, sem a pontuação do fim da frase
/// nem aspas em volta.
fn trecho<'a>(texto: &'a str, originais: &[&'a str], de: usize, ate: usize) -> Option<&'a str> {
    let inicio = originais.get(de)?.as_ptr() as usize - texto.as_ptr() as usize;
    let ultima = originais.get(ate.checked_sub(1)?)?;
    let fim = ultima.as_ptr() as usize - texto.as_ptr() as usize + ultima.len();
    let t = texto
        .get(inicio..fim)?
        .trim_end_matches(['?', '!', '.', ',']);
    let t = t
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(t);
    (!t.is_empty()).then_some(t)
}

impl Gramatica {
    /// Lê o arquivo de comandos; `None` se um bloco estiver malformado.
    #[must_use]
    pub fn le(fonte: &str) -> Option<Self> {
        let mut comandos: Vec<Comando> = Vec::new();
        for linha in fonte.lines() {
            if linha.starts_with('#') {
                continue;
            }
            if linha.starts_with('[') {
                comandos.push(Comando {
                    frases: Vec::new(),
                    plano: String::new(),
                });
            } else if let Some(frase) = linha.strip_prefix("> ") {
                let pecas: Option<Vec<Peca>> = frase.split_whitespace().map(peca).collect();
                comandos.last_mut()?.frases.push(pecas?);
            } else if !linha.trim().is_empty() {
                let c = comandos.last_mut()?;
                c.plano.push_str(linha);
                c.plano.push('\n');
            }
        }
        let inteiros = comandos
            .iter()
            .all(|c| !c.frases.is_empty() && !c.plano.is_empty());
        (inteiros && !comandos.is_empty()).then_some(Self(comandos))
    }

    /// O plano do primeiro comando com uma frase que casa o pedido inteiro.
    #[must_use]
    pub fn casa(&self, texto: &str) -> Option<String> {
        let (originais, palavras): (Vec<&str>, Vec<String>) = texto
            .split_whitespace()
            .map(|p| (p, dobra(p)))
            .filter(|(_, d)| !d.is_empty())
            .take(MAX_PALAVRAS + 1)
            .unzip();
        if palavras.is_empty() || palavras.len() > MAX_PALAVRAS {
            return None;
        }
        for comando in &self.0 {
            for frase in &comando.frases {
                let Some(Casou(captura)) = casa(frase, &palavras, 0) else {
                    continue;
                };
                let Some((de, ate)) = captura else {
                    return Some(comando.plano.clone());
                };
                let valor = escapa(trecho(texto, &originais, de, ate)?)?;
                return Some(comando.plano.replace("{x}", &valor).replace("{n}", &valor));
            }
        }
        None
    }
}
