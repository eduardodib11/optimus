//! HTML em texto simples (ADR 0090, item 6).
//!
//! Não é um navegador: não monta árvore, não executa script, não aplica
//! estilo e não busca nada. Uma passada tira as marcas, pula o conteúdo de
//! `script`, `style`, `template`, `svg`, `iframe`, `noembed` e `noframes`,
//! resolve as referências de caractere e junta os espaços. O tempo é linear
//! na entrada, qualquer que seja ela.
//!
//! A saída é UTF-8 sem caracteres de controle (salvo `\n` e `\t`) e sem os
//! invisíveis que escondem texto de quem lê: marcas de direção, largura
//! zero, seletores de variação e os caracteres *tag* (U+E0000).

/// Codificação do corpo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charset {
    /// UTF-8; byte inválido vira U+FFFD.
    Utf8,
    /// `windows-1252`, que os navegadores usam também para ISO-8859-1.
    Windows1252,
    /// Não declarada: UTF-8 se o corpo todo for válido, senão
    /// `windows-1252`.
    Unknown,
}

impl Charset {
    /// A codificação declarada num `Content-Type`.
    #[must_use]
    pub fn from_content_type(value: &[u8]) -> Self {
        let charset = value
            .split(|&b| b == b';')
            .skip(1)
            .find_map(|p| {
                let (key, v) = p.trim_ascii().split_at_checked(8)?;
                key.eq_ignore_ascii_case(b"charset=").then_some(v)
            })
            .map(|v| v.strip_prefix(b"\"").unwrap_or(v))
            .map(|v| v.strip_suffix(b"\"").unwrap_or(v));
        let is = |name: &str| charset.is_some_and(|c| c.eq_ignore_ascii_case(name.as_bytes()));
        if is("utf-8") {
            Self::Utf8
        } else if ["iso-8859-1", "windows-1252", "latin1", "us-ascii"]
            .into_iter()
            .any(is)
        {
            Self::Windows1252
        } else {
            Self::Unknown
        }
    }
}

/// Quanto texto foi escrito.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text {
    /// Bytes de UTF-8 válido no começo de `out`.
    pub len: usize,
    /// A saída encheu e o resto foi descartado.
    pub truncated: bool,
}

/// Converte `html` em texto e o escreve em `out`.
pub fn to_text(html: &[u8], charset: Charset, out: &mut [u8]) -> Text {
    let charset = match charset {
        Charset::Unknown if core::str::from_utf8(html).is_ok() => Charset::Utf8,
        Charset::Unknown => Charset::Windows1252,
        other => other,
    };
    let mut w = Writer {
        out,
        len: 0,
        truncated: false,
        breaks: 0,
        space: false,
        pre: false,
    };
    // Elemento cujo conteúdo está sendo pulado, e quantos dele estão abertos.
    let mut skip: Option<(&[u8], usize)> = None;
    let mut i = 0;
    while i < html.len() && !w.truncated {
        let rest = &html[i..];
        if rest[0] != b'<' {
            let (c, n) = match rest[0] {
                b'&' => reference(rest).unwrap_or(('&', 1)),
                _ => decode(rest, charset),
            };
            i += n;
            if skip.is_none() {
                w.char(c);
            }
            continue;
        }
        let closing = rest.get(1) == Some(&b'/');
        let name_at = if closing { 2 } else { 1 };
        match rest.get(name_at) {
            Some(c) if c.is_ascii_alphabetic() => {}
            // Comentário, `<!DOCTYPE`, `<?...>` e `</` seguido de lixo.
            Some(&c) if closing || c == b'!' || c == b'?' => {
                i += skip_markup(rest);
                continue;
            }
            // `<` solto é texto.
            _ => {
                i += 1;
                if skip.is_none() {
                    w.char('<');
                }
                continue;
            }
        }
        // Marca sem fim: o resto do documento é descartado.
        let Some(end) = tag_end(rest) else {
            break;
        };
        i += end;
        let tag = &rest[name_at..end];
        let name_len = tag.iter().position(|&b| ends_name(b)).unwrap_or(tag.len());
        let name = &tag[..name_len];
        let is = |n: &str| name.eq_ignore_ascii_case(n.as_bytes());
        let self_closing = rest[end - 2] == b'/';
        // Conteúdo que não é marcação: só o fim do próprio elemento conta.
        // Só em `svg` e `template` um `<script/>` se fecha sozinho.
        if !(closing || self_closing && skip.is_some())
            && ["script", "style", "iframe", "noembed", "noframes"]
                .into_iter()
                .any(is)
        {
            i += find_end_tag(&html[i..], name);
            continue;
        }
        if let Some((skipped, depth)) = skip {
            if name.eq_ignore_ascii_case(skipped) {
                if closing {
                    skip = (depth > 1).then_some((skipped, depth - 1));
                } else if !self_closing {
                    skip = Some((skipped, depth + 1));
                }
            }
        } else if !(closing || self_closing) && (is("template") || is("svg")) {
            skip = Some((name, 1));
        } else {
            // O primeiro fim de linha depois de `<pre>` não conta.
            if !closing && is("pre") {
                i += usize::from(html[i..].starts_with(b"\r"));
                i += usize::from(html[i..].starts_with(b"\n"));
            }
            w.element(name, closing);
        }
    }
    Text {
        len: w.len,
        truncated: w.truncated,
    }
}

struct Writer<'a> {
    out: &'a mut [u8],
    len: usize,
    truncated: bool,
    /// Fins de linha e espaço pendentes: só saem antes de texto visível.
    breaks: u8,
    space: bool,
    pre: bool,
}

impl Writer<'_> {
    /// Espaçamento que a marca `name`, de abertura ou fim, produz no texto.
    fn element(&mut self, name: &[u8], closing: bool) {
        let is = |n: &str| name.eq_ignore_ascii_case(n.as_bytes());
        if is("pre") {
            self.pre = !closing;
        }
        if is("br") {
            self.breaks = (self.breaks + 1).min(2);
        } else {
            self.breaks = self.breaks.max(block_breaks(name));
        }
        if !closing && (is("td") || is("th")) {
            self.space = true;
        }
        if !closing && is("li") {
            self.char('-');
            self.space = true;
        }
    }

    fn char(&mut self, c: char) {
        let c = if c.is_whitespace() {
            if !self.pre {
                self.space = true;
                return;
            }
            match c {
                '\n' | '\t' => c,
                '\r' => return,
                _ => ' ',
            }
        } else if c.is_control() || invisible(c) {
            return;
        } else {
            c
        };
        let (sep, count) = match (self.len, self.breaks, self.space) {
            (0, ..) | (_, 0, false) => (b' ', 0),
            (_, 0, true) => (b' ', 1),
            (_, n, _) => (b'\n', usize::from(n)),
        };
        let end = self.len + count + c.len_utf8();
        let Some(dst) = self.out.get_mut(self.len..end) else {
            self.truncated = true;
            return;
        };
        dst[..count].fill(sep);
        c.encode_utf8(&mut dst[count..]);
        self.len = end;
        self.breaks = 0;
        self.space = false;
    }
}

/// Caracteres que não se veem e servem para esconder ou reordenar texto.
fn invisible(c: char) -> bool {
    matches!(u32::from(c),
        0x00ad | 0x034f | 0x061c | 0x115f | 0x1160 | 0x17b4 | 0x17b5 | 0x180e
        | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x206f | 0x3164
        | 0xfe00..=0xfe0f | 0xfeff | 0xffa0 | 0xfff9..=0xfffb
        | 0xe0000..=0xe0fff)
}

/// Fins de linha que o elemento pede antes e depois.
fn block_breaks(name: &[u8]) -> u8 {
    const PARAGRAPH: &[&str] = &[
        "blockquote",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "ol",
        "p",
        "pre",
        "table",
        "title",
        "ul",
    ];
    const LINE: &[&str] = &[
        "address",
        "article",
        "aside",
        "body",
        "caption",
        "dd",
        "div",
        "dl",
        "dt",
        "figcaption",
        "figure",
        "footer",
        "form",
        "header",
        "hr",
        "li",
        "main",
        "nav",
        "option",
        "section",
        "tr",
    ];
    let is = |n: &&str| name.eq_ignore_ascii_case(n.as_bytes());
    if PARAGRAPH.iter().any(is) {
        2
    } else {
        u8::from(LINE.iter().any(is))
    }
}

/// Tamanho de um comentário ou declaração; sem fim, é o resto todo.
fn skip_markup(rest: &[u8]) -> usize {
    let close: &[u8] = if rest.starts_with(b"<!--") {
        b"-->"
    } else {
        b">"
    };
    // A partir de 2 para `<!-->` ser um comentário completo.
    rest[2..]
        .windows(close.len())
        .position(|w| w == close)
        .map_or(rest.len(), |at| at + 2 + close.len())
}

fn ends_name(b: u8) -> bool {
    b.is_ascii_whitespace() || b == b'/' || b == b'>'
}

/// Tamanho da marca que começa em `tag`, com o `>`. Um `>` entre aspas num
/// valor de atributo não a fecha.
fn tag_end(tag: &[u8]) -> Option<usize> {
    let mut i = 1;
    loop {
        match *tag.get(i)? {
            b'>' => return Some(i + 1),
            b'=' => {
                i += 1;
                while tag.get(i)?.is_ascii_whitespace() {
                    i += 1;
                }
                let first = tag[i];
                if first == b'"' || first == b'\'' {
                    i += 1 + tag[i + 1..].iter().position(|&b| b == first)? + 1;
                } else {
                    // Sem aspas: vai até o espaço ou o `>`.
                    while !(tag.get(i)?.is_ascii_whitespace() || tag[i] == b'>') {
                        i += 1;
                    }
                }
            }
            _ => i += 1,
        }
    }
}

/// Deslocamento de `</name` em `data`; sem ele, o tamanho de `data`.
fn find_end_tag(data: &[u8], name: &[u8]) -> usize {
    let found = (0..data.len()).find(|&i| {
        data[i..].strip_prefix(b"</").is_some_and(|r| {
            r.len() > name.len()
                && r[..name.len()].eq_ignore_ascii_case(name)
                && ends_name(r[name.len()])
        })
    });
    found.unwrap_or(data.len())
}

/// O próximo caractere (de `data` não vazio) e quantos bytes ele ocupa.
fn decode(data: &[u8], charset: Charset) -> (char, usize) {
    let b = data[0];
    if b.is_ascii() {
        return (char::from(b), 1);
    }
    if charset == Charset::Windows1252 {
        return (windows_1252(u32::from(b)), 1);
    }
    let len = match b {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    };
    data.get(..len)
        .and_then(|s| core::str::from_utf8(s).ok())
        .and_then(|s| s.chars().next())
        .map_or(('\u{fffd}', 1), |c| (c, len))
}

/// O caractere do código `n` lido como `windows-1252`: fora de `0x80..=0x9F`
/// é o próprio Unicode.
fn windows_1252(n: u32) -> char {
    const HIGH: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match n {
        0x80..=0x9f => HIGH.chars().nth((n - 0x80) as usize),
        0 => None,
        _ => char::from_u32(n),
    }
    .unwrap_or('\u{fffd}')
}

/// Nomes de U+00A0 a U+00FF, em ordem.
const LATIN_1: [&str; 96] = [
    "nbsp", "iexcl", "cent", "pound", "curren", "yen", "brvbar", "sect", "uml", "copy", "ordf",
    "laquo", "not", "shy", "reg", "macr", "deg", "plusmn", "sup2", "sup3", "acute", "micro",
    "para", "middot", "cedil", "sup1", "ordm", "raquo", "frac14", "frac12", "frac34", "iquest",
    "Agrave", "Aacute", "Acirc", "Atilde", "Auml", "Aring", "AElig", "Ccedil", "Egrave", "Eacute",
    "Ecirc", "Euml", "Igrave", "Iacute", "Icirc", "Iuml", "ETH", "Ntilde", "Ograve", "Oacute",
    "Ocirc", "Otilde", "Ouml", "times", "Oslash", "Ugrave", "Uacute", "Ucirc", "Uuml", "Yacute",
    "THORN", "szlig", "agrave", "aacute", "acirc", "atilde", "auml", "aring", "aelig", "ccedil",
    "egrave", "eacute", "ecirc", "euml", "igrave", "iacute", "icirc", "iuml", "eth", "ntilde",
    "ograve", "oacute", "ocirc", "otilde", "ouml", "divide", "oslash", "ugrave", "uacute", "ucirc",
    "uuml", "yacute", "thorn", "yuml",
];

/// Os outros nomes comuns em páginas.
const NAMED: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("ndash", '–'),
    ("mdash", '—'),
    ("lsquo", '‘'),
    ("rsquo", '’'),
    ("sbquo", '‚'),
    ("ldquo", '“'),
    ("rdquo", '”'),
    ("bdquo", '„'),
    ("bull", '•'),
    ("hellip", '…'),
    ("euro", '€'),
    ("trade", '™'),
    ("larr", '←'),
    ("rarr", '→'),
];

/// A referência de caractere no começo de `data` (`&...;`) e o seu tamanho.
/// Nome desconhecido ou sem `;` fica como está.
fn reference(data: &[u8]) -> Option<(char, usize)> {
    let body = &data[1..];
    let (start, radix) = match body {
        [b'#', b'x' | b'X', ..] => (2, 16),
        [b'#', ..] => (1, 10),
        _ => (0, 36),
    };
    let body = &body[start..];
    // Um nome tem poucas letras; um número, quantos zeros quiserem. Nenhum
    // dos dois passa por outro `&`, então a soma das buscas é linear.
    let max = if radix == 36 { 8 } else { body.len() };
    let len = body
        .iter()
        .take(max)
        .take_while(|&&b| char::from(b).is_digit(radix))
        .count();
    if len == 0 || body.get(len) != Some(&b';') {
        return None;
    }
    let value = &body[..len];
    let c = if radix == 36 {
        let latin = (0xa0u8..=0xff)
            .zip(LATIN_1)
            .map(|(c, n)| (n, char::from(c)));
        let mut all = NAMED.iter().copied().chain(latin);
        all.find(|(n, _)| n.as_bytes() == value)?.1
    } else {
        windows_1252(value.iter().fold(0u32, |n, &b| {
            n.saturating_mul(radix)
                .saturating_add(char::from(b).to_digit(radix).unwrap_or(0))
        }))
    };
    Some((c, 1 + start + len + 1))
}

#[cfg(test)]
#[path = "html_tests.rs"]
mod tests;
