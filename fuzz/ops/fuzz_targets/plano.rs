#![no_main]

//! Plano arbitrário: ler e conferir não pode entrar em pânico nem estourar a
//! pilha, e o que é aceito respeita os limites.

use libfuzzer_sys::fuzz_target;
use ops::{Param, Record, Ret, Stmt, StmtKind, Tool, Type};

const TEXT: Type = Type::Text;
const MAIL: Record = Record {
    name: "Mail",
    fields: &[("assunto", TEXT)],
};
const FILE: Record = Record {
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

/// O mesmo catálogo de exemplo dos testes, para as sementes chegarem à checagem.
const CATALOG: &[Tool] = &[
    Tool {
        name: "mail.list",
        params: &[
            ("folder", Param::Value(TEXT)),
            ("since", Param::Value(Type::Date)),
        ],
        ret: Ret::Value(Type::List(&Type::Record(&MAIL))),
    },
    Tool {
        name: "reader.summarize",
        params: &[("source", Param::Any), ("schema", Param::Schema)],
        ret: Ret::Schema,
    },
    Tool {
        name: "files.list",
        params: &[("folder", Param::Value(TEXT))],
        ret: Ret::Value(Type::List(&Type::Record(&FILE))),
    },
    Tool {
        name: "files.read",
        params: &[("path", Param::Value(TEXT))],
        ret: Ret::Value(TEXT),
    },
    Tool {
        name: "files.trash",
        params: &[("path", Param::Value(TEXT))],
        ret: Ret::Nothing,
    },
    Tool {
        name: "status.get",
        params: &[],
        ret: Ret::Value(Type::Record(&STATUS)),
    },
];

/// Instruções e maior nível de bloco.
fn measure(body: &[Stmt], depth: usize) -> (usize, usize) {
    let (mut count, mut max) = (0, depth);
    for s in body {
        let blocks: Vec<&[Stmt]> = match &s.kind {
            StmtKind::If {
                branches,
                otherwise,
            } => {
                count += branches.len();
                branches
                    .iter()
                    .map(|b| &b.1[..])
                    .chain(Some(&otherwise[..]).filter(|o| !o.is_empty()))
                    .collect()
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
        // Um bloco vazio também é um nível; o `else` ausente, não.
        for b in blocks {
            let (c, d) = measure(b, depth + 1);
            count += c;
            max = max.max(d);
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
