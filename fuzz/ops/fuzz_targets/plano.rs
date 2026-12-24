#![no_main]

//! Plano arbitrário: ler e conferir não pode entrar em pânico nem estourar a
//! pilha, e o que é aceito respeita os limites.

use libfuzzer_sys::fuzz_target;
use ops::{Param, Record, Ret, Stmt, StmtKind, Tool, Type};

const FILE: Record = Record {
    name: "Arquivo",
    fields: &[("nome", Type::Text), ("caminho", Type::Text), ("modificado", Type::Date)],
};

const CATALOG: &[Tool] = &[
    Tool {
        name: "files.list",
        params: &[("folder", Param::Value(Type::Text))],
        ret: Ret::Value(Type::List(&Type::Record(&FILE))),
    },
    Tool {
        name: "files.trash",
        params: &[("path", Param::Value(Type::Text))],
        ret: Ret::Nothing,
    },
    Tool {
        name: "reader.summarize",
        params: &[("source", Param::Any), ("schema", Param::Schema)],
        ret: Ret::Schema,
    },
];

/// Instruções e maior nível de bloco.
fn measure(body: &[Stmt], depth: usize) -> (usize, usize) {
    let (mut count, mut max) = (0, depth);
    for s in body {
        let blocks: Vec<&[Stmt]> = match &s.kind {
            StmtKind::If { branches, otherwise } => {
                count += branches.len();
                branches.iter().map(|b| &b.1[..]).chain([&otherwise[..]]).collect()
            }
            StmtKind::For { body, .. } => {
                count += 1;
                vec![&body[..]]
            }
            _ => {
                count += 1;
                Vec::new()
            }
        };
        for b in blocks {
            let (c, d) = measure(b, depth + 1);
            count += c;
            if !b.is_empty() {
                max = max.max(d);
            }
        }
    }
    (count, max)
}

fuzz_target!(|data: &[u8]| {
    match ops::load(data, CATALOG) {
        Ok(plan) => {
            let (count, depth) = measure(&plan.body, 0);
            assert!(count <= ops::MAX_STATEMENTS && depth <= ops::MAX_NESTING);
        }
        Err(e) => drop(e.to_string()),
    }
});
