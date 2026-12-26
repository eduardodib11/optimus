#![no_main]

//! Plano arbitrário: ler, conferir e executar não pode entrar em pânico nem
//! estourar a pilha, e o que é aceito respeita os limites.

use libfuzzer_sys::fuzz_target;
use ops::{
    Env, Failed, Host, Labels, Origin, Param, Reason, Record, Ret, Step, Stmt, StmtKind, Tool,
    Type, Value,
};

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

/// Um valor do tipo pedido, com `n` itens em cada lista.
fn value(ty: Type, n: usize) -> Value {
    let labels = [Labels::LOCAL, Labels::EXTERNAL, Labels::NONE][n % 3];
    match ty {
        Type::Text => Value::text(["", "a", "ação"][n % 3], labels),
        Type::Number => Value::number(ojson::Number::int(n as i64), labels),
        Type::Bool => Value::bool(n % 2 == 0, labels),
        Type::Date => Value::date(n as i32, labels),
        Type::List(item) => Value::list((0..n).map(|i| value(*item, i % 3)).collect(), labels),
        Type::Record(r) => {
            let fields = r.fields.iter().map(|f| value(f.1, n)).collect();
            Value::record(r, fields, Labels::NONE)
        }
    }
}

/// Responde todo passo com um valor do tipo certo.
struct Answers(usize);

impl Host for Answers {
    type Error = ();

    fn step(&mut self, step: &Step<'_>) -> Result<Option<Value>, Failed<()>> {
        self.0 += 1;
        assert!(self.0 <= ops::MAX_STEPS && step.context != Labels::NONE);
        let schema = step.args.iter().find_map(|a| match a.value {
            ops::ArgValue::Schema(r) => Some(Type::Record(r)),
            ops::ArgValue::Value(_) => None,
        });
        let ty = match CATALOG.iter().find(|t| t.name == step.tool).map(|t| t.ret) {
            Some(Ret::Value(ty)) => Some(ty),
            Some(Ret::Nothing) => None,
            Some(Ret::Schema) => schema,
            None if step.tool == "ask_user" => Some(Type::Bool),
            None => schema,
        };
        Ok(ty.map(|ty| value(ty, self.0 % 7)))
    }
}

fuzz_target!(|data: &[u8]| {
    match ops::load(data, CATALOG) {
        Ok(plan) => {
            let (count, depth) = measure(&plan.body, 0);
            assert!(count <= ops::MAX_STATEMENTS && depth <= ops::MAX_NESTING);
            let env = Env {
                context: Labels::USER,
                world: Labels::NONE,
                today: 0,
            };
            if let Err(e) = ops::run(&plan, CATALOG, env, &mut Answers(0)) {
                assert!(!matches!(
                    e.reason,
                    Reason::Plan(_) | Reason::BadResult | Reason::ListTooLong | Reason::Host(())
                ));
            }
        }
        Err(e) => drop(e.to_string()),
    }
});
