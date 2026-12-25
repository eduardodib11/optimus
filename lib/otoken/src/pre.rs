//! Pré-tokenizadores: cortam o texto em palavras, e o BPE junta bytes só
//! dentro de cada uma. Imitam os separadores escritos à mão do `llama.cpp`
//! (`unicode.cpp`), que são a referência de paridade, e não as expressões
//! regulares que eles aproximam.

use crate::unicode::{is_letter, is_number, is_space};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pre {
    /// `dbrx`: Granite 4.0 (as regras do Llama 3).
    Dbrx,
    /// `granite-docling`: Granite 4.2 (as regras do GPT-2).
    GraniteDocling,
}

impl Pre {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "dbrx" => Some(Self::Dbrx),
            "granite-docling" => Some(Self::GraniteDocling),
            _ => None,
        }
    }

    /// Tamanho em bytes da primeira palavra de `s`, que não pode ser vazio.
    pub(crate) fn word_len(self, s: &str) -> usize {
        let mut rest = s.chars();
        let c = rest.next().unwrap_or_default();
        let next = rest.clone().next();
        if c == '\''
            && let Some(len) = self.contraction(rest)
        {
            return len;
        }
        match self {
            Self::Dbrx => dbrx(s, c, next),
            Self::GraniteDocling => gpt2(s, c, next),
        }
    }

    /// `'s`, `'t`, `'re` e companhia, depois do apóstrofo.
    fn contraction(self, mut rest: core::str::Chars<'_>) -> Option<usize> {
        let fold = |c: char| match self {
            Self::Dbrx => c.to_ascii_lowercase(),
            Self::GraniteDocling => c,
        };
        let a = fold(rest.next()?);
        if matches!(a, 's' | 't' | 'm' | 'd') {
            return Some(2);
        }
        let b = fold(rest.next()?);
        matches!((a, b), ('r' | 'v', 'e') | ('l', 'l')).then_some(3)
    }
}

/// Bytes do começo de `s` cujos caracteres passam em `keep`.
fn span(s: &str, keep: impl Fn(char) -> bool) -> usize {
    s.find(|c| !keep(c)).unwrap_or(s.len())
}

fn is_other(c: char) -> bool {
    !(is_space(c) || is_letter(c) || is_number(c))
}

fn dbrx(s: &str, c: char, next: Option<char>) -> usize {
    let first = c.len_utf8();
    // [^\r\n\p{L}\p{N}]?\p{L}+
    if !matches!(c, '\r' | '\n') && !is_number(c) && (is_letter(c) || next.is_some_and(is_letter)) {
        return first + span(&s[first..], is_letter);
    }
    // \p{N}{1,3}
    if is_number(c) {
        return s
            .chars()
            .take(3)
            .take_while(|&c| is_number(c))
            .map(char::len_utf8)
            .sum();
    }
    //  ?[^\s\p{L}\p{N}]+[\r\n]*
    let head = if c == ' ' { next } else { Some(c) };
    if head.is_none_or(is_other) {
        let skip = usize::from(c == ' ');
        let end = skip + span(&s[skip..], is_other);
        return end + span(&s[end..], |c| matches!(c, '\r' | '\n'));
    }
    // \s*[\r\n]+
    let spaces = &s[..span(s, is_space)];
    if let Some(i) = spaces.rfind(['\r', '\n']) {
        return i + 1;
    }
    blank(s, spaces)
}

fn gpt2(s: &str, c: char, next: Option<char>) -> usize {
    let head = if c == ' ' { next } else { Some(c) };
    let skip = usize::from(c == ' ');
    if let Some(head) = head {
        for class in [is_letter, is_number, is_other] {
            if class(head) {
                return skip + span(&s[skip..], class);
            }
        }
    }
    blank(s, &s[..span(s, is_space)])
}

/// `\s+(?!\S)|\s+`: o último espaço antes de um texto fica para a palavra
/// seguinte.
fn blank(s: &str, spaces: &str) -> usize {
    let Some(last) = spaces.chars().next_back() else {
        return s.chars().next().map_or(0, char::len_utf8);
    };
    let before_last = spaces.len() - last.len_utf8();
    if before_last > 0 && spaces.len() < s.len() {
        before_last
    } else {
        spaces.len()
    }
}
