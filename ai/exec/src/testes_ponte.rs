//! O corpo de cada chamada contra o `policyd` de verdade, e a volta.

use std::string::ToString;
use std::vec::Vec;

use catalogo::{FERRAMENTAS, Ferramenta, ferramenta};
use oidl_rt::Writer;
use ojson::Number;
use ops::{ArgValue, Data, Labels, StepArg, Value};
use policyd::user::User;
use policyd::{Audit, Core, Denial, Outcome, Record, Step, factory};

use crate::ponte::{Pagina, Ponte, Retorno, codifica, data_texto, erro};

struct SemRegistro;

impl Audit for SemRegistro {
    fn record(&mut self, _: &Record<'_>) -> bool {
        true
    }
}

fn texto(nome: &'static str, t: &str, de: Labels) -> StepArg<'static> {
    let value = ArgValue::Value(Value::text(t, de));
    StepArg { name: nome, value }
}

fn argumentos(f: &Ferramenta, de: Labels) -> Vec<StepArg<'static>> {
    let do_plano = f.params.iter().filter(|p| p.do_plano());
    do_plano
        .map(|p| match (p.nome, &p.tipo) {
            ("mode", _) => texto("mode", "Task", de),
            ("url", _) => texto("url", "https://exemplo.com/a", de),
            (n, catalogo::Tipo::Texto(_)) => texto(n, "a.txt", de),
            (n, catalogo::Tipo::Bool) => StepArg {
                name: n,
                value: ArgValue::Value(Value::bool(true, de)),
            },
            (n, _) => StepArg {
                name: n,
                value: ArgValue::Value(Value::number(Number::int(3), de)),
            },
        })
        .collect()
}

fn decide(f: &Ferramenta, args: &[StepArg<'_>], contexto: Labels) -> Result<Outcome, Denial> {
    let c = codifica(f, args, contexto, 0).unwrap();
    let passo = Step {
        caller: 7,
        request: 1,
        tool: f.nome,
        args: &c.corpo,
        labels: &c.etiquetas,
        context: contexto.bits(),
    };
    Core::new(factory()).authorize(1, &passo, 9, &User::NONE, &mut SemRegistro)
}

#[test]
fn o_policyd_le_a_chamada_de_toda_ferramenta() {
    for f in catalogo::do_plano() {
        let r = decide(f, &argumentos(f, Labels::USER), Labels::USER);
        assert!(!matches!(r, Err(Denial::BadArgs)), "{}: {r:?}", f.nome);
    }
}

#[test]
fn a_origem_de_cada_argumento_chega_ao_policyd() {
    let f = ferramenta("files.trash").unwrap();
    let r = |arg, contexto| decide(f, &argumentos(f, arg), contexto);
    assert_eq!(r(Labels::USER, Labels::USER), Ok(Outcome::Granted(9)));
    assert_eq!(r(Labels::EXTERNAL, Labels::USER), Ok(Outcome::Confirm(9)));
    assert_eq!(r(Labels::USER, Labels::EXTERNAL), Ok(Outcome::Confirm(9)));
    // O dado gravado leva a origem do passo inteiro.
    let f = ferramenta("files.write").unwrap();
    let args = [
        texto("path", "a.txt", Labels::USER),
        texto("text", "x", Labels::EXTERNAL),
    ];
    let c = codifica(f, &args, Labels::USER.union(Labels::EXTERNAL), 0).unwrap();
    assert_eq!(c.corpo[8], 9);
    assert_eq!(c.etiquetas, [1, 8]);
}

#[test]
fn argumento_fora_do_contrato_nao_vira_chamada() {
    let grande = "a".repeat(1025);
    for (f, nome, valor) in [
        ("files.trash", "path", grande.as_str()),
        ("ui.mode", "mode", "Alerta"),
        ("files.trash", "outro", "a.txt"),
    ] {
        let args = [texto(nome, valor, Labels::USER)];
        let f = ferramenta(f).unwrap();
        assert!(codifica(f, &args, Labels::USER, 0).is_err(), "{}", f.nome);
    }
    for n in [
        Number::int(-1),
        Number {
            mantissa: 15,
            scale: 1,
        },
    ] {
        let value = ArgValue::Value(Value::number(n, Labels::USER));
        let args = [StepArg { name: "id", value }];
        let f = ferramenta("memory.forget").unwrap();
        assert!(codifica(f, &args, Labels::USER, 0).is_err());
    }
}

fn confere(corpo: &str, tem_hoje: bool) -> Result<(), String> {
    let ponte = Ponte::nova();
    let fonte = format!("plan \"t\" {{ {corpo} }}");
    let plano = ops::load(fonte.as_bytes(), ponte.catalogo()).map_err(|e| e.to_string())?;
    ponte.confere(&plano, tem_hoje).map_err(|e| e.to_string())
}

#[test]
fn o_escrito_no_plano_e_conferido_antes_de_rodar() {
    assert_eq!(
        confere("ui.mode(\"Task\") memory.forget(id: 3)", false),
        Ok(())
    );
    for (ruim, motivo) in [
        ("ui.mode(mode: \"Tarefa\")", "Rest, Conversation, Task"),
        ("if true { memory.forget(1.5) }", "fora da faixa"),
        ("for x in [1] { memory.forget(id: -1) }", "fora da faixa"),
        ("let a = today()", "today()"),
        (
            "if today() > date(\"2026-01-01\") { status.get() }",
            "today()",
        ),
    ] {
        let e = confere(ruim, false).unwrap_err();
        assert!(e.contains(motivo), "{ruim}: {e}");
    }
    assert_eq!(confere("let a = today()", true), Ok(()));
    let longo = format!("files.trash(\"{}\")", "a".repeat(1025));
    assert!(confere(&longo, true).is_err());
}

/// Uma página de `files.list`: a lista, as entradas e os nomes na cauda, em
/// pré-ordem.
fn entradas(itens: &[(&str, u8)], proximo: u64) -> Vec<u8> {
    let mut b = [0u8; 4032];
    let mut w = Writer::new(&mut b, 16).unwrap();
    // name (8), kind (1), size (8), modified (8), origin (1): 40 com o resto.
    let regiao = w.vec(itens.len(), 40, 8).unwrap();
    for (i, (nome, origem)) in itens.iter().enumerate() {
        w.seek(regiao + i * 40);
        w.string(nome, 255).unwrap();
        w.u8(0).unwrap();
        w.u64(10).unwrap();
        w.i64(1_798_156_800_000_000_000 + 61 * 60_000_000_000)
            .unwrap();
        w.u8(*origem).unwrap();
    }
    w.seek(8);
    w.u64(proximo).unwrap();
    let n = w.finish();
    b[..n].to_vec()
}

#[test]
fn uma_lista_em_paginas_vira_um_valor_com_a_origem_de_cada_item() {
    let ponte = Ponte::nova();
    let mut r = Retorno::novo(&ponte, ferramenta("files.list").unwrap());
    let p1 = entradas(&[("a", 1), ("b", 4)], 7);
    assert_eq!(r.pagina(&p1), Some(Pagina::Segue(7)));
    assert_eq!(r.pagina(&entradas(&[("c", 0)], 0)), Some(Pagina::Fim));
    let v = r.valor().unwrap();
    let lista = v.child(0).unwrap();
    let nome = |i| lista.child(i).unwrap().child(0).unwrap();
    assert_eq!(nome(2).data(), &Data::Text("c".into()));
    // Sem etiqueta gravada, é de fora.
    assert!(nome(2).labels().contains(Labels::EXTERNAL));
    let item = lista.child(0).unwrap();
    let Data::Record(tipo, _) = item.data() else {
        panic!("{item:?}");
    };
    let nomes: Vec<_> = tipo.fields.iter().map(|f| f.0).collect();
    assert_eq!(nomes, ["name", "kind", "size", "modified", "modified_time"]);
    assert_eq!(item.child(1).unwrap().data(), &Data::Text("File".into()));
    assert_eq!(
        item.child(4).unwrap().data(),
        &Data::Text("01:01 UTC".into())
    );
    let Data::Date(dia) = item.child(3).unwrap().data().clone() else {
        panic!("{item:?}");
    };
    assert_eq!(data_texto(dia), "2026-12-25");
}

#[test]
fn um_texto_em_trechos_vira_um_so() {
    let trecho = |t: &str, proximo: u64, origem: u8| {
        let mut b = [0u8; 4032];
        let mut w = Writer::new(&mut b, 24).unwrap();
        w.string(t, 3072).unwrap();
        w.u64(proximo).unwrap();
        w.u8(origem).unwrap();
        let n = w.finish();
        b[..n].to_vec()
    };
    let ponte = Ponte::nova();
    let f = ferramenta("files.read").unwrap();
    let mut r = Retorno::novo(&ponte, f);
    assert_eq!(r.pagina(&trecho("um ", 3, 4)), Some(Pagina::Segue(3)));
    assert_eq!(r.pagina(&trecho("dois", 0, 8)), Some(Pagina::Fim));
    let v = r.valor().unwrap();
    assert_eq!(v.child(0).unwrap().data(), &Data::Text("um dois".into()));
    assert_eq!(v.labels(), Labels::LOCAL.union(Labels::EXTERNAL));

    let mut r = Retorno::novo(&ponte, f);
    let cheio = trecho(&"a".repeat(3072), 1, 4);
    let ultima = (0..100)
        .map_while(|_| r.pagina(&cheio))
        .find(|p| *p != Pagina::Segue(1));
    assert_eq!(ultima, Some(Pagina::Demais));
}

#[test]
fn resposta_fora_do_contrato_nao_vira_valor() {
    let ponte = Ponte::nova();
    let f = ferramenta("files.list").unwrap();
    let boa = entradas(&[("a", 1)], 0);
    let mut sobra = boa.clone();
    sobra.extend([0; 8]);
    let mut tipo_novo = boa.clone();
    // O `kind` da primeira entrada: só há 0 e 1.
    tipo_novo[16 + 8] = 9;
    for ruim in [&[][..], &boa[..boa.len() - 8], &sobra, &tipo_novo] {
        assert_eq!(Retorno::novo(&ponte, f).pagina(ruim), None);
    }
    assert_eq!(
        erro(f, &[1, 0, 0, 0, 0, 0, 0, 0]).unwrap(),
        "não encontrado"
    );
    assert_eq!(erro(f, &[99, 0, 0, 0, 0, 0, 0, 0]), None);
}

#[test]
fn todo_erro_do_catalogo_tem_um_motivo_escrito() {
    for f in FERRAMENTAS {
        let catalogo::Tipo::Enum { valores, .. } = &f.erro else {
            panic!("{}", f.nome);
        };
        for (nome, _) in *valores {
            assert!(!crate::ponte::motivo(nome).is_empty(), "{nome}");
        }
    }
}

#[test]
fn datas_no_calendario() {
    for t in [
        "1970-01-01",
        "2000-02-29",
        "2026-12-31",
        "1969-12-31",
        "2100-03-01",
    ] {
        assert_eq!(data_texto(ops::parse_date(t).unwrap()), t);
    }
}

/// Os planos do cenário do QEMU são o que o cenário acha que são.
#[test]
fn os_planos_do_roteiro_de_teste_passam_fora_o_errado() {
    let ponte = Ponte::nova();
    let mut planos = 0;
    for regra in include_str!("../../oie-roteiro/roteiro-exec.txt")
        .split("\nse ")
        .skip(1)
    {
        let dito: String = regra
            .lines()
            .filter_map(|l| l.strip_prefix("diga "))
            .collect();
        let dito = dito.replace("\\n", "\n");
        if let Some(plano) = dito.strip_prefix("plano alta\n").filter(|p| !p.is_empty()) {
            let r = ops::load(plano.as_bytes(), ponte.catalogo())
                .and_then(|p| ponte.confere(&p, false));
            assert_eq!(r.is_ok(), !plano.contains("inventada"), "{plano}: {r:?}");
            planos += 1;
        }
    }
    assert_eq!(planos, 8);
}
