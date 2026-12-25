use std::format;
use std::string::{String, ToString};
use std::vec::Vec;

use super::*;

const SPEC: &str = include_str!("../../../docs/spec/ops.md");

const TEXT: Type = Type::Text;
const MAIL: Record = Record {
    name: "Mail",
    fields: &[("assunto", TEXT)],
};
pub(crate) const FILE: Record = Record {
    name: "Arquivo",
    fields: &[
        ("nome", TEXT),
        ("caminho", TEXT),
        ("modificado", Type::Date),
    ],
};
const STATUS: Record = Record {
    name: "Status",
    fields: &[("bateria", Type::Number)],
};

/// Catálogo de exemplo; o de verdade é gerado pelo `oidlc` (T-832).
pub(crate) const CATALOG: &[Tool] = &[
    Tool {
        name: "mail.list",
        params: &[
            ("folder", Param::Value(TEXT)),
            ("since", Param::Value(Type::Date)),
        ],
        ret: Ret::Value(Type::List(&Type::Record(&MAIL))),
        origin: Origin::Fixed(Labels::EXTERNAL),
        effect: false,
    },
    Tool {
        name: "reader.summarize",
        params: &[("source", Param::Any), ("schema", Param::Schema)],
        ret: Ret::Schema,
        origin: Origin::Fixed(Labels::AI),
        effect: false,
    },
    Tool {
        name: "files.list",
        params: &[("folder", Param::Value(TEXT))],
        ret: Ret::Value(Type::List(&Type::Record(&FILE))),
        origin: Origin::Stored,
        effect: false,
    },
    Tool {
        name: "files.read",
        params: &[("path", Param::Value(TEXT))],
        ret: Ret::Value(TEXT),
        origin: Origin::Stored,
        effect: false,
    },
    Tool {
        name: "files.trash",
        params: &[("path", Param::Value(TEXT))],
        ret: Ret::Nothing,
        origin: Origin::Fixed(Labels::SYSTEM),
        effect: true,
    },
    Tool {
        name: "status.get",
        params: &[],
        ret: Ret::Value(Type::Record(&STATUS)),
        origin: Origin::Fixed(Labels::SYSTEM),
        effect: false,
    },
    Tool {
        name: "calc.eval",
        params: &[("expression", Param::Value(TEXT))],
        ret: Ret::Value(TEXT),
        origin: Origin::Fixed(Labels::NONE),
        effect: false,
    },
    Tool {
        name: "web.fetch",
        params: &[("url", Param::Value(TEXT))],
        ret: Ret::Value(TEXT),
        origin: Origin::Fixed(Labels::EXTERNAL),
        effect: true,
    },
];

/// Os blocos da especificação com esta cerca: o resto da linha e o corpo.
fn blocks(fence: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let mut lines = SPEC.lines();
    while let Some(line) = lines.next() {
        let Some(info) = line.strip_prefix("```") else {
            continue;
        };
        let body: Vec<&str> = lines.by_ref().take_while(|l| *l != "```").collect();
        let (lang, rest) = info.split_once(' ').unwrap_or((info, ""));
        if lang == fence {
            out.push((rest, body.join("\n")));
        }
    }
    out
}

fn kind(src: &str) -> ErrorKind {
    load(src.as_bytes(), CATALOG).expect_err(src).kind
}

/// `plan "t" { body }`.
pub(crate) fn plan(body: &str) -> String {
    format!("plan \"t\" {{ {body} }}")
}

#[test]
fn spec_examples_are_accepted() {
    let all = blocks("ops");
    assert!(all.len() >= 4);
    for (_, src) in all {
        if let Err(e) = load(src.as_bytes(), CATALOG) {
            panic!("{e}\n{src}");
        }
    }
}

#[test]
fn spec_bad_examples_are_refused() {
    let all = blocks("ops-erro");
    assert!(all.len() >= 15);
    for (want, src) in all {
        let got = format!("{:?}", kind(&src));
        assert!(got.starts_with(want), "esperava {want}, veio {got}\n{src}");
    }
}

#[test]
fn statement_limit() {
    let ok = "status.get() ".repeat(MAX_STATEMENTS);
    assert!(load(plan(&ok).as_bytes(), CATALOG).is_ok());
    let over = "status.get() ".repeat(MAX_STATEMENTS + 1);
    assert_eq!(kind(&plan(&over)), ErrorKind::TooManyStatements);
    let chain = "else if true { } ".repeat(MAX_STATEMENTS);
    assert_eq!(
        kind(&plan(&format!("if true {{ }} {chain}"))),
        ErrorKind::TooManyStatements
    );
}

#[test]
fn nesting_limit() {
    let nest = |n| format!("{}{}", "if true { ".repeat(n), "}".repeat(n));
    assert!(load(plan(&nest(MAX_NESTING)).as_bytes(), CATALOG).is_ok());
    assert_eq!(kind(&plan(&nest(MAX_NESTING + 1))), ErrorKind::TooDeep);
}

#[test]
fn size_and_list_limits() {
    let mut src = plan("");
    src.push_str(&" ".repeat(MAX_PLAN_LEN - src.len()));
    assert!(load(src.as_bytes(), CATALOG).is_ok());
    src.push(' ');
    assert_eq!(kind(&src), ErrorKind::TooLarge);

    let list = |n| plan(&format!("let x = [{}]", ["1"].repeat(n).join(",")));
    assert!(load(list(MAX_LIST).as_bytes(), CATALOG).is_ok());
    assert_eq!(kind(&list(MAX_LIST + 1)), ErrorKind::ListTooLong);
}

/// Nenhuma forma de aninhar expressão estoura a pilha.
#[test]
fn expression_limit() {
    let n = 1000;
    for value in [
        format!("{}true", "(".repeat(n)),
        format!("{}true", "not ".repeat(n)),
        format!("{}1", "[".repeat(n)),
        format!("x{}", ".a".repeat(n)),
        format!("x{}", ".len()".repeat(n)),
        format!("x{}", "[0]".repeat(n)),
        format!("{}1", "f(".repeat(n)),
        format!("{}1", "x[".repeat(n)),
    ] {
        assert_eq!(
            kind(&plan(&format!("let y = {value}"))),
            ErrorKind::ExprTooDeep
        );
    }
    // Uma cadeia longa de `or` é larga, não alta.
    let wide = format!("let y = true{}", " or true".repeat(500));
    assert!(load(plan(&wide).as_bytes(), CATALOG).is_ok());
}

/// O plano mais fundo que o leitor aceita cabe numa pilha de 64 KiB (com o
/// `opt-level = 2` do perfil da crate, o mesmo da imagem).
#[test]
fn deepest_plan_fits_in_a_small_stack() {
    let deep = format!(
        "let y = {}true{}",
        "(".repeat(MAX_EXPR_DEPTH - 1),
        ")".repeat(MAX_EXPR_DEPTH - 1)
    );
    let calls = format!(
        "let y = {}1{}",
        "f(".repeat(MAX_EXPR_DEPTH - 1),
        ")".repeat(MAX_EXPR_DEPTH - 1)
    );
    let blocks = format!(
        "{}{deep}{}",
        "if true { ".repeat(MAX_NESTING),
        "}".repeat(MAX_NESTING)
    );
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(move || {
            assert!(load(plan(&blocks).as_bytes(), CATALOG).is_ok());
            assert_eq!(kind(&plan(&calls)), ErrorKind::UnknownTool("f".to_string()));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn hostile_characters_and_bytes() {
    for c in [
        '\u{0}', '\u{1b}', '\u{202e}', '\u{2066}', '\u{feff}', '\u{2028}',
    ] {
        assert_eq!(
            kind(&format!("plan \"a{c}\" {{}}")),
            ErrorKind::ForbiddenChar
        );
        assert_eq!(
            kind(&format!("plan \"a\" {{}} // {c}")),
            ErrorKind::ForbiddenChar
        );
    }
    assert_eq!(load(&[0xff], CATALOG).unwrap_err().kind, ErrorKind::Utf8);
    for src in ["", "plan", "plan \"a", "plan \"a\" {", "plan \"\\x\" {}"] {
        assert!(load(src.as_bytes(), CATALOG).is_err(), "{src}");
    }
}

#[test]
fn numbers_and_texts() {
    let p = parse(plan("let a = -1.50 let b = \"q\\\"\\n\"").as_bytes()).unwrap();
    let value = |i: usize| match &p.body[i].kind {
        StmtKind::Let { value, .. } => &value.kind,
        other => panic!("{other:?}"),
    };
    assert!(matches!(value(0), ExprKind::Number(n) if (n.mantissa, n.scale) == (-15, 1)));
    assert!(matches!(value(1), ExprKind::Text(t) if t == "q\"\n"));
    assert_eq!(
        kind(&plan("let a = 1234567890123456789012")),
        ErrorKind::Number
    );
    assert_eq!(kind(&plan("let a = 007")), ErrorKind::Number);
    assert!(load(plan("let a = 999999999999999999").as_bytes(), CATALOG).is_ok());
    assert_eq!(
        kind(&plan("let a = 1000000000000000000")),
        ErrorKind::Number
    );
    assert_eq!(kind(&plan("let a = [1][-1]")), ErrorKind::Number);
    assert_eq!(kind(&plan("let a = [1][0.5]")), ErrorKind::Number);
}

#[test]
fn carriage_return_only_before_newline() {
    assert!(load(b"plan \"t\" {\r\n status.get()\r\n}", CATALOG).is_ok());
    let hidden = plan("files.trash(\"x\") //\rstatus.get()\n");
    assert_eq!(kind(&hidden), ErrorKind::ForbiddenChar);
}

#[test]
fn unknown_method_on_a_variable() {
    for body in ["let n = a.size()", "a.size()", "if a.size() > 0 { }"] {
        let src = plan(&format!("let a = [1] {body}"));
        assert_eq!(kind(&src), ErrorKind::UnknownMethod("size".to_string()));
    }
}

#[test]
fn list_mismatch_names_the_item_type() {
    let e = load(plan("files.trash([1])").as_bytes(), CATALOG).unwrap_err();
    assert!(
        e.to_string()
            .ends_with("esperava texto, veio lista<numero>"),
        "{e}"
    );
    let e = load(plan("let a = [1] == [1]").as_bytes(), CATALOG).unwrap_err();
    assert!(e.to_string().ends_with("veio lista<numero>"), "{e}");
}

#[test]
fn argument_binding() {
    let bad = |body: &str| matches!(kind(&plan(body)), ErrorKind::Argument(_));
    assert!(bad("files.trash(\"a\", \"b\")"));
    assert!(bad("files.trash(\"a\", path: \"b\")"));
    assert!(bad("files.trash(caminho: \"a\")"));
    assert!(bad("mail.list(folder: \"a\", today())"));
    assert!(bad("let r = reader.extract(\"x\", schema: \"Resumo\")"));
    assert!(bad("let r = reader.extract(\"x\", schema: Resposta)"));
    assert!(bad(
        "let r = reader.extract(\"x\", schema: Resumo, question: \"?\")"
    ));
}

#[test]
fn error_message_has_position() {
    let e = load(b"plan \"t\" {\n  nada.aqui()\n}", CATALOG).unwrap_err();
    assert_eq!(
        e.to_string(),
        "linha 2, coluna 3: ferramenta desconhecida: nada.aqui"
    );
}

/// Toda truncagem e toda troca de um byte dos exemplos termina sem pânico.
#[test]
fn mutated_examples_never_panic() {
    for (_, src) in blocks("ops") {
        let src = src.into_bytes();
        for i in 0..src.len() {
            let _ = load(&src[..i], CATALOG);
            for b in *b"\"(){}[]=.-,:x0 " {
                let mut m = src.clone();
                m[i] = b;
                let _ = load(&m, CATALOG);
            }
        }
    }
}

#[test]
fn dates_are_days_since_1970() {
    for (text, days) in [
        ("1970-01-01", Some(0)),
        ("1969-12-31", Some(-1)),
        ("2000-02-29", Some(11_016)),
        ("2026-12-25", Some(20_812)),
        ("0001-01-01", Some(-719_162)),
        ("0000-03-01", Some(-719_468)),
        ("0000-01-01", Some(-719_528)),
        ("2026-02-29", None),
        ("2026-13-01", None),
        ("2026-00-10", None),
        ("2026-1-010", None),
    ] {
        assert_eq!(check::parse_date(text), days, "{text}");
    }
}
