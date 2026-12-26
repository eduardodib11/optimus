extern crate std;

use std::{format, fs, path::PathBuf, string::String, vec, vec::Vec};

use super::*;

fn parse(text: &str) -> Grammar {
    Grammar::parse(text.as_bytes()).unwrap_or_else(|e| panic!("{e:?}: {text}"))
}

fn error(text: &str) -> Error {
    match Grammar::parse(text.as_bytes()) {
        Ok(_) => panic!("aceitou {text}"),
        Err(e) => e,
    }
}

/// `text` é uma frase inteira.
fn matches(g: &Grammar, text: &[u8]) -> bool {
    let mut m = Matcher::new(g).unwrap();
    m.accept(text).unwrap() && m.complete()
}

fn check(grammar: &str, yes: &[&str], no: &[&str]) {
    let g = parse(grammar);
    for text in yes {
        assert!(matches(&g, text.as_bytes()), "{grammar}: recusou {text:?}");
    }
    for text in no {
        assert!(!matches(&g, text.as_bytes()), "{grammar}: aceitou {text:?}");
    }
}

#[test]
fn literais_grupos_e_repeticoes() {
    check(r#"root ::= "ab" | "cd""#, &["ab", "cd"], &["", "a", "abcd"]);
    check(
        r#"root ::= "a"* "b"+ "c"?"#,
        &["b", "aabbc"],
        &["", "a", "bcc"],
    );
    check(
        r#"root ::= "x"{2} "y"{1,3} "z"{2,}"#,
        &["xxyzz", "xxyyyzzzz"],
        &["xyzz", "xxyyyyzz", "xxyz"],
    );
    check(
        "root ::= (\"a\" |\n  \"b\" # um\n)* # dois\n\n",
        &["", "abba"],
        &["c"],
    );
    check(r#"root ::= | "a""#, &["", "a"], &["aa"]);
    check(r#"root ::= ("a"*)* "b""#, &["b", "aaab"], &["a"]);
    check(r#"root ::= ("a"?){3} "b""#, &["b", "aaab"], &["aaaab"]);
}

#[test]
fn regras_recursivas() {
    let g = r#"
root ::= lista
lista ::= "[" (lista ("," lista)*)? "]"
"#;
    check(
        g,
        &["[]", "[[],[[]]]", "[[[[[[[[]]]]]]]]"],
        &["[", "[]]", "[,]"],
    );
    // Recursão à direita e no meio.
    check(
        r#"root ::= "a" root | "b""#,
        &["b", "aaab"],
        &["", "a", "ba"],
    );
    check(r#"root ::= "(" root ")" | """#, &["", "((()))"], &["(()"]);
}

#[test]
fn recursao_a_direita_nao_empilha() {
    let g = parse(r#"root ::= "a" root | "b""#);
    let mut m = Matcher::new(&g).unwrap();
    // Passa do teto de pilhas: se cada `a` empilhasse, falharia.
    for _ in 0..300_000 {
        assert!(m.accept(b"a").unwrap());
    }
    assert!(m.accept(b"b").unwrap() && m.complete());
}

#[test]
fn gramatica_ambigua_nao_explode() {
    // Exponencial em quem guarda um caminho por derivação.
    let g = parse("root ::= s*\ns ::= \"a\" | \"a\" \"a\" | t t\nt ::= \"a\"");
    let mut m = Matcher::new(&g).unwrap();
    for _ in 0..10_000 {
        assert!(m.accept(b"a").unwrap());
    }
    assert!(m.complete());
}

#[test]
fn pilha_sem_fim_falha_em_vez_de_crescer() {
    let g = parse(r#"root ::= "(" root ")" | """#);
    let mut m = Matcher::new(&g).unwrap();
    let failed = (0..200_000).any(|_| m.accept(b"(") == Err(Overflow));
    assert!(failed);
}

/// Se o caractere é da classe.
type Wanted = fn(char) -> bool;

#[test]
fn classes_e_utf8_exatos() {
    // Cada caractere do Unicode contra a definição, nas fronteiras de 1 a 4
    // bytes.
    let cases: [(&str, Wanted); 5] = [
        (".", |_| true),
        (r#"[^"\\\x00-\x1F\x7F-\x9F]"#, |c| {
            !(c == '"' || c == '\\' || c.is_control())
        }),
        (
            r"[a-zà-ÿ\u0800-\u0FFF\U00010000-\U0001F600-]",
            |c| matches!(c, 'a'..='z' | 'à'..='ÿ' | '\u{800}'..='\u{fff}' | '\u{10000}'..='\u{1f600}' | '-'),
        ),
        (
            r"[\x7F-\u0801\uD7FF-\uE000]",
            |c| matches!(c, '\u{7f}'..='\u{801}' | '\u{d7ff}'..='\u{e000}'),
        ),
        (r"[^\u1234-\U0010FFFE]", |c| {
            c < '\u{1234}' || c == '\u{10ffff}'
        }),
    ];
    for (class, wanted) in cases {
        let g = parse(&format!("root ::= {class}"));
        let mut buf = [0; 4];
        let mut m = Matcher::new(&g).unwrap();
        for c in (0..=0x0010_FFFF).filter_map(char::from_u32) {
            m = if m.accept(c.encode_utf8(&mut buf).as_bytes()).unwrap() {
                assert!(wanted(c) && m.complete(), "{class} aceitou {c:?}");
                Matcher::new(&g).unwrap()
            } else {
                assert!(!wanted(c), "{class} recusou {c:?}");
                m
            };
        }
    }
    // Bytes que não são UTF-8: continuação solta, forma longa, substituto e
    // além do Unicode.
    let g = parse("root ::= .*");
    for bad in [
        &[0x80][..],
        &[0xC0, 0x80],
        &[0xE0, 0x80, 0x80],
        &[0xED, 0xA0, 0x80],
        &[0xF4, 0x90, 0x80, 0x80],
        &[0xFF],
    ] {
        assert!(!matches(&g, bad), "{bad:?}");
    }
}

#[test]
fn escapes() {
    check(
        r#"root ::= "\"\\\[\]\n\r\t\x41\u00e7\U0001F600" [\]\[]"#,
        &["\"\\[]\n\r\tAç😀]"],
        &["x"],
    );
}

#[test]
fn recusas() {
    let syntax = [
        "root = \"a\"",
        "root ::= \"a",
        "root ::= [a",
        "root ::= (\"a\"",
        "root ::= \"a\")",
        "root ::= <think>",
        "root ::= !\"a\"",
        "root ::= *",
        "root ::= \"a\"{2,1}",
        "root ::= \"a\"{,2}",
        "root ::= [z-a]",
        r#"root ::= "\q""#,
        r#"root ::= "\uD800""#,
        "::= \"a\"",
        "root ::= \"a\" ::= \"b\"",
    ];
    for text in syntax {
        assert!(matches!(error(text), Error::Syntax(_)), "{text}");
    }
    assert_eq!(error(""), Error::NoRoot);
    assert_eq!(error("a ::= \"a\""), Error::NoRoot);
    assert_eq!(error("root ::= a"), Error::UndefinedRule);
    assert_eq!(
        error("root ::= \"a\"\nroot ::= \"b\""),
        Error::DuplicateRule
    );
    assert_eq!(error("root ::= []"), Error::EmptyClass);
    assert_eq!(error(r"root ::= [^\x00-\U0010FFFF]"), Error::EmptyClass);
    assert_eq!(error(r"root ::= [\U00110000]"), Error::Syntax(20));
    for text in [
        "root ::= root \"a\" | \"b\"",
        "root ::= a\na ::= \"\" root | \"x\"",
        "root ::= a* root | \"x\"\na ::= \"\"",
        "root ::= \"x\" | b\nb ::= c?\nc ::= b \"y\"",
    ] {
        assert_eq!(error(text), Error::LeftRecursion, "{text}");
    }
    for text in [
        "root ::= \"a\" root",
        "root ::= \"a\" | b\nb ::= \"(\" b \")\"",
        "root ::= \"a\"\nsobra ::= sobra",
    ] {
        assert_eq!(error(text), Error::EndlessRule, "{text}");
    }
}

#[test]
fn limites() {
    let big = |n| format!("root ::= \"{}\"", "a".repeat(n));
    parse(&big(MAX_SOURCE - 11));
    assert_eq!(error(&big(MAX_SOURCE)), Error::TooLarge);
    assert_eq!(error("root ::= \"a\"{65536}"), Error::TooLarge);
    assert_eq!(error("root ::= \"a\"{99999999999}"), Error::TooLarge);
    assert_eq!(
        error("root ::= (\"ab\"{60000}){60000}{60000}"),
        Error::TooLarge
    );
    // A contagem soma, não multiplica.
    parse("root ::= ((\"a\"{1000}){1000}){1000}");
    let open = "(".repeat(MAX_DEPTH + 1);
    let close = ")".repeat(MAX_DEPTH + 1);
    assert_eq!(error(&format!("root ::= {open}{close}")), Error::TooLarge);
    let stars = "?".repeat(MAX_DEPTH + 1);
    assert_eq!(error(&format!("root ::= \"a\"{stars}")), Error::TooLarge);
    let nested = format!("{}\"a\"{}", "(".repeat(30), "??)".repeat(30));
    assert_eq!(error(&format!("root ::= {nested}")), Error::TooLarge);
    assert_eq!(
        Grammar::parse(b"root ::= \"\xff\"").err(),
        Some(Error::NotUtf8)
    );
    // Muitos estados sem consumir: o teto de configurações segura.
    let g = parse("root ::= a{20000}\na ::= \"x\"?");
    assert_eq!(Matcher::new(&g).err(), Some(Overflow));
}

#[test]
fn alvos_repetidos_nao_estouram_memoria_nem_tempo() {
    // Alternativas vazias viram um alvo só: nada se acumula.
    let empty = "|".repeat(20_000);
    let g = parse(&format!("root ::= a{{1000}}\na ::= {empty}"));
    let mut m = Matcher::new(&g).unwrap_or_else(|_| panic!("devia caber"));
    assert!(m.complete() && m.stop(0, 1) == Some(Stop::End));
    assert!(!m.accept(b"a").unwrap());
    // Alternativas distintas que voltam ao mesmo ponto: o trabalho tem teto,
    // e a máscara falha logo em vez de prender o `oie`.
    let many = "\"\"? |".repeat(8_000);
    let g = parse(&format!(
        "root ::= item*\nitem ::= [a-z] a{{500}}\na ::= {many} \"\""
    ));
    let tokens = synthetic();
    let mut mask = Mask::default();
    let result = Matcher::new(&g).and_then(|mut m| m.mask(&vocabulary(&tokens), &mut mask));
    assert_eq!(result, Err(Overflow));
}

/// Gerador pseudoaleatório (xorshift).
struct Seed(u64);

impl Seed {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }
}

/// Os tokens do modelo sintético: os 256 bytes, mais pedaços de vários bytes
/// que cruzam fronteiras das gramáticas (e partem caracteres).
fn synthetic() -> Vec<Vec<u8>> {
    let mut tokens: Vec<Vec<u8>> = (0..=255).map(|b| vec![b]).collect();
    let pieces = [
        "\",", "\":", "\"}", "]}", "{\"", "texto", "pontos", "plan", "plan \"", " {\n", "}\n",
        "let ", "if ", "for ", " in ", " = ", " == ", "v_", "mail", ".list", "(\"", "\")", ", ",
        ": ", "true", "false", "123", ".5", "ção", "é ", "\\n", "\\\"", "\n}", "😀", "  ",
    ];
    tokens.extend(pieces.iter().map(|p| p.as_bytes().to_vec()));
    // Metades de um caractere de 4 bytes.
    tokens.push(vec![0xF0, 0x9F]);
    tokens.push(vec![0x98, 0x80, b'"']);
    tokens
}

fn vocabulary(tokens: &[Vec<u8>]) -> Vocabulary {
    Vocabulary::new((0u32..).zip(tokens.iter().map(Vec::as_slice)))
}

/// Uma geração com o modelo sintético: o "logit" de cada token permitido e
/// do fim é sorteado. Devolve o texto e o motivo.
fn generate(
    g: &Grammar,
    tokens: &[Vec<u8>],
    vocabulary: &Vocabulary,
    limit: u32,
    seed: &mut Seed,
) -> (Vec<u8>, Stop) {
    let mut m = Matcher::new(g).unwrap();
    let mut mask = Mask::default();
    let mut text = Vec::new();
    let mut n = 0;
    loop {
        if let Some(stop) = m.stop(n, limit) {
            return (text, stop);
        }
        m.mask(vocabulary, &mut mask).unwrap();
        let allowed: Vec<u32> = mask.iter().collect();
        assert!(!allowed.is_empty(), "máscara vazia depois de {text:?}");
        // O fim entra com peso, para as frases não serem sempre as maiores.
        let end = if m.complete() {
            allowed.len() / 4 + 1
        } else {
            0
        };
        let pick = seed.below(allowed.len() + end);
        let Some(&id) = allowed.get(pick) else {
            return (text, Stop::End);
        };
        assert!(m.accept(&tokens[id as usize]).unwrap());
        text.extend_from_slice(&tokens[id as usize]);
        n += 1;
    }
}

/// O JSON do esquema `Resumo` do leitor.
const JSON: &str = r#"
root ::= "{\"texto\":" string ",\"pontos\":[" (string ("," string){0,2})? "],\"n\":" numero "}"
string ::= "\"" car{0,6} "\""
car ::= [^"\\\x00-\x1F] | "\\" (["\\/bfnrt] | "u" "00" [2-7] [0-9a-f])
numero ::= "-"? ("0" | [1-9] [0-9]{0,4}) ("." [0-9]{1,3})?
"#;

/// Um recorte da sintaxe do OPS (`docs/spec/ops.md`).
const OPS: &str = r#"
root ::= "plan " string " {\n" (stmt "\n"){0,4} "}"
stmt ::= "let " var " = " (call | value) | call | "if " var " == " value bloco | "for " var " in " var bloco
bloco ::= " {\n" (call "\n"){0,2} "}"
call ::= ("mail.list" | "files.trash" | "status.get" | "ask_user") "(" (arg (", " arg){0,2})? ")"
arg ::= (("folder" | "path" | "question") ": ")? value
value ::= string | numero | "true" | "false" | var | "[" (numero (", " numero){0,3})? "]"
var ::= "v_" [a-z0-9_]{0,6}
numero ::= "-"? ("0" | [1-9] [0-9]{0,4}) ("." [0-9]{1,3})?
string ::= "\"" car{0,8} "\""
car ::= [^"\\\x00-\x1F\x7F-\x9F\u061C\u200E\u200F\u2028-\u202E\u2066-\u2069\uFEFF] | "\\" ["\\nt]
"#;

fn is_json(t: &[u8]) -> bool {
    ojson::Parser::new(t).is_ok_and(|mut p| p.skip_value().is_ok() && p.finish().is_ok())
}

/// O parser de um formato.
type Parses = fn(&[u8]) -> bool;

/// Texto livre com tamanho máximo.
const TEXT: &str = r"root ::= [^\x00]{1,20}";

#[test]
fn dez_mil_geracoes_aceitas_pelo_parser() {
    let tokens = synthetic();
    let vocabulary = vocabulary(&tokens);
    let mut seed = Seed(0x0826);
    let formats: [(&str, usize, Parses); 3] = [
        (JSON, 4000, is_json),
        (OPS, 4000, |t| ops::parse(t).is_ok()),
        (TEXT, 2000, |t| {
            core::str::from_utf8(t)
                .is_ok_and(|s| (1..=20).contains(&s.chars().count()) && !s.contains('\0'))
        }),
    ];
    for (grammar, runs, parser) in formats {
        let g = parse(grammar);
        for run in 0..runs {
            let (text, stop) = generate(&g, &tokens, &vocabulary, 1000, &mut seed);
            let shown = String::from_utf8_lossy(&text);
            assert_eq!(stop, Stop::End, "{run}: {shown}");
            assert!(parser(&text), "{run}: o parser recusou {shown:?}");
        }
    }
}

#[test]
fn limite_estourado_da_incompleto() {
    let tokens = synthetic();
    let vocabulary = vocabulary(&tokens);
    let mut seed = Seed(1);
    let g = parse(JSON);
    for limit in [0, 1, 5] {
        let (text, stop) = generate(&g, &tokens, &vocabulary, limit, &mut seed);
        assert_eq!(stop, Stop::Incomplete);
        assert!(!is_json(&text));
    }
    // Frase já fechada no limite não é incompleta.
    let g = parse(r#"root ::= "a"*"#);
    let mut m = Matcher::new(&g).unwrap();
    assert_eq!(m.stop(0, 0), Some(Stop::Limit));
    assert!(m.accept(b"a").unwrap());
    assert_eq!(m.stop(1, 2), None);
    assert_eq!(m.stop(2, 2), Some(Stop::Limit));
}

#[test]
fn token_recusado_nao_muda_nada() {
    let g = parse(r#"root ::= "abc""#);
    let mut m = Matcher::new(&g).unwrap();
    assert!(!m.accept(b"abd").unwrap());
    assert!(m.accept(b"").unwrap());
    assert!(m.accept(b"abc").unwrap());
    assert_eq!(m.stop(1, 9), Some(Stop::End));
}

#[test]
fn mascara_vazia_de_vocabulario() {
    let v = Vocabulary::new([(7, &b""[..])]);
    let g = parse(r#"root ::= "a""#);
    let mut mask = Mask::default();
    Matcher::new(&g).unwrap().mask(&v, &mut mask).unwrap();
    assert_eq!(mask.iter().count(), 0);
    assert!(!mask.allows(7) && !mask.allows(1_000_000));
}

/// Vocabulário real recortado do Granite, lido pelo `otoken`.
fn granite() -> Vec<(u32, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../otoken/testdata");
    let text = fs::read_to_string(dir.join("vocab.txt")).unwrap();
    let (mut tokens, mut types, mut merges) = (Vec::new(), Vec::new(), Vec::new());
    for line in text.lines() {
        let mut p = line.splitn(4, '\t');
        match p.next().unwrap() {
            "N" => {
                let n: usize = p.next().unwrap().parse().unwrap();
                tokens = vec![""; n];
                types = vec![5; n];
            }
            "T" => {
                let id: usize = p.next().unwrap().parse().unwrap();
                types[id] = p.next().unwrap().parse().unwrap();
                tokens[id] = p.next().unwrap();
            }
            _ => merges.push(p.next().unwrap()),
        }
    }
    let t = otoken::Tokenizer::new(&otoken::Vocab {
        model: "gpt2",
        pre: "dbrx",
        tokens: &tokens,
        token_types: &types,
        merges: &merges,
    })
    .unwrap();
    (0..u32::try_from(t.len()).unwrap())
        .filter_map(|id| Some((id, t.token_bytes(id)?.to_vec())))
        .collect()
}

#[test]
fn mascara_igual_a_forca_bruta() {
    let tokens = granite();
    let vocabulary = Vocabulary::new(tokens.iter().map(|(id, b)| (*id, b.as_slice())));
    // Nasceu do tamanho certo: crescendo, a carga do modelo não cabe na cota
    // do `oie` (T-888).
    assert_eq!(vocabulary.nodes.capacity(), vocabulary.nodes.len());
    let mut mask = Mask::default();
    for (grammar, prefix) in [
        (JSON, ""),
        (JSON, "{\"texto\":\"a"),
        (OPS, "plan \"x\" {\n"),
        (OPS, "plan \"x\" {\nlet v_a = "),
        (TEXT, "olá "),
    ] {
        let g = parse(grammar);
        let mut m = Matcher::new(&g).unwrap();
        assert!(m.accept(prefix.as_bytes()).unwrap());
        m.mask(&vocabulary, &mut mask).unwrap();
        for (id, bytes) in &tokens {
            let mut other = Matcher::new(&g).unwrap();
            assert!(other.accept(prefix.as_bytes()).unwrap());
            let alive = !bytes.is_empty() && other.accept(bytes).unwrap();
            assert_eq!(mask.allows(*id), alive, "{prefix:?} + {bytes:?}");
        }
    }
}
