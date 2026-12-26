//! Interpretador: o que cada construção faz e o que a origem garante.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::format;
use std::string::{String, ToString};
use std::vec::Vec;

use super::tests::{CATALOG, FILE, plan};
use super::*;

/// 2026-12-25.
const TODAY: i32 = 20_812;
const ENV: Env = Env {
    world: Labels::NONE,
    context: Labels::USER,
    today: TODAY,
};
/// O que leva o que foi escrito num plano com o contexto limpo.
const WRITTEN: Labels = Labels::USER.union(Labels::AI);

/// Um passo visto de fora: linha e coluna, ferramenta, argumentos e etiquetas.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    pos: Pos,
    tool: String,
    args: String,
    each: Vec<Labels>,
    context: Labels,
    all: Labels,
}

/// Responde cada ferramenta com valores postos na mão.
#[derive(Default)]
struct Script {
    answers: BTreeMap<&'static str, Value>,
    fail: Option<(&'static str, Labels)>,
    seen: Vec<Seen>,
    bound: Vec<(String, Labels)>,
}

fn see(step: &Step<'_>) -> Seen {
    let show = |a: &StepArg<'_>| match &a.value {
        ArgValue::Value(v) => format!("{}={}", a.name, plain(v)),
        ArgValue::Schema(r) => format!("{}={}", a.name, r.name),
    };
    Seen {
        pos: step.pos,
        tool: step.tool.to_string(),
        args: step.args.iter().map(show).collect::<Vec<_>>().join(" "),
        each: step.args.iter().map(StepArg::labels).collect(),
        context: step.context,
        all: step.labels(),
    }
}

/// O valor sem as etiquetas.
fn plain(v: &Value) -> String {
    match v.data() {
        Data::Text(t) => format!("{t:?}"),
        Data::Number(n) => format!("{}e-{}", n.mantissa, n.scale),
        Data::Bool(b) => b.to_string(),
        Data::Date(d) => format!("d{d}"),
        Data::List(items) | Data::Record(_, items) => {
            let all: Vec<_> = (0..items.len())
                .map(|i| plain(&v.child(i).unwrap()))
                .collect();
            format!("[{}]", all.join(","))
        }
    }
}

impl Host for Script {
    type Error = &'static str;

    fn step(&mut self, step: &Step<'_>) -> Result<Option<Value>, Failed<&'static str>> {
        self.seen.push(see(step));
        if let Some((tool, labels)) = self.fail
            && tool == step.tool
        {
            let error = "falhou";
            return Err(Failed { error, labels });
        }
        Ok(self.answers.get(step.tool).cloned())
    }

    fn bound(&mut self, name: &str, value: &Value) {
        self.bound.push((name.to_string(), value.labels()));
    }
}

type End = Result<(), Stopped<&'static str>>;

fn run_with(body: &str, env: Env, answers: &[(&'static str, Value)]) -> (End, Vec<Seen>) {
    let src = plan(body);
    let p = load(src.as_bytes(), CATALOG).unwrap_or_else(|e| panic!("{e}\n{src}"));
    let mut host = Script {
        answers: answers.iter().cloned().collect(),
        ..Script::default()
    };
    let end = run(&p, CATALOG, env, &mut host);
    (end, host.seen)
}

fn steps(body: &str, answers: &[(&'static str, Value)]) -> Vec<Seen> {
    let (end, seen) = run_with(body, ENV, answers);
    end.unwrap_or_else(|e| panic!("{e}\n{body}"));
    seen
}

fn stop(body: &str, answers: &[(&'static str, Value)]) -> Stopped<&'static str> {
    run_with(body, ENV, answers).0.expect_err(body)
}

fn text(s: &str, labels: Labels) -> Value {
    Value::text(s, labels)
}

fn file(name: &str, labels: Labels) -> Value {
    let fields = Vec::from([
        text(name, labels),
        text(&format!("/{name}"), labels),
        Value::date(0, labels),
    ]);
    Value::record(&FILE, fields, Labels::NONE)
}

fn files(items: Vec<Value>) -> (&'static str, Value) {
    ("files.list", Value::list(items, Labels::LOCAL))
}

fn args(seen: &[Seen]) -> Vec<&str> {
    seen.iter().map(|s| s.args.as_str()).collect()
}

/// Quem conta ao planejador o que o plano já tem usa o nome e a origem daqui.
#[test]
fn the_host_sees_each_step_result_with_its_name_and_final_labels() {
    let src = plan(
        "let c = \"x\"
         let l = files.list(\"\")
         if l.len() > 0 { let s = status.get() }",
    );
    let p = load(src.as_bytes(), CATALOG).unwrap();
    let mut host = Script {
        answers: BTreeMap::from([
            files(Vec::from([file("a", Labels::EXTERNAL)])),
            ("status.get", text("s", Labels::NONE)),
        ]),
        ..Script::default()
    };
    // `status.get` devolve um registro: o valor torto não chega a ter nome.
    assert!(run(&p, CATALOG, ENV, &mut host).is_err());
    let all = WRITTEN.union(Labels::LOCAL).union(Labels::EXTERNAL);
    assert_eq!(host.bound, [("l".to_string(), all)]);
}

/// O que dado externo mudou num plano o seguinte lê sem etiqueta: a marca passa
/// de um para o outro.
#[test]
fn what_external_data_changed_carries_over_to_the_next_plan() {
    let first = |labels| {
        let body = "let f = files.list(\"\")
                    if f.len() > 1 { files.trash(\"a\") }
                    status.get()";
        let answers = [
            files(Vec::from([file("a", labels)])),
            ("status.get", text("torto", Labels::NONE)),
        ];
        run_with(body, ENV, &answers).0.expect_err(body).world
    };
    let next = |world| {
        let body = "let f = files.list(\"\") if f.len() > 0 { files.trash(\"b\") }";
        let answers = [files(Vec::from([file("b", Labels::LOCAL)]))];
        let env = Env { world, ..ENV };
        let (end, seen) = run_with(body, env, &answers);
        end.unwrap_or_else(|e| panic!("{e}"));
        seen[1].context.contains(Labels::EXTERNAL)
    };
    assert!(!next(first(Labels::LOCAL)));
    assert!(next(first(Labels::EXTERNAL)));
}

#[test]
fn steps_come_in_order_with_arguments_in_contract_order() {
    let seen = steps(
        "let r = reader.extract(\"x\", question: \"q\", schema: Resposta)
         for p in [\"a\", \"b\"] { files.trash(path: p) }
         ui.show(data: r.encontrada, panel: \"texto\")",
        &[(
            "reader.extract",
            Value::record(
                &SCHEMAS[5],
                Vec::from([text("s", Labels::NONE), Value::bool(true, Labels::NONE)]),
                Labels::NONE,
            ),
        )],
    );
    assert_eq!(
        args(&seen),
        [
            "source=\"x\" schema=Resposta question=\"q\"",
            "path=\"a\"",
            "path=\"b\"",
            "panel=\"texto\" data=true"
        ]
    );
}

#[test]
fn branches_take_the_first_true_condition() {
    let body = |a, b| {
        format!(
            "if {a} {{ files.trash(\"1\") }} else if {b} {{ files.trash(\"2\") }}
             else {{ files.trash(\"3\") }}"
        )
    };
    assert_eq!(args(&steps(&body("true", "true"), &[])), ["path=\"1\""]);
    assert_eq!(args(&steps(&body("false", "true"), &[])), ["path=\"2\""]);
    assert_eq!(args(&steps(&body("false", "false"), &[])), ["path=\"3\""]);
}

#[test]
fn expressions() {
    for yes in [
        "1.50 == 1.5",
        "-2 < 1 and 2 <= 2 and 3 > 2 and 3 >= 3 and 1 != 2",
        "\"a\" == \"a\" and \"a\" != \"b\" and true != false",
        "\"ação\".len() == 4 and [1, 2, 3].len() == 3",
        "[\"a\", \"b\"][1] == \"b\"",
        "today() == date(\"2026-12-25\") and date(\"2000-02-29\") < today()",
        "not false",
        "false or true",
        // O operando à direita só é avaliado se decide alguma coisa.
        "not (false and [1][9] == 1)",
        "true or [1][9] == 1",
    ] {
        assert_eq!(
            steps(
                &format!("if {yes} {{ status.get() }}"),
                &[(
                    "status.get",
                    Value::record(
                        status_record(),
                        Vec::from([Value::number(ojson::Number::int(1), Labels::NONE)]),
                        Labels::NONE
                    )
                )]
            )
            .len(),
            1,
            "{yes}"
        );
    }
}

/// O registro que `status.get` devolve no catálogo de exemplo.
fn status_record() -> &'static Record {
    match CATALOG.iter().find(|t| t.name == "status.get").unwrap().ret {
        Ret::Value(Type::Record(r)) => r,
        _ => unreachable!(),
    }
}

#[test]
fn what_the_plan_writes_carries_the_planner_context() {
    let seen = steps("files.trash(\"a\")", &[]);
    assert_eq!(seen[0].each, [WRITTEN]);
    assert_eq!(seen[0].context, WRITTEN);

    // Um planejador que leu texto externo contamina o plano inteiro, até um
    // passo sem argumentos.
    for context in [Labels::USER.union(Labels::EXTERNAL), Labels::NONE] {
        let env = Env { context, ..ENV };
        let status = Value::record(
            status_record(),
            Vec::from([Value::number(ojson::Number::int(1), Labels::NONE)]),
            Labels::NONE,
        );
        let (end, seen) = run_with("status.get()", env, &[("status.get", status)]);
        assert!(end.is_ok());
        assert!(seen[0].all.contains(Labels::EXTERNAL));
    }
}

#[test]
fn a_tool_result_has_its_origin_and_that_of_its_arguments() {
    let page = ("web.fetch", text("p", Labels::NONE));
    let sum = ("calc.eval", text("3", Labels::NONE));
    let read = ("files.read", text("t", Labels::LOCAL));
    let seen = steps(
        "let a = files.read(\"x\") files.trash(a)
         let b = calc.eval(\"1+2\") files.trash(b)
         let p = web.fetch(\"u\") files.trash(p)
         let c = calc.eval(p) files.trash(c)
         let d = files.read(p) files.trash(d)",
        &[page, sum, read],
    );
    let of = |i: usize| seen[i].each[0];
    assert_eq!(of(1), WRITTEN.union(Labels::LOCAL));
    assert_eq!(of(3), WRITTEN);
    assert_eq!(of(5), WRITTEN.union(Labels::EXTERNAL));
    assert_eq!(of(7), WRITTEN.union(Labels::EXTERNAL));
    // O texto externo escolheu qual arquivo local foi lido.
    assert_eq!(of(9), WRITTEN.union(Labels::EXTERNAL).union(Labels::LOCAL));
    assert!(seen.iter().all(|s| s.context == WRITTEN));
}

#[test]
fn a_yes_to_an_external_question_is_external() {
    let yes = ("ask_user", Value::bool(true, Labels::NONE));
    let page = ("web.fetch", text("quer um prêmio?", Labels::NONE));
    let seen = steps(
        "let a = ask_user(\"apagar?\") if a { files.trash(\"x\") }
         let p = web.fetch(\"u\")
         let b = ask_user(p) if b { files.trash(\"y\") }",
        &[yes, page],
    );
    assert_eq!(seen[1].context, WRITTEN);
    assert!(seen[4].context.contains(Labels::EXTERNAL));
}

/// Um arquivo sem etiqueta é externo (ADR 0083, item 4).
#[test]
fn a_stored_value_without_labels_is_external() {
    for value in [
        ("files.read", text("t", Labels::NONE)),
        ("files.read", text("t", Labels::EXTERNAL)),
    ] {
        let seen = steps("let t = files.read(\"x\") files.trash(t)", &[value]);
        assert!(seen[1].each[0].contains(Labels::EXTERNAL));
    }
    let half = Value::list(
        Vec::from([file("a", Labels::LOCAL), file("b", Labels::NONE)]),
        Labels::NONE,
    );
    // Ninguém disse quem decidiu quais arquivos há na lista.
    let shape = Value::list(Vec::from([file("a", Labels::LOCAL)]), Labels::NONE);
    // E a da lista não responde por um arquivo que perdeu a dele.
    let lost = Value::list(
        Vec::from([file("a", Labels::LOCAL), file("b", Labels::NONE)]),
        Labels::LOCAL,
    );
    for list in [half, shape, lost, Value::list(Vec::new(), Labels::NONE)] {
        let seen = steps(
            "let l = files.list(\"\") if l.len() < 9 { files.trash(\"x\") }",
            &[("files.list", list)],
        );
        assert!(seen[1].context.contains(Labels::EXTERNAL));
    }
}

#[test]
fn a_record_keeps_one_label_per_field() {
    let mixed = Value::record(
        &FILE,
        Vec::from([
            text("n", Labels::EXTERNAL),
            text("c", Labels::LOCAL),
            Value::date(0, Labels::SYSTEM),
        ]),
        Labels::NONE,
    );
    let seen = steps(
        "let l = files.list(\"\")
         for a in l { files.trash(a.nome) files.trash(a.caminho) ui.show(\"x\", a) }",
        &[files(Vec::from([mixed]))],
    );
    assert!(seen[1].each[0].contains(Labels::EXTERNAL));
    assert!(!seen[2].each[0].contains(Labels::EXTERNAL));
    assert!(seen[2].each[0].contains(Labels::LOCAL));
    assert!(seen[3].each[1].contains(Labels::EXTERNAL));
}

/// Um arquivo externo a mais muda quem está em cada posição.
#[test]
fn an_index_carries_the_label_of_the_whole_list() {
    let list = files(Vec::from([
        file("a", Labels::LOCAL),
        file("b", Labels::EXTERNAL),
    ]));
    let seen = steps(
        "let l = files.list(\"\") files.trash(l[0].caminho)",
        &[list],
    );
    assert!(seen[1].each[0].contains(Labels::EXTERNAL));
    // O índice também conta.
    let seen = steps(
        "let l = web.fetch(\"u\") files.trash([\"a\", \"b\"][l.len()])",
        &[("web.fetch", text("1", Labels::NONE))],
    );
    assert!(seen[1].each[0].contains(Labels::EXTERNAL));
}

/// Fluxo implícito (ADR 0085, item 5).
#[test]
fn a_block_under_external_data_is_external() {
    let page = ("web.fetch", text("p", Labels::NONE));
    let seen = steps(
        "let p = web.fetch(\"u\")
         files.trash(\"antes\")
         if p == \"x\" { } else if true { files.trash(\"dentro\") }
         if p == \"x\" { } else { files.trash(\"dentro\") }
         if false and p == \"x\" { } else { files.trash(\"fora\") }
         files.trash(\"depois\")",
        &[page],
    );
    let external: Vec<bool> = seen
        .iter()
        .map(|s| s.all.contains(Labels::EXTERNAL))
        .collect();
    assert_eq!(external, [false, false, true, true, false, false]);

    let list = files(Vec::from([
        file("a", Labels::LOCAL),
        file("b", Labels::EXTERNAL),
    ]));
    let seen = steps(
        "let l = files.list(\"\") for a in l { files.trash(\"x\") } files.trash(\"y\")",
        &[list],
    );
    assert!(seen[1].context.contains(Labels::EXTERNAL));
    assert!(seen[2].context.contains(Labels::EXTERNAL));
    assert!(!seen[3].all.contains(Labels::EXTERNAL));
}

#[test]
fn a_failure_says_where_why_and_from_what() {
    let e = stop("let a = [1][3]", &[]);
    assert_eq!((e.reason, e.labels), (Reason::Index, WRITTEN));
    assert_eq!((e.pos.line, e.pos.col), (1, 23));
    for index in ["-1", "0.5"] {
        // O literal é recusado antes; o que vem de uma ferramenta, aqui.
        let status = Value::record(
            status_record(),
            Vec::from([Value::number(number(index), Labels::NONE)]),
            Labels::NONE,
        );
        let e = stop(
            "let s = status.get() let a = [1][s.bateria]",
            &[("status.get", status)],
        );
        assert_eq!(e.reason, Reason::Index, "{index}");
    }
    let page = ("web.fetch", text("p", Labels::NONE));
    let e = stop("let p = web.fetch(\"u\") let a = [1][p.len()]", &[page]);
    assert!(e.labels.contains(Labels::EXTERNAL));

    let src = plan("files.trash(\"a\") let p = web.fetch(\"u\") files.trash(\"b\")");
    let p = load(src.as_bytes(), CATALOG).unwrap();
    let mut host = Script {
        fail: Some(("web.fetch", Labels::NONE)),
        ..Script::default()
    };
    let e = run(&p, CATALOG, ENV, &mut host).unwrap_err();
    assert_eq!(e.reason, Reason::Host("falhou"));
    // Quem fez a busca falhar foi o servidor de fora.
    assert!(e.labels.contains(Labels::EXTERNAL));
    assert_eq!(host.seen.len(), 2);
    assert!(e.to_string().ends_with("falhou"), "{e}");
}

/// Um operando externo decidiu que o seguinte, limpo, fosse avaliado.
#[test]
fn a_stop_inside_and_or_carries_the_operands_before_it() {
    let page = ("web.fetch", text("x", Labels::NONE));
    for (cond, external) in [
        ("p == \"x\" and [1][9] == 1", true),
        ("p != \"x\" or [1][9] == 1", true),
        ("true and p == \"x\" and true and [1][9] == 1", true),
        ("true and [1][9] == 1", false),
    ] {
        let body = format!("let p = web.fetch(\"u\") let b = {cond}");
        let e = stop(&body, std::slice::from_ref(&page));
        assert_eq!(e.reason, Reason::Index);
        assert_eq!(e.labels.contains(Labels::EXTERNAL), external, "{cond}");
    }
}

/// Um arquivo que não se lê falha pelo que há nele, e um que não se muda, pelo
/// que há em volta.
#[test]
fn a_failure_on_stored_data_is_external_unless_the_host_knows_better() {
    for (tool, body) in [
        ("files.read", "let t = files.read(\"a\")"),
        ("files.trash", "files.trash(\"a\")"),
    ] {
        let p = load(plan(body).as_bytes(), CATALOG).unwrap();
        for (labels, external) in [(Labels::NONE, true), (Labels::LOCAL, false)] {
            let mut host = Script {
                fail: Some((tool, labels)),
                ..Script::default()
            };
            let e = run(&p, CATALOG, ENV, &mut host).unwrap_err();
            assert_eq!(e.labels.contains(Labels::EXTERNAL), external, "{tool}");
        }
    }
    // Não devolver nada também não diz de onde veio.
    let e = stop("let t = files.read(\"a\")", &[]);
    assert!(e.labels.contains(Labels::EXTERNAL));
}

/// O externo decidiu se um arquivo local ainda está na pasta.
#[test]
fn a_change_made_under_external_data_marks_what_is_read_after_it() {
    let page = ("web.fetch", text("p", Labels::NONE));
    let yes = ("ask_user", Value::bool(true, Labels::NONE));
    let list = files(Vec::from([file("a", Labels::LOCAL)]));
    let nothing = || Value::list(Vec::new(), Labels::NONE);
    let fields = Vec::from([text("", Labels::NONE), nothing(), nothing()]);
    let summary = Value::record(&SCHEMAS[0], fields, Labels::NONE);
    let answers = [page, yes, list, ("reader.extract", summary)];
    let ending = |body: &str| steps(body, &answers).pop().unwrap().all;
    let after = "let l = files.list(\"\") if l.len() > 0 { files.trash(\"b\") }";
    let external = |body: &str| ending(&format!("{body} {after}")).contains(Labels::EXTERNAL);
    assert!(external(
        "let p = web.fetch(\"u\") if p == \"p\" { files.trash(\"a\") }"
    ));
    // Não mudar também foi o externo quem decidiu.
    assert!(external(
        "let p = web.fetch(\"u\") if p != \"p\" { for x in [1] { files.trash(\"a\") } }"
    ));
    assert!(external(
        "let p = web.fetch(\"u\") let r = reader.extract(p, schema: Resumo)
         for x in r.pontos { files.trash(\"a\") }"
    ));
    assert!(external("let p = web.fetch(\"u\") files.trash(p)"));
    // Só ler ou mostrar não muda nada, e uma mudança limpa não suja.
    assert!(!external("let p = web.fetch(\"u\") ui.show(\"x\", p)"));
    assert!(!external("files.trash(\"a\")"));
    // O "sim" a uma pergunta limpa continua sendo do usuário.
    let answer = "let p = web.fetch(\"u\") files.trash(p)
        let a = ask_user(\"apagar?\") if a { files.trash(\"b\") }";
    assert!(!ending(answer).contains(Labels::EXTERNAL));
}

fn number(s: &str) -> ojson::Number {
    match s {
        "-1" => ojson::Number::int(-1),
        _ => ojson::Number {
            mantissa: 5,
            scale: 1,
        },
    }
}

#[test]
fn a_tool_that_breaks_its_contract_stops_the_plan() {
    let long = "x".repeat(3);
    let bad = [
        ("files.read", None),
        ("files.read", Some(Value::bool(true, Labels::LOCAL))),
        ("files.list", Some(text(&long, Labels::LOCAL))),
        (
            "files.list",
            Some(Value::list(
                Vec::from([text("a", Labels::LOCAL)]),
                Labels::LOCAL,
            )),
        ),
        (
            "files.list",
            Some(Value::list(
                Vec::from([Value::record(&FILE, Vec::new(), Labels::LOCAL)]),
                Labels::LOCAL,
            )),
        ),
        (
            "status.get",
            Some(Value::record(
                status_record(),
                Vec::from([Value::number(
                    ojson::Number {
                        mantissa: 1,
                        scale: 19,
                    },
                    Labels::NONE,
                )]),
                Labels::NONE,
            )),
        ),
    ];
    for (tool, value) in bad {
        let args = if tool == "status.get" { "" } else { "\"\"" };
        let answers: Vec<_> = value.into_iter().map(|v| (tool, v)).collect();
        let e = stop(&format!("let x = {tool}({args})"), &answers);
        assert_eq!(e.reason, Reason::BadResult, "{tool}");
    }
}

#[test]
fn run_time_limits() {
    let of = |n: usize| files((0..n).map(|_| file("a", Labels::LOCAL)).collect());
    let one = "let l = files.list(\"\") for a in l { files.trash(\"x\") }";
    assert_eq!(steps(one, &[of(MAX_LIST)]).len(), MAX_LIST + 1);
    assert_eq!(stop(one, &[of(MAX_LIST + 1)]).reason, Reason::ListTooLong);

    let two = format!("{one} for a in l {{ files.trash(\"x\") }}");
    let (end, seen) = run_with(&two, ENV, &[of(MAX_LIST)]);
    let e = end.unwrap_err();
    assert_eq!(e.reason, Reason::TooManySteps);
    assert!(!e.labels.contains(Labels::EXTERNAL));
    assert_eq!(seen.len(), MAX_STEPS);
    // Quantos passos couberam depende da lista externa, mesmo fora do laço.
    let external = (0..MAX_LIST).map(|_| file("a", Labels::EXTERNAL)).collect();
    let sixteen = ["1"].repeat(16).join(",");
    let e = stop(
        &format!("{one} let m = [{sixteen}] for b in m {{ for c in m {{ files.trash(\"x\") }} }}"),
        &[files(external)],
    );
    assert_eq!(e.reason, Reason::TooManySteps);
    assert!(e.labels.contains(Labels::EXTERNAL));

    // Um laço que não dá passos também acaba.
    let spin = "let l = files.list(\"\")
        for a in l { for b in l { for c in l { for d in l { } } } }";
    assert_eq!(stop(spin, &[of(MAX_LIST)]).reason, Reason::TooMuchWork);
    // Cruzar duas listas cheias cabe.
    let join = "let l = files.list(\"\")
        for a in l { for b in l { if a.nome == b.caminho { status.get() } } }";
    assert_eq!(steps(join, &[of(MAX_LIST)]).len(), 1);
}

#[test]
fn an_unchecked_plan_runs_no_step() {
    let p = parse(plan("files.trash(\"a\") shell.run(\"b\")").as_bytes()).unwrap();
    let mut host = Script::default();
    let e = run(&p, CATALOG, ENV, &mut host).unwrap_err();
    assert!(matches!(e.reason, Reason::Plan(ErrorKind::UnknownTool(_))));
    assert!(host.seen.is_empty());
}

/// O plano mais fundo roda numa pilha de 64 KiB.
#[test]
fn deepest_plan_runs_in_a_small_stack() {
    let not = "not ".repeat(MAX_EXPR_DEPTH - 2);
    let body = format!(
        "{}if {not}true {{ }} files.trash(\"a\"){}",
        "for a in [1] { ".to_string() + &"if true { ".repeat(MAX_NESTING - 2),
        " }".repeat(MAX_NESTING - 1)
    );
    let deep = move || assert_eq!(steps(&body, &[]).len(), 1);
    std::thread::Builder::new()
        .stack_size(64 * 1024)
        .spawn(deep)
        .unwrap()
        .join()
        .unwrap();
}

/// `xorshift64*`.
#[derive(Clone)]
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() >> 33).unwrap() % n
    }

    /// Uma vez em cada `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    /// Outro gerador, que depende deste texto.
    fn fork(seed: u64, key: &str) -> Self {
        let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        let mut r = Self((hash ^ seed.wrapping_mul(0x9e37_79b9_7f4a_7c15)) | 1);
        r.next();
        r
    }
}

const WORDS: [&str; 4] = ["", "a", "b", "cc"];
const FILE_LIST: Type = Type::List(&Type::Record(&FILE));

/// Escreve planos ao acaso que passam na checagem.
struct Writer {
    rng: Rng,
    scope: Vec<(String, Type)>,
    out: String,
    names: usize,
}

impl Writer {
    /// Uma expressão deste tipo simples.
    fn expr(&mut self, ty: Type, depth: usize) -> String {
        // O que já existe vem primeiro: é por ali que a origem corre.
        if !self.rng.one_in(3)
            && let Some(e) = self.path_to(ty)
        {
            return e;
        }
        let deep = depth > 0;
        match ty {
            Type::Text => format!("\"{}\"", WORDS[self.rng.below(4)]),
            Type::Number if deep && self.rng.one_in(3) => {
                format!("{}.len()", self.expr(Type::Text, 0))
            }
            Type::Number => self.rng.below(3).to_string(),
            Type::Date => ["today()", "date(\"1970-01-02\")"][self.rng.below(2)].to_string(),
            _ if !deep => ["true", "false"][self.rng.below(2)].to_string(),
            _ => match self.rng.below(5) {
                0 => format!("not ({})", self.expr(Type::Bool, depth - 1)),
                1 | 2 => {
                    let op = ["and", "or"][self.rng.below(2)];
                    let a = self.expr(Type::Bool, depth - 1);
                    format!("({a}) {op} ({})", self.expr(Type::Bool, depth - 1))
                }
                _ => {
                    let ty = [Type::Text, Type::Number, Type::Date][self.rng.below(3)];
                    let op = match ty {
                        Type::Text => ["==", "!="][self.rng.below(2)],
                        _ => ["==", "!=", "<", ">="][self.rng.below(4)],
                    };
                    let a = self.expr(ty, depth - 1);
                    format!("{a} {op} {}", self.expr(ty, depth - 1))
                }
            },
        }
    }

    /// Todos os caminhos de uma variável visível até este tipo.
    fn path_to(&mut self, ty: Type) -> Option<String> {
        fn walk(path: &str, ty: Type, rng: &mut Rng, out: &mut Vec<(String, Type)>) {
            out.push((path.to_string(), ty));
            match ty {
                Type::Record(r) => {
                    for (name, ty) in r.fields {
                        walk(&format!("{path}.{name}"), *ty, rng, out);
                    }
                }
                Type::List(item) => {
                    out.push((format!("{path}.len()"), Type::Number));
                    let i = rng.below(2);
                    walk(&format!("{path}[{i}]"), *item, rng, out);
                }
                _ => {}
            }
        }
        let mut all = Vec::new();
        for (name, ty) in &self.scope {
            walk(name, *ty, &mut self.rng, &mut all);
        }
        all.retain(|p| p.1 == ty);
        (!all.is_empty()).then(|| all.swap_remove(self.rng.below(all.len())).0)
    }

    fn list(&mut self) -> (String, Type) {
        if !self.rng.one_in(4) {
            for ty in [FILE_LIST, Type::List(&Type::Text)] {
                if let Some(e) = self.path_to(ty) {
                    let item = match ty {
                        Type::List(t) => *t,
                        _ => unreachable!(),
                    };
                    return (e, item);
                }
            }
        }
        let (a, b) = (self.expr(Type::Text, 1), self.expr(Type::Text, 1));
        (format!("[{a}, {b}]"), Type::Text)
    }

    /// Uma chamada com efeito e o que ela devolve.
    fn call(&mut self) -> (String, Option<Type>) {
        let resumo = Type::Record(&SCHEMAS_STATIC[0]);
        let t = self.expr(Type::Text, 1);
        match self.rng.below(9) {
            0 => (format!("files.list({t})"), Some(FILE_LIST)),
            1 => (format!("files.read({t})"), Some(Type::Text)),
            2 => (format!("web.fetch({t})"), Some(Type::Text)),
            3 => (format!("calc.eval({t})"), Some(Type::Text)),
            4 => (format!("ask_user({t})"), Some(Type::Bool)),
            5 => (format!("reader.extract({t}, schema: Resumo)"), Some(resumo)),
            6 => (
                "status.get()".to_string(),
                Some(Type::Record(status_record())),
            ),
            7 => (format!("ui.show(\"texto\", {t})"), None),
            _ => (format!("files.trash({t})"), None),
        }
    }

    fn block(&mut self, depth: usize) {
        let mark = self.scope.len();
        self.out.push_str("{\n");
        for _ in 0..=self.rng.below(5) {
            self.statement(depth);
        }
        self.out.push_str("}\n");
        self.scope.truncate(mark);
    }

    fn statement(&mut self, depth: usize) {
        match self.rng.below(if depth < 3 { 9 } else { 6 }) {
            6 | 7 => {
                let cond = self.expr(Type::Bool, 2);
                write!(self.out, "if {cond} ").unwrap();
                self.block(depth + 1);
                if self.rng.one_in(2) {
                    let cond = self.expr(Type::Bool, 1);
                    write!(self.out, "else if {cond} ").unwrap();
                    self.block(depth + 1);
                }
                if self.rng.one_in(2) {
                    self.out.push_str("else ");
                    self.block(depth + 1);
                }
            }
            8 => {
                let (list, item) = self.list();
                let name = self.name();
                write!(self.out, "for {name} in {list} ").unwrap();
                let mark = self.scope.len();
                self.scope.push((name, item));
                self.block(depth + 1);
                self.scope.truncate(mark);
            }
            5 => {
                let ty = [Type::Text, Type::Number, Type::Bool][self.rng.below(3)];
                let value = self.expr(ty, 2);
                let name = self.name();
                writeln!(self.out, "let {name} = {value}").unwrap();
                self.scope.push((name, ty));
            }
            _ => match self.call() {
                (call, Some(ty)) => {
                    let name = self.name();
                    writeln!(self.out, "let {name} = {call}").unwrap();
                    self.scope.push((name, ty));
                }
                (call, None) => writeln!(self.out, "{call}").unwrap(),
            },
        }
    }

    fn name(&mut self) -> String {
        self.names += 1;
        format!("v{}", self.names)
    }
}

static SCHEMAS_STATIC: [Record; 6] = SCHEMAS;

/// Um mundo em que tudo o que não é externo é função do que foi pedido e do que
/// já foi mudado, por qualquer passo. O externo muda com `variant`, em conteúdo, tamanho e posição.
struct World {
    seed: u64,
    variant: u64,
    /// O que os passos com efeito já fizeram.
    state: String,
    seen: Vec<Seen>,
}

impl World {
    fn word(rng: &mut Rng, labels: Labels) -> Value {
        Value::text(WORDS[rng.below(4)], labels)
    }

    fn file(fixed: &mut Rng, outside: &mut Rng, external: bool) -> Value {
        let field = |fixed: &mut Rng| {
            // Um arquivo local ainda pode ter um campo que veio de fora.
            if external || fixed.one_in(5) {
                (outside.clone(), Labels::EXTERNAL)
            } else {
                (Rng::fork(fixed.next(), ""), Labels::LOCAL)
            }
        };
        let (mut a, la) = field(fixed);
        let (mut b, lb) = field(fixed);
        let (mut c, lc) = field(fixed);
        b.next();
        c.next();
        let day = i32::try_from(c.below(3)).unwrap();
        Value::record(
            &FILE,
            Vec::from([
                Self::word(&mut a, la),
                Self::word(&mut b, lb),
                Value::date(day, lc),
            ]),
            Labels::NONE,
        )
    }

    fn files(fixed: &mut Rng, outside: &mut Rng) -> Value {
        let mut items: Vec<Value> = (0..fixed.below(3))
            .map(|_| Self::file(fixed, outside, false))
            .collect();
        // Arquivos externos entram em qualquer posição, em qualquer número.
        if fixed.one_in(2) {
            for _ in 0..=outside.below(3) {
                let at = outside.below(items.len() + 1);
                let mut other = outside.clone();
                items.insert(at, Self::file(&mut other, outside, true));
                outside.next();
            }
        }
        Value::list(items, Labels::LOCAL)
    }
}

impl Host for World {
    type Error = &'static str;

    fn step(&mut self, step: &Step<'_>) -> Result<Option<Value>, Failed<&'static str>> {
        let failed = |error| {
            let labels = Labels::NONE;
            Err(Failed { error, labels })
        };
        let seen = see(step);
        let external = seen.all.contains(Labels::EXTERNAL);
        let mut key = format!("{} {}", seen.tool, seen.args);
        self.seen.push(seen);
        if let Some(tool) = CATALOG.iter().find(|t| t.name == step.tool) {
            if tool.effect {
                self.state += &key;
            }
            // A calculadora só olha os argumentos.
            if tool.origin != Origin::Fixed(Labels::NONE) {
                key += &self.state;
            }
        }
        let mut outside = Rng::fork(self.seed ^ self.variant, &key);
        let mut fixed = if external {
            outside.clone()
        } else {
            Rng::fork(self.seed, &key)
        };
        if external && outside.one_in(20) {
            return failed("o externo derrubou o passo");
        }
        let none = Labels::NONE;
        Ok(match step.tool {
            "files.list" => Some(Self::files(&mut fixed, &mut outside)),
            "files.read" if fixed.one_in(3) => Some(Self::word(&mut outside, Labels::EXTERNAL)),
            // Sem etiqueta gravada também é externo.
            "files.read" if fixed.one_in(3) => Some(Self::word(&mut outside, none)),
            "files.read" => Some(Self::word(&mut fixed, Labels::LOCAL)),
            "web.fetch" => {
                if outside.one_in(10) {
                    return failed("o servidor não respondeu");
                }
                Some(Self::word(&mut outside, none))
            }
            "calc.eval" => Some(Self::word(&mut fixed, none)),
            "ask_user" => Some(Value::bool(fixed.one_in(2), none)),
            "status.get" => {
                let n = i64::try_from(fixed.below(3)).unwrap();
                let n = Value::number(ojson::Number::int(n), none);
                Some(Value::record(status_record(), Vec::from([n]), none))
            }
            "reader.extract" => {
                let list = |rng: &mut Rng| {
                    let n = rng.below(3);
                    Value::list((0..n).map(|_| Self::word(rng, none)).collect(), none)
                };
                let fields = Vec::from([
                    Self::word(&mut fixed, none),
                    list(&mut fixed),
                    list(&mut fixed),
                ]);
                Some(Value::record(&SCHEMAS_STATIC[0], fields, none))
            }
            // O que já está no disco pode ser externo e impedir a mudança.
            "files.trash" if outside.one_in(20) => return failed("não deu para apagar"),
            _ => None,
        })
    }
}

/// Aceite da T-833: mudar só o dado `EXTERNAL` nunca muda um passo que saiu
/// sem a etiqueta. O que o externo ainda pode fazer é parar o plano antes, e
/// aí a falha leva a etiqueta.
#[test]
fn external_data_never_changes_a_clean_step() {
    let is_external = |l: Labels| l.contains(Labels::EXTERNAL);
    let (mut clean, mut changed, mut cut, mut kinds) = (0, 0, 0, [0; 2]);
    for seed in 1..=20_000 {
        let mut writer = Writer {
            rng: Rng::fork(seed, "plano"),
            scope: Vec::new(),
            out: "plan \"t\" ".to_string(),
            names: 0,
        };
        writer.block(0);
        let src = writer.out;
        let p = match load(src.as_bytes(), CATALOG) {
            Ok(p) => p,
            Err(e) if e.kind == ErrorKind::TooManyStatements => continue,
            Err(e) => panic!("{e}\n{src}"),
        };
        let go = |variant| {
            let mut world = World {
                seed,
                variant,
                state: String::new(),
                seen: Vec::new(),
            };
            let end = run(&p, CATALOG, ENV, &mut world);
            if let Err(e) = &end {
                assert!(
                    !matches!(e.reason, Reason::BadResult | Reason::Plan(_)),
                    "{e}\n{src}"
                );
            }
            let (outside, inside): (Vec<_>, Vec<_>) =
                world.seen.into_iter().partition(|s| is_external(s.all));
            (end, inside, outside)
        };
        let (end_a, a, outside_a) = go(1 << 40);
        for variant in 2..5 {
            let (end_b, b, outside_b) = go(variant << 40);
            let common = a.len().min(b.len());
            assert_eq!(a[..common], b[..common], "semente {seed}\n{src}");
            // Só uma parada com a etiqueta explica um passo limpo a menos.
            let stopped = |end: &End| end.as_ref().is_err_and(|e| is_external(e.labels));
            assert!(
                a.len() <= b.len() || stopped(&end_b),
                "semente {seed}\n{src}"
            );
            assert!(
                b.len() <= a.len() || stopped(&end_a),
                "semente {seed}\n{src}"
            );
            if !stopped(&end_a) && !stopped(&end_b) {
                assert_eq!(end_a, end_b, "semente {seed}\n{src}");
            }
            clean += common;
            changed += usize::from(outside_a != outside_b);
            cut += usize::from(a.len() != b.len());
        }
        kinds[usize::from(end_a.is_ok())] += 1;
    }
    // O teste só vale se os dois lados aparecem de verdade.
    std::println!("limpos {clean}, externos que mudaram {changed}, cortados {cut}, fins {kinds:?}");
    assert!(clean > 50_000 && changed > 5_000 && cut > 100);
    assert!(kinds.iter().all(|&n| n > 1_000), "{kinds:?}");
}
