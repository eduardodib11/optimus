//! A forma comum em que a gramática e o classificador veem o texto: minúsculo,
//! sem acento e sem pontuação nas pontas das palavras.

use alloc::string::String;

fn sem_acento(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        _ => c,
    }
}

/// Uma palavra dobrada; vazia se só tinha pontuação.
#[must_use]
pub fn dobra(palavra: &str) -> String {
    palavra
        .trim_matches(|c: char| matches!(c, '?' | '!' | '.' | ',' | ';' | ':' | '"' | '\''))
        .chars()
        .flat_map(char::to_lowercase)
        .map(sem_acento)
        .collect()
}

/// O texto inteiro dobrado, com um espaço entre as palavras e nas pontas.
#[must_use]
pub fn normaliza(texto: &str) -> String {
    let mut n = String::from(" ");
    for p in texto.split_whitespace() {
        let d = dobra(p);
        if !d.is_empty() {
            n.push_str(&d);
            n.push(' ');
        }
    }
    n
}
