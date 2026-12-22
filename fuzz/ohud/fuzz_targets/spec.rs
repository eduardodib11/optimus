#![no_main]

//! HUD Spec arbitrária: o validador não pode entrar em pânico, e tudo o que
//! ele aceita respeita os limites do esquema. A semente é `seeds/spec/`,
//! cópia de `lib/ohud/testdata`; o noturno a copia para `corpus/spec/`
//! antes de rodar.

use libfuzzer_sys::fuzz_target;
use ohud::{Body, Data, FieldKind, Spec};

fn check(s: &Spec) {
    assert!(!s.panels.is_empty() && s.panels.len() <= ohud::MAX_PANELS);
    assert!(s.sources().len() <= ohud::MAX_SOURCES);
    let mut ids: Vec<&str> = Vec::new();
    for p in &s.panels {
        if let Some(id) = &p.id {
            assert!(!ids.contains(&id.as_str()));
            ids.push(id);
        }
        match &p.body {
            Body::Table(Data::Inline(t)) => {
                assert!(!t.columns.is_empty() && t.columns.len() <= ohud::MAX_COLUMNS);
                assert!(t.rows.len() <= ohud::MAX_ROWS);
                assert!(t.rows.iter().all(|r| r.len() == t.columns.len()));
            }
            Body::Chart { data: Data::Inline(d), .. } => {
                assert!(!d.series.is_empty() && d.series.len() <= ohud::MAX_SERIES);
                let n = d.series[0].points.len();
                assert!(n > 0 && n <= ohud::MAX_POINTS);
                assert!(d.series.iter().all(|x| x.points.len() == n));
                assert!(d.labels.is_empty() || d.labels.len() == n);
            }
            Body::Markdown(t) => assert!(!t.contains("![") && t.len() <= ohud::MAX_MARKDOWN),
            Body::Form { fields, .. } => {
                assert!(p.id.is_some() && !fields.is_empty() && fields.len() <= ohud::MAX_FIELDS);
                for f in fields {
                    if let FieldKind::Choice { options } = &f.kind {
                        assert!(!options.is_empty() && options.len() <= ohud::MAX_OPTIONS);
                    }
                }
            }
            _ => {}
        }
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(spec) = ohud::validate(data) {
        check(&spec);
    }
});
