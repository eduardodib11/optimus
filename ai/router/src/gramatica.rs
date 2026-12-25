//! A gramática fixa de comandos de `data/router/comandos.txt`.
//!
//! Cada bloco começa em `[nome]`, tem uma ou mais frases `> …` e o plano OPS
//! que elas devolvem. Numa frase, `(a|b)` é uma das palavras, `[a|b]` é
//! opcional e `{x}` pega uma ou mais palavras do pedido, que entram no plano
//! no lugar de `{x}` escapadas como texto do OPS. `{n}` é o mesmo, mas só
//! pega uma conta (dígitos e operadores): "quanto é a taxa?" não é conta.
//!
//! Sem aspas, `{x}` é um nome só: uma palavra, ou várias sem conectivo que
//! terminem numa extensão. "leia o arquivo a.txt e resuma" tem mais de um
//! passo e vai ao planejador.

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

/// Palavras que, num nome sem aspas, dizem que o pedido continua.
const CONECTIVOS: [&str; 14] = [
    "e", "ou", "depois", "entao", "mas", "para", "pra", "por", "and", "or", "then", "but", "from",
    "please",
];

/// Uma frase que casou: o trecho da captura, se ela tem uma, e se é conta.
struct Casou(Option<(usize, usize, bool)>);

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
            .find_map(|ate| casa(resto, palavras, ate).map(|_| Casou(Some((de, ate, *conta))))),
    }
}

/// `valor` (original) e `palavras` (dobradas) são um nome só?
fn um_nome(valor: &str, palavras: &[String]) -> bool {
    if valor.starts_with('"') {
        // Um par de aspas, em volta de tudo.
        return valor.len() > 2 && valor.ends_with('"') && valor.matches('"').count() == 2;
    }
    let extensao = |p: &String| {
        p.rsplit_once('.').is_some_and(|(nome, ext)| {
            !nome.is_empty() && !ext.is_empty() && ext.chars().all(char::is_alphanumeric)
        })
    };
    palavras.len() == 1
        || (palavras.last().is_some_and(extensao)
            && !valor.contains([',', ';'])
            && !palavras.iter().any(|p| CONECTIVOS.contains(&p.as_str())))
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

/// O trecho original das palavras `de..ate`, sem a pontuação do fim da frase.
fn trecho<'a>(texto: &'a str, originais: &[&'a str], de: usize, ate: usize) -> Option<&'a str> {
    let inicio = originais.get(de)?.as_ptr() as usize - texto.as_ptr() as usize;
    let ultima = originais.get(ate.checked_sub(1)?)?;
    let fim = ultima.as_ptr() as usize - texto.as_ptr() as usize + ultima.len();
    Some(
        texto
            .get(inicio..fim)?
            .trim_end_matches(['?', '!', '.', ',']),
    )
}

/// O plano com a captura no lugar do marcador; `None` se ela não serve.
fn preenche(plano: &str, valor: &str, palavras: &[String], conta: bool) -> Option<String> {
    let marcador = if conta {
        "{n}"
    } else if um_nome(valor, palavras) {
        "{x}"
    } else {
        return None;
    };
    let valor = valor
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(valor);
    // Uma troca só: o texto do usuário nunca é relido como marcador.
    (!valor.is_empty()).then_some(())?;
    Some(plano.replace(marcador, &escapa(valor)?))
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
                let Some((de, ate, conta)) = captura else {
                    return Some(comando.plano.clone());
                };
                let valor = trecho(texto, &originais, de, ate)?;
                let palavras = palavras.get(de..ate)?;
                if let Some(plano) = preenche(&comando.plano, valor, palavras, conta) {
                    return Some(plano);
                }
            }
        }
        None
    }
}
