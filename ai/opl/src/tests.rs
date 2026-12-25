use std::fmt::Write as _;
use std::format;
use std::string::String;
use std::vec::Vec;

use super::*;

const SDD: &str = include_str!("../testdata/sdd.opl");
const SAIDA: &str = include_str!("../testdata/saida.opl");

/// Listas do usuário: `None` para as que "não puderam ser lidas".
#[derive(Default)]
struct World {
    lists: Vec<(&'static str, Vec<&'static str>)>,
    broken: bool,
    rate: Option<u32>,
}

impl Env for World {
    fn list_contains(&self, list: &str, item: &str, ignore_case: bool) -> Option<bool> {
        (!self.broken).then(|| {
            self.lists.iter().any(|(name, items)| {
                *name == list
                    && items.iter().any(|i| {
                        if ignore_case {
                            i.eq_ignore_ascii_case(item)
                        } else {
                            *i == item
                        }
                    })
            })
        })
    }

    fn rate(&self, _: Window) -> Option<u32> {
        self.rate
    }
}

fn text<'a>(name: &'a str, value: &'a str, labels: Labels) -> Arg<'a> {
    Arg {
        name,
        value: Value::Text(value),
        labels,
    }
}

fn request<'a>(tool: &'a str, risk: Risk, args: &'a [Arg<'a>]) -> Request<'a> {
    Request {
        tool,
        risk,
        args,
        context: Labels::NONE,
    }
}

fn decide(source: &str, req: &Request<'_>, env: &World) -> Decision {
    let bytes = compile(source).unwrap();
    Policy::load(&bytes).unwrap().evaluate(req, env)
}

/// Uma regra `deny` com a condição dada casa com o pedido?
fn holds(condition: &str, req: &Request<'_>, env: &World) -> bool {
    let source = format!("rule \"r\" {{ when {condition} then deny }}");
    decide(&source, req, env) == Decision::Deny
}

#[test]
fn exemplos_do_sdd() {
    let env = World {
        lists: Vec::from([("trusted_domains", Vec::from(["regional.com.br"]))]),
        ..World::default()
    };
    let inside = [text("recipient", "ana@Regional.com.br", Labels::USER)];
    let outside = [text("recipient", "x@evil.com", Labels::EXTERNAL)];
    let send = |args| request("mail.send", Risk::R3, args);
    assert_eq!(decide(SDD, &send(&inside), &env), Decision::Allow);
    assert_eq!(
        decide(SDD, &send(&outside), &env),
        Decision::ConfirmPhysical
    );

    let bytes = compile(SDD).unwrap();
    let policy = Policy::load(&bytes).unwrap();
    let matched: Vec<Rule<'_>> = policy.matches(&send(&outside), &env).collect();
    assert_eq!(matched.len(), 2);
    assert_eq!(matched[0].name, "e-mail para fora exige confirmação");
    assert_eq!(
        matched[0].show().collect::<Vec<_>>(),
        ["recipient", "subject", "provenance"]
    );
    assert_eq!(matched[1].warn, "destinatário veio de conteúdo externo");

    // Ferramenta R3 sem destinatário: a segunda regra não vale.
    let args = [text("path", "a", Labels::EXTERNAL)];
    let delete = request("files.delete_forever", Risk::R3, &args);
    assert_eq!(decide(SDD, &delete, &env), Decision::Allow);
}

#[test]
fn saida_para_a_rede() {
    let env = World {
        lists: Vec::from([("known_domains", Vec::from(["example.com"]))]),
        ..World::default()
    };
    let fetch = |url, labels| {
        let args = [text("url", url, labels)];
        decide(SAIDA, &request("web.fetch", Risk::R2, &args), &env)
    };
    assert_eq!(
        fetch("https://example.com/a", Labels::USER),
        Decision::Allow
    );
    assert_eq!(
        fetch("https://outro.com/", Labels::USER),
        Decision::ConfirmPhysical
    );
    assert_eq!(
        fetch("https://example.com/?q=1", Labels::LOCAL.union(Labels::AI)),
        Decision::ConfirmPhysical
    );
    assert_eq!(
        fetch("https://example.com@evil.com/", Labels::USER),
        Decision::ConfirmPhysical
    );
}

#[test]
fn atomos() {
    let args = [
        text("path", "notas/a.md", Labels::LOCAL),
        Arg {
            name: "amount",
            value: Value::Number(Number {
                mantissa: 1050,
                scale: 1,
            }),
            labels: Labels::EXTERNAL,
        },
        Arg {
            name: "force",
            value: Value::Bool(true),
            labels: Labels::USER,
        },
    ];
    let req = request("files.trash", Risk::R2, &args);
    let env = World {
        rate: Some(3),
        ..World::default()
    };
    for yes in [
        r#"tool == "files.trash""#,
        r#"tool != "files.move""#,
        r#"tool in ["x", "files.trash"]"#,
        r#"tool not in ["x"]"#,
        "tool.risk == R2",
        "tool.risk != R3 and tool.risk < R3 and tool.risk >= R1",
        r#"path == "notas/a.md""#,
        r#"arg("path") != "NOTAS/A.MD""#,
        r#"path in ["notas/a.md"]"#,
        "amount == 105 and amount == 105.000",
        "amount > 104.99 and amount <= 105 and amount >= -1",
        "force == true and force != false",
        "EXTERNAL in taint and LOCAL in taint",
        "EXTERNAL not in path.taint",
        "path.taint == LOCAL",
        "path.taint != USER",
        "taint == USER",
        "rate(minute) == 3 and rate(hour) < 4",
        "not tool.risk == R4",
        r#"tool == "x" or tool == "files.trash" and tool.risk == R2"#,
        // Argumento que a ferramenta não tem: o átomo é falso.
        r#"not destino == "a""#,
        r#"destino not in ["a"]"#,
        r#"destino != "a""#,
    ] {
        assert!(holds(yes, &req, &env), "{yes}");
    }
    for no in [
        r#"tool == "files""#,
        r#"destino == "a""#,
        "destino > 1",
        "SYSTEM in destino.taint",
        "amount < 105",
        "force == false",
        "rate(day) > 3",
        "SYSTEM in taint",
        r#"(tool == "x" or tool == "files.trash") and tool.risk == R3"#,
    ] {
        assert!(!holds(no, &req, &env), "{no}");
    }
}

#[test]
fn contexto_vale_para_todo_argumento() {
    let args = [text("path", "a", Labels::USER)];
    let mut req = request("files.trash", Risk::R2, &args);
    req.context = Labels::EXTERNAL;
    let env = World::default();
    assert!(holds("path.taint == EXTERNAL", &req, &env));
    assert!(holds("EXTERNAL in taint", &req, &env));
}

/// O que não dá para conferir faz a regra valer, mesmo negado.
#[test]
fn falha_fechada() {
    let args = [
        text("recipient", "sem arroba", Labels::USER),
        Arg {
            name: "lista",
            value: Value::Other,
            labels: Labels::USER,
        },
    ];
    let req = request("mail.send", Risk::R3, &args);
    let env = World {
        broken: true,
        ..World::default()
    };
    for condition in [
        r#"recipient.domain == "a.com""#,
        r#"recipient.domain != "a.com""#,
        r#"recipient.domain in ["a.com"]"#,
        "recipient in user.blocked",
        "recipient not in user.blocked",
        "tool in user.tools",
        "recipient > 1",
        "lista == 1",
        "recipient == true",
        "rate(minute) > 1000",
        "not rate(minute) > 1000",
    ] {
        assert!(holds(condition, &req, &env), "{condition}");
    }
    // "talvez" não passa por cima de um lado falso.
    assert!(!holds("rate(minute) > 1 and tool.risk == R0", &req, &env));
}

#[test]
fn dominios() {
    for (text, want) in [
        ("a.b+c@X.com.", Some("X.com")),
        ("https://x.com", Some("x.com")),
        ("HTTP://x.com:8080/a@b?c#d", Some("x.com")),
        ("https://x.com?u=a@y.com", Some("x.com")),
        ("https://10.0.0.1/", Some("10.0.0.1")),
        ("Ana <ana@x.com>", None),
        ("a@x.com, b@y.com", None),
        ("evil.com>, <a@x.com", None),
        ("a@@x.com", None),
        ("@x.com", None),
        ("a@x..com", None),
        ("a@xçom", None),
        ("x.com", None),
        ("ftp://a@x.com", None),
        ("https://u@x.com/", None),
        ("https://x.com\\@y.com", None),
        ("https://x.com%2f.y.com", None),
        ("https://[::1]/", None),
        ("https://x.com:abc", None),
        ("https:///a", None),
        ("", None),
    ] {
        assert_eq!(domain(text), want, "{text:?}");
    }
}

#[test]
fn efeitos() {
    let req = request("t", Risk::R0, &[]);
    let env = World::default();
    for (effect, want) in [
        ("deny", Decision::Deny),
        ("confirm", Decision::ConfirmPhysical),
        ("confirm()", Decision::ConfirmPhysical),
        ("confirm(level: screen)", Decision::ConfirmScreen),
        ("confirm(level: physical)", Decision::ConfirmPhysical),
    ] {
        let source = format!("rule \"r\" {{ when tool == \"t\" then {effect} }}");
        assert_eq!(decide(&source, &req, &env), want, "{effect}");
    }
    assert_eq!(decide("", &req, &env), Decision::Allow);
    assert_eq!(decide(" // nada\n", &req, &env), Decision::Allow);
}

#[test]
fn recusados() {
    let rule = |condition: &str, effect: &str| {
        format!("rule \"r\" {{\nwhen {condition}\nthen {effect} }}")
    };
    let ok = r#"tool == "t""#;
    let long = "a".repeat(MAX_STRING + 1);
    let deep = |n| format!("{}{ok}{}", "(".repeat(n), ")".repeat(n));
    assert!(compile(&rule(&deep(MAX_NESTING), "deny")).is_ok());
    let cases = [
        rule(ok, "permit"),
        rule(ok, "allow"),
        rule(ok, "confirm(level: none)"),
        rule(ok, "confirm(level: screen, level: physical)"),
        rule(ok, "confirm(show: [])"),
        rule(ok, "confirm(cor: \"x\")"),
        rule(ok, "confirm(warn: \"a\u{202e}b\")"),
        rule(ok, "confirm(warn: \"a\nb\")"),
        rule(ok, &format!("confirm(warn: \"{long}\")")),
        rule("", "deny"),
        rule("tool", "deny"),
        rule("tool < \"t\"", "deny"),
        rule("tool.risk == R5", "deny"),
        rule("taint < USER", "deny"),
        rule("taint == OUTRA", "deny"),
        rule("x == y", "deny"),
        rule("x < \"1\"", "deny"),
        rule("x == 1.", "deny"),
        rule("x == 1234567890123456789", "deny"),
        rule("x in []", "deny"),
        rule("x in usuario.lista", "deny"),
        rule("Arg == 1", "deny"),
        rule("arg(\"a b\") == 1", "deny"),
        rule("when == 1", "deny"),
        rule("rate(week) > 1", "deny"),
        rule("rate(hour) > -1", "deny"),
        rule("rate(hour) > 1.5", "deny"),
        rule("f(x)", "deny"),
        rule(&deep(MAX_NESTING + 1), "deny"),
        rule(&format!("{}{ok}", "not ".repeat(MAX_NESTING + 1)), "deny"),
        format!("{}{}", rule(ok, "deny"), rule(ok, "deny")),
        String::from("rule \"\" { when tool == \"t\" then deny }"),
        String::from("rule \"r\" { when tool == \"t\" then deny"),
        String::from("rule \"r"),
        " ".repeat(MAX_SOURCE + 1),
    ];
    for source in cases {
        assert!(compile(&source).is_err(), "{source}");
    }
    let error = compile("// um\n\nrule \"r\" {\n  when ;\n}").unwrap_err();
    assert_eq!(error.line, 4);
}

/// Gerador determinístico (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    fn condition(&mut self, depth: usize) -> String {
        const ATOMS: [&str; 10] = [
            r#"tool == "a""#,
            r#"tool in ["b"]"#,
            "tool.risk >= R2",
            "EXTERNAL in taint",
            "x.taint == LOCAL",
            r#"x == "v""#,
            "x.domain in user.l",
            "y > 2",
            "rate(hour) >= 2",
            "z == true",
        ];
        match if depth < 3 { self.below(6) } else { 5 } {
            0 => format!("not ({})", self.condition(depth + 1)),
            1 => format!(
                "({} and {})",
                self.condition(depth + 1),
                self.condition(depth + 1)
            ),
            2 => format!(
                "({} or {})",
                self.condition(depth + 1),
                self.condition(depth + 1)
            ),
            _ => self.pick(&ATOMS).into(),
        }
    }

    fn rules(&mut self, prefix: &str) -> String {
        let mut out = String::new();
        for i in 0..self.below(4) {
            let condition = self.condition(0);
            let effect = self.pick(&["deny", "confirm", "confirm(level: screen)"]);
            writeln!(
                out,
                "rule \"{prefix}{i}\" {{ when {condition} then {effect} }}"
            )
            .unwrap();
        }
        out
    }
}

/// Aceite da T-834: acrescentar regra nunca afrouxa. Também: juntar dois
/// textos decide o mesmo que ficar com o mais severo dos dois.
#[test]
fn acrescentar_regra_nunca_afrouxa() {
    let mut rng = Rng(0x0834);
    let mut seen = [0; 4];
    for _ in 0..5000 {
        let (old, new) = (rng.rules("a"), rng.rules("b"));
        let tool = rng.pick(&["a", "b", "c"]);
        let labels = |rng: &mut Rng| {
            [Labels::USER, Labels::LOCAL, Labels::EXTERNAL, Labels::NONE][rng.below(4)]
        };
        let mut args = Vec::new();
        if rng.below(2) == 0 {
            let value = rng.pick(&["v", "w", "a@b.com", "https://c.com/"]);
            args.push(text("x", value, labels(&mut rng)));
        }
        if rng.below(2) == 0 {
            args.push(Arg {
                name: "y",
                value: Value::Number(Number {
                    mantissa: i64::try_from(rng.below(5)).unwrap(),
                    scale: 0,
                }),
                labels: labels(&mut rng),
            });
        }
        let mut req = request(tool, Risk::ALL[rng.below(5)], &args);
        req.context = labels(&mut rng);
        let env = World {
            lists: Vec::from([("l", Vec::from(["b.com"]))]),
            broken: rng.below(4) == 0,
            rate: (rng.below(4) != 0).then_some(2),
        };
        let before = decide(&old, &req, &env);
        let both = decide(&format!("{old}{new}"), &req, &env);
        assert!(both >= before, "{old}{new}");
        assert_eq!(both, before.max(decide(&new, &req, &env)), "{old}{new}");
        seen[both as usize] += 1;
    }
    assert!(seen.iter().all(|&n| n > 100), "{seen:?}");
}

/// Bytes estragados nunca derrubam o carregador nem o avaliador.
#[test]
fn binario_estragado() {
    let good = compile(&format!("{SDD}{SAIDA}")).unwrap();
    let args = [text("url", "https://a.com", Labels::USER)];
    let req = request("web.fetch", Risk::R2, &args);
    let env = World::default();
    let check = |bytes: &[u8]| {
        if let Ok(policy) = Policy::load(bytes) {
            let _ = policy.evaluate(&req, &env);
        }
    };
    for len in 0..good.len() {
        assert!(Policy::load(&good[..len]).is_err());
    }
    for at in 0..good.len() {
        for bit in 0..8 {
            let mut bad = good.clone();
            bad[at] ^= 1 << bit;
            check(&bad);
        }
    }
    let mut extra = good.clone();
    extra.push(0);
    assert!(Policy::load(&extra).is_err());
}

/// O pior caso de pilha do compilador cabe na do avaliador.
#[test]
fn pilha_no_pior_caso() {
    let mut condition = String::from(r#"tool == "t""#);
    for _ in 0..MAX_NESTING {
        condition = format!(r#"tool == "t" or tool == "t" and ({condition})"#);
    }
    assert!(holds(
        &condition,
        &request("t", Risk::R0, &[]),
        &World::default()
    ));
}

#[test]
fn etiquetas_do_byte_do_contrato() {
    let all = [
        Labels::USER,
        Labels::SYSTEM,
        Labels::LOCAL,
        Labels::EXTERNAL,
        Labels::AI,
    ];
    for (i, label) in all.into_iter().enumerate() {
        assert_eq!(Labels::from_bits(1 << i), Some(label));
    }
    assert_eq!(Labels::from_bits(0), Some(Labels::NONE));
    assert_eq!(Labels::from_bits(32), None);
}
