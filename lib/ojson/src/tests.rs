//! Testes do leitor: entradas válidas, recusas e limites.

use super::*;
use std::fmt::Write;

/// Lê o documento inteiro e devolve os tokens em forma de texto curto.
fn dump(src: &str) -> Result<String, Error> {
    let mut p = Parser::new(src.as_bytes())?;
    let mut out = String::new();
    while let Some(t) = p.next_token()? {
        match t {
            Token::StartObject => out.push('{'),
            Token::EndObject => out.push('}'),
            Token::StartArray => out.push('['),
            Token::EndArray => out.push(']'),
            Token::Key(s) => {
                let _ = write!(out, "k:{} ", s.chars().collect::<String>());
            }
            Token::Str(s) => {
                let _ = write!(out, "s:{} ", s.chars().collect::<String>());
            }
            Token::Num(n) => {
                let _ = write!(out, "n:{}e-{} ", n.mantissa, n.scale);
            }
            Token::Bool(b) => {
                let _ = write!(out, "b:{b} ");
            }
            Token::Null => out.push_str("null "),
        }
    }
    Ok(out)
}

fn kind(src: &str) -> Kind {
    dump(src).expect_err(src).kind
}

fn num(src: &str) -> Result<Number, Error> {
    let mut p = Parser::new(src.as_bytes())?;
    match p.next_token()? {
        Some(Token::Num(n)) => {
            p.finish()?;
            Ok(n)
        }
        _ => panic!("não é número: {src}"),
    }
}

#[test]
fn documento_simples() {
    assert_eq!(
        dump(r#" {"a": [1, -2.50, true, null, "x"], "b": {}} "#).unwrap(),
        "{k:a [n:1e-0 n:-25e-1 b:true null s:x ]k:b {}}"
    );
}

#[test]
fn valor_solto_no_topo() {
    assert_eq!(dump("7").unwrap(), "n:7e-0 ");
    assert_eq!(dump("[]").unwrap(), "[]");
}

#[test]
fn recusa_gramatica() {
    for bad in [
        "",
        "{",
        "[1,]",
        "[,1]",
        "{\"a\":1,}",
        "{\"a\" 1}",
        "{1:2}",
        "[1 2]",
        "{\"a\":}",
        "[1}",
        "{\"a\":1]",
        "tru",
        "nul",
        "'a'",
        "[1] x",
        "{} {}",
        "\u{feff}{}",
        "// c\n{}",
    ] {
        assert!(dump(bad).is_err(), "devia recusar {bad:?}");
    }
    assert_eq!(kind("[1] x"), Kind::Trailing);
    assert_eq!(kind("[1"), Kind::Eof);
}

#[test]
fn numeros_validos() {
    assert_eq!(num("0").unwrap(), Number::int(0));
    assert_eq!(num("-0").unwrap(), Number::int(0));
    assert_eq!(num("9223372036854775807").unwrap(), Number::int(i64::MAX));
    assert_eq!(num("-9223372036854775808").unwrap(), Number::int(i64::MIN));
    assert_eq!(num("1.5").unwrap(), num("1.50").unwrap());
    assert_eq!(
        num("1.5").unwrap(),
        Number {
            mantissa: 15,
            scale: 1
        }
    );
    assert_eq!(num("1e3").unwrap(), Number::int(1000));
    assert_eq!(
        num("12E-2").unwrap(),
        Number {
            mantissa: 12,
            scale: 2
        }
    );
    assert_eq!(num("-0.000000000000000001").unwrap().scale, 18);
    assert_eq!(
        num("123456789012345678.0").unwrap(),
        Number::int(123_456_789_012_345_678)
    );
    assert_eq!(num("1e18").unwrap(), Number::int(1_000_000_000_000_000_000));
    assert_eq!(num("2.50").unwrap().to_i64(), None);
    assert_eq!(num("3.0").unwrap().to_i64(), Some(3));
}

#[test]
fn numeros_recusados() {
    for bad in [
        "01",
        "-",
        "+1",
        "1.",
        ".5",
        "1e",
        "1e+",
        "0x10",
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551616",
        "1.2345678901234567891",
        "0.0000000000000000001",
        "1e19",
        "1e-19",
        "1e007",
        "1e9223372036854775808",
        "10e18",
        "NaN",
        "Infinity",
    ] {
        assert!(num(bad).is_err(), "devia recusar {bad}");
    }
}

#[test]
fn ordem_dos_numeros() {
    let n = |s| num(s).unwrap();
    assert!(n("1.5") < n("2"));
    assert!(n("-2") < n("-1.5"));
    assert!(n("0.1") > n("0.09"));
    assert!(n("9223372036854775807") > n("9223372036854775806"));
    assert_eq!(n("1.0").cmp(&n("1")), Ordering::Equal);
    assert!(n("-9223372036854775808") < n("0.000000000000000001"));
}

#[test]
fn textos_e_escapes() {
    assert_eq!(
        dump(r#""a\"b\\c\/d\n\t\u0041""#).unwrap(),
        "s:a\"b\\c/d\n\tA "
    );
    assert_eq!(dump(r#""\ud83d\ude00""#).unwrap(), "s:😀 ");
    assert_eq!(dump(r#""açaí 日本""#).unwrap(), "s:açaí 日本 ");
    for bad in [
        r#""\x""#,
        r#""\u12""#,
        r#""\u12G4""#,
        r#""\ud83d""#,
        r#""\ud83dx""#,
        r#""\ude00""#,
        r#""\ud83d\u0041""#,
        "\"a\nb\"",
        "\"a\u{1}b\"",
        r#""abc"#,
    ] {
        assert!(dump(bad).is_err(), "devia recusar {bad:?}");
    }
}

#[test]
fn utf8_invalido() {
    let e = Parser::new(b"[\"\xff\"]").unwrap_err();
    assert_eq!(
        e,
        Error {
            kind: Kind::Utf8,
            pos: 2
        }
    );
}

#[test]
fn comparacao_e_tamanho_de_texto() {
    let mut p = Parser::new(br#"{"a\u0062c":"\u00e7"}"#).unwrap();
    p.next_token().unwrap();
    let Some(Token::Key(k)) = p.next_token().unwrap() else {
        panic!()
    };
    assert!(k.eq_str("abc") && !k.eq_str("ab") && !k.eq_str("abcd"));
    let Some(Token::Str(v)) = p.next_token().unwrap() else {
        panic!()
    };
    assert_eq!((v.decoded_len(), v.raw().len()), (2, 6));
}

#[test]
fn profundidade() {
    let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
    assert!(dump(&ok).is_ok());
    let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
    assert_eq!(kind(&deep), Kind::TooDeep);
    // Mistura de objetos e vetores no limite.
    let mix = r#"{"a":[{"b":[{"c":[{"d":[1]}]}]}]}"#;
    assert!(dump(mix).is_ok());
    let mix = r#"{"a":[{"b":[{"c":[{"d":[[1]]}]}]}]}"#;
    assert_eq!(kind(mix), Kind::TooDeep);
    assert_eq!(kind(&"[".repeat(100_000)), Kind::TooLarge);
}

#[test]
fn tamanho_maximo() {
    let mut s = String::from("[\"");
    s.push_str(&"a".repeat(MAX_LEN - 4));
    s.push_str("\"]");
    assert_eq!(s.len(), MAX_LEN);
    assert!(dump(&s).is_ok());
    s.insert(3, 'a');
    assert_eq!(kind(&s), Kind::TooLarge);
}

#[test]
fn pular_valores() {
    let mut p = Parser::new(br#"{"a":{"x":[1,{"y":2}]},"b":3}"#).unwrap();
    p.next_token().unwrap();
    assert!(matches!(p.next_token().unwrap(), Some(Token::Key(_))));
    p.skip_value().unwrap();
    assert!(matches!(p.next_token().unwrap(), Some(Token::Key(k)) if k.eq_str("b")));
    p.skip_value().unwrap();
    assert!(matches!(p.next_token().unwrap(), Some(Token::EndObject)));
    p.finish().unwrap();
}

#[test]
fn pular_valor_truncado() {
    let mut p = Parser::new(br#"{"a":[1,2"#).unwrap();
    p.next_token().unwrap();
    p.next_token().unwrap();
    assert_eq!(p.skip_value().unwrap_err().kind, Kind::Eof);
}

#[test]
fn nenhuma_entrada_curta_entra_em_panico() {
    // Todos os prefixos e todos os bytes soltos de um documento variado.
    let doc = r#" {"a":[1,-2.5e-3,"x\u00e7\ud83d\ude00",true,false,null],"b":{"c":[]}} "#;
    for n in 0..=doc.len() {
        if let Some(s) = doc.get(..n) {
            let _ = dump(s);
        }
    }
    for b in 0..=255u8 {
        let _ = Parser::new(&[b]).map(|mut p| p.next_token());
    }
}
