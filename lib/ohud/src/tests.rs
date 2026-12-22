//! Testes do validador: os exemplos de `testdata/`, limites e entrada
//! quebrada de propósito.

use super::*;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(name)
}

fn files(name: &str) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<_> = fs::read_dir(dir(name))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                fs::read(&p).unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

fn load(name: &str) -> Spec {
    let bytes = fs::read(dir("validas").join(format!("{name}.json"))).unwrap();
    validate(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

/// Uma spec com os painéis dados (JSON já escrito).
fn doc(panels: &str) -> String {
    format!(r#"{{"hud":1,"id":"d","titulo":"t","layout":"coluna","paineis":[{panels}]}}"#)
}

fn err(json: &str) -> Error {
    validate(json.as_bytes()).unwrap_err()
}

#[test]
fn exemplos_validos() {
    let all = files("validas");
    assert!(all.len() >= 14, "faltam exemplos válidos");
    for (name, bytes) in all {
        validate(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    }
}

#[test]
fn exemplos_malformados_dao_o_erro_esperado() {
    let table = fs::read_to_string(dir("malformadas").join("ERROS.txt")).unwrap();
    let mut expected: Vec<(&str, &str)> = table
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| l.split_once(" = ").unwrap())
        .collect();
    expected.sort_unstable();
    let all = files("malformadas");
    assert!(all.len() >= 50, "faltam exemplos malformados");
    assert_eq!(
        all.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        expected.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
        "ERROS.txt tem de listar exatamente os arquivos"
    );
    for ((name, bytes), (_, want)) in all.iter().zip(&expected) {
        let got = format!("{:?}", validate(bytes).expect_err(name));
        let ok = if want.ends_with('(') {
            got.starts_with(want)
        } else {
            got == *want
        };
        assert!(ok, "{name}: esperado {want}, veio {got}");
    }
}

#[test]
fn estrutura_da_spec_completa() {
    let s = load("minima");
    assert_eq!((s.id.as_str(), s.layout), ("demo", Layout::Column));
    assert_eq!(s.panels.len(), 1);

    let s = load("formulario");
    let p = s.panel("agendar").unwrap();
    assert_eq!(p.title.as_deref(), Some("Agendar"));
    let Body::Form { fields, submit } = &p.body else {
        panic!()
    };
    assert_eq!(submit, "Agendar");
    assert_eq!(fields.len(), 5);
    assert_eq!(fields[0].kind, FieldKind::Text { max: 120 });
    assert!(fields[0].required && !fields[1].required);
    assert_eq!(
        fields[1].kind,
        FieldKind::Number {
            min: Some(Number::int(5)),
            max: Some(Number::int(240))
        }
    );
    assert_eq!(fields[4].kind, FieldKind::Date);
}

#[test]
fn tokens_citados_sem_repeticao() {
    let s = load("tabela");
    assert_eq!(s.sources(), ["tab_servicos"]);
    let s = load("progresso");
    assert_eq!(s.sources(), ["anel_rede"]);
    // O mesmo token em dois painéis conta uma vez.
    let two =
        doc(r#"{"tipo":"file-grid","fonte":"d"},{"tipo":"image","fonte":"d","descricao":"x"}"#);
    assert_eq!(validate(two.as_bytes()).unwrap().sources(), ["d"]);
}

#[test]
fn tabela_e_grafico_inline() {
    let s = load("tabela");
    let Body::Table(Data::Inline(t)) = &s.panels[0].body else {
        panic!()
    };
    assert_eq!(t.columns.len(), 3);
    assert_eq!(
        t.rows[0][1],
        Cell::Number(Number {
            mantissa: 125,
            scale: 1
        })
    );
    assert_eq!(t.rows[1][2], Cell::Empty);
    assert!(matches!(s.panels[1].body, Body::Table(Data::Token(_))));

    let s = load("grafico");
    let Body::Chart {
        kind,
        data: Data::Inline(d),
    } = &s.panels[0].body
    else {
        panic!()
    };
    assert_eq!(
        (*kind, d.series.len(), d.labels.len()),
        (ChartKind::Line, 2, 3)
    );
}

#[test]
fn escapes_viram_caracteres() {
    let s = load("escapes");
    let Body::Text { text, .. } = &s.panels[0].body else {
        panic!()
    };
    assert_eq!(text, "açaí 😀 \\ \" / \n");
}

#[test]
fn chave_em_qualquer_ordem() {
    let s = load("ordem-livre");
    assert_eq!((s.id.as_str(), s.layout), ("ordem.1", Layout::Grid));
}

#[test]
fn padroes() {
    let s = validate(doc(r#"{"tipo":"text","texto":"x"}"#).as_bytes()).unwrap();
    let Body::Text {
        level, emphasis, ..
    } = &s.panels[0].body
    else {
        panic!()
    };
    assert_eq!((*level, *emphasis), (TextLevel::Body, Emphasis::Normal));
}

#[test]
fn limite_de_paineis() {
    let panel = r#"{"tipo":"text","texto":"x"}"#;
    let ok = vec![panel; MAX_PANELS].join(",");
    assert!(validate(doc(&ok).as_bytes()).is_ok());
    let many = vec![panel; MAX_PANELS + 1].join(",");
    assert_eq!(err(&doc(&many)), Error::Limit("paineis"));
}

#[test]
fn limite_de_texto_em_bytes_decodificados() {
    let ok = "a".repeat(MAX_TEXT);
    assert!(validate(doc(&format!(r#"{{"tipo":"text","texto":"{ok}"}}"#)).as_bytes()).is_ok());
    // `ç` ocupa 2 bytes: 2049 deles passam de 4 KiB.
    let big = "ç".repeat(MAX_TEXT / 2 + 1);
    assert_eq!(
        err(&doc(&format!(r#"{{"tipo":"text","texto":"{big}"}}"#))),
        Error::Limit("texto")
    );
    // O mesmo texto escrito com escapes tem o mesmo tamanho.
    let esc = "\\u00e7".repeat(MAX_TEXT / 2 + 1);
    assert_eq!(
        err(&doc(&format!(r#"{{"tipo":"text","texto":"{esc}"}}"#))),
        Error::Limit("texto")
    );
}

#[test]
fn limite_do_markdown() {
    let ok = "a".repeat(MAX_MARKDOWN);
    assert!(validate(doc(&format!(r#"{{"tipo":"markdown","texto":"{ok}"}}"#)).as_bytes()).is_ok());
    let big = "a".repeat(MAX_MARKDOWN + 1);
    assert_eq!(
        err(&doc(&format!(r#"{{"tipo":"markdown","texto":"{big}"}}"#))),
        Error::Limit("texto")
    );
}

#[test]
fn limites_da_tabela() {
    let cols = |n: usize| {
        (0..n)
            .map(|i| format!("\"c{i}\""))
            .collect::<Vec<_>>()
            .join(",")
    };
    let t = |c: usize, rows: usize| {
        let row = format!("[{}]", vec!["0"; c].join(","));
        doc(&format!(
            r#"{{"tipo":"table","colunas":[{}],"linhas":[{}]}}"#,
            cols(c),
            vec![row; rows].join(",")
        ))
    };
    assert!(validate(t(MAX_COLUMNS, 1).as_bytes()).is_ok());
    assert_eq!(err(&t(MAX_COLUMNS + 1, 1)), Error::Limit("colunas"));
    assert!(validate(t(1, MAX_ROWS).as_bytes()).is_ok());
    assert_eq!(err(&t(1, MAX_ROWS + 1)), Error::Limit("linhas"));
    // Uma linha com células demais é recusada antes de ser guardada.
    let wide = doc(&format!(
        r#"{{"tipo":"table","colunas":["a"],"linhas":[[{}]]}}"#,
        vec!["0"; MAX_COLUMNS + 1].join(",")
    ));
    assert_eq!(err(&wide), Error::Limit("colunas"));
}

#[test]
fn limites_do_grafico() {
    let chart = |series: usize, points: usize| {
        let s = format!(
            r#"{{"nome":"s","pontos":[{}]}}"#,
            vec!["1"; points].join(",")
        );
        doc(&format!(
            r#"{{"tipo":"chart","grafico":"linha","series":[{}]}}"#,
            vec![s; series].join(",")
        ))
    };
    assert!(validate(chart(MAX_SERIES, 1).as_bytes()).is_ok());
    assert_eq!(err(&chart(MAX_SERIES + 1, 1)), Error::Limit("series"));
    assert!(validate(chart(1, MAX_POINTS).as_bytes()).is_ok());
    assert_eq!(err(&chart(1, MAX_POINTS + 1)), Error::Limit("pontos"));
}

#[test]
fn limite_de_fontes() {
    let imgs = |n: usize| {
        doc(&(0..n)
            .map(|i| format!(r#"{{"tipo":"file-grid","fonte":"t{i}"}}"#))
            .collect::<Vec<_>>()
            .join(","))
    };
    assert_eq!(
        validate(imgs(MAX_SOURCES).as_bytes())
            .unwrap()
            .sources()
            .len(),
        16
    );
    assert_eq!(err(&imgs(MAX_SOURCES + 1)), Error::Limit("fontes"));
}

#[test]
fn limite_do_documento_e_da_profundidade() {
    let big = format!(
        r#"{{"hud":1,"id":"d","titulo":"{}","layout":"coluna","paineis":[]}}"#,
        "a".repeat(ojson::MAX_LEN)
    );
    assert_eq!(
        err(&big),
        Error::Json(ojson::Error {
            kind: ojson::Kind::TooLarge,
            pos: ojson::MAX_LEN
        })
    );
    // O campo fundo vem antes do `tipo`: quem o pula na leitura prévia já esbarra no limite.
    let deep = doc(&format!(
        r#"{{"x":{}1{},"tipo":"text","texto":"x"}}"#,
        "[".repeat(8),
        "]".repeat(8)
    ));
    assert!(matches!(err(&deep), Error::Json(e) if e.kind == ojson::Kind::TooDeep));
}

#[test]
fn id_e_nomes() {
    for ok in ["a", "A.b_c-9", &"x".repeat(MAX_ID)] {
        let j = doc(&format!(r#"{{"tipo":"text","texto":"x","id":"{ok}"}}"#));
        assert!(validate(j.as_bytes()).is_ok(), "{ok}");
    }
    for bad in ["", "a/b", "ç", &"x".repeat(MAX_ID + 1)] {
        let j = doc(&format!(r#"{{"tipo":"text","texto":"x","id":"{bad}"}}"#));
        assert!(validate(j.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn nenhum_prefixo_nem_byte_alterado_entra_em_panico() {
    for (name, bytes) in files("validas") {
        for n in 0..bytes.len() {
            let _ = validate(&bytes[..n]);
        }
        // Cada byte trocado por alguns valores que mexem na gramática.
        for i in (0..bytes.len()).step_by(3) {
            for b in [b'"', b'{', b']', b',', b':', 0, b'\\', 0xff] {
                let mut m = bytes.clone();
                m[i] = b;
                let _ = validate(&m);
            }
        }
        assert!(validate(&bytes).is_ok(), "{name}");
    }
}

#[test]
fn texto_de_erro_nao_vaza_o_documento() {
    // `Error` só tem nomes de campo fixos: nada do que o modelo escreveu.
    let secret = "SEGREDO-123";
    let e = err(&doc(&format!(
        r#"{{"tipo":"text","texto":"{secret}\u0007"}}"#
    )));
    let mut s = String::new();
    write!(s, "{e:?}").unwrap();
    assert!(!s.contains(secret));
}
