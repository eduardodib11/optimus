//! Todo cartão tem de passar no validador do `cockpit`.

use std::string::ToString;
use std::vec::Vec;

use oai::anel::Confianca;
use ohud::{Body, Cell, Data as Dados, Spec, validate};
use ojson::Number;
use ops::{Data, Labels, Record, SCHEMAS, Type, Value};

use crate::painel::{Cartao, aviso, pergunta, por_extenso, resposta};

const DE: Labels = Labels::LOCAL;

fn t(s: &str) -> Value {
    Value::text(s, DE)
}

fn n(mantissa: i64, scale: u8) -> Value {
    Value::number(Number { mantissa, scale }, DE)
}

fn lista(v: Vec<Value>) -> Value {
    Value::list(v, DE)
}

fn valida(json: &str) -> Spec {
    validate(json.as_bytes()).unwrap_or_else(|e| panic!("{e:?}\n{json:.400}"))
}

/// Os painéis de resultado de um `ui.show`.
fn mostra(painel: &str, v: &Value) -> Vec<ohud::Panel> {
    let mut c = Cartao::novo(3);
    c.plano("t", Confianca::Nenhuma);
    c.mostra(painel, v);
    let spec = valida(&c.spec());
    spec.panels.into_iter().skip(1).collect()
}

static ARQUIVO: Record = Record {
    name: "registro",
    fields: &[("name", Type::Text), ("size", Type::Number)],
};
static ENTRADAS: Record = Record {
    name: "registro",
    fields: &[("entries", Type::List(&Type::Record(&ARQUIVO)))],
};

fn arquivo(nome: &str, tamanho: i64) -> Value {
    Value::record(&ARQUIVO, Vec::from([t(nome), n(tamanho, 0)]), DE)
}

#[test]
fn cada_forma_de_valor_tem_o_seu_painel() {
    let p = mostra("total", &n(-125, 1));
    let Body::Metric { label, .. } = &p[0].body else {
        panic!("{p:?}")
    };
    assert_eq!(label, "total");

    // Um registro com uma lista só é a própria lista, em tabela.
    let v = lista(Vec::from([arquivo("a", 1), arquivo("b", 2)]));
    let v = Value::record(&ENTRADAS, Vec::from([v]), DE);
    let p = mostra("arquivos", &v);
    assert_eq!((p.len(), p[0].title.as_deref()), (1, Some("arquivos")));
    let Body::Table(Dados::Inline(linhas)) = &p[0].body else {
        panic!("{p:?}")
    };
    assert_eq!(linhas.columns, ["nome", "tamanho"]);
    assert_eq!(linhas.rows[1][0], Cell::Text("b".to_string()));

    // `texto`, `lista` e `tabela` dizem a forma, não o título.
    let p = mostra("lista", &lista(Vec::from([t("a"), t("b")])));
    assert!(matches!(&p[0].body, Body::List { items, .. } if items.len() == 2));
    assert_eq!(p[0].title, None);

    // O esquema `Resumo`: os campos simples e cada lista.
    let resumo = Value::record(
        &SCHEMAS[0],
        Vec::from([t("curto"), lista(Vec::from([t("p")])), lista(Vec::new())]),
        DE,
    );
    let titulos: Vec<_> = mostra("resumo", &resumo)
        .iter()
        .map(|p| p.title.clone().unwrap())
        .collect();
    assert_eq!(titulos, ["resumo", "resumo: pontos", "resumo: urgentes"]);

    // O esquema `Tabela`, com uma linha curta.
    let tabela = Value::record(
        &SCHEMAS[4],
        Vec::from([
            lista(Vec::from([t("x"), t("y")])),
            lista(Vec::from([lista(Vec::from([t("1")]))])),
        ]),
        DE,
    );
    let p = mostra("tabela", &tabela);
    let Body::Table(Dados::Inline(linhas)) = &p[0].body else {
        panic!("{p:?}")
    };
    assert_eq!(linhas.rows[0], [Cell::Text("1".to_string()), Cell::Empty]);
}

#[test]
fn conteudo_de_fora_e_marcado() {
    for painel in ["texto", "página"] {
        let p = mostra(painel, &Value::text("oi", Labels::EXTERNAL));
        assert!(p[0].title.as_ref().unwrap().contains("conteúdo de fora"));
    }
}

#[test]
fn o_cartao_conta_os_passos_e_o_fim() {
    let mut c = Cartao::novo(3);
    assert!(!c.tem_plano());
    c.plano("apagar \"a\"", Confianca::Media);
    c.passo("Move um arquivo");
    c.situacao("falhou: não encontrado");
    let spec = valida(&c.spec());
    assert_eq!(
        (spec.id.as_str(), spec.title.as_str()),
        ("tarefa-3", "apagar \"a\"")
    );
    assert!(matches!(spec.panels[0].body, Body::Progress { .. }));
    c.fecha(false, "Não concluí: não encontrado");
    let json = c.spec();
    valida(&json);
    for parte in [
        "falhou: não encontrado",
        "Não concluí",
        "Autoavaliação do modelo: média",
    ] {
        assert!(json.contains(parte), "{parte}");
    }
}

/// xorshift64*, para os casos ao acaso.
struct Acaso(u64);

impl Acaso {
    fn abaixo(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        usize::try_from(self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33).unwrap() % n
    }

    fn texto(&mut self) -> String {
        const RUIM: [char; 12] = [
            '"', '\\', '\n', '\t', '\0', '\u{7f}', '\u{85}', '\u{202e}', '\u{2028}', '\u{feff}',
            'é', '😀',
        ];
        let tamanho = [0, 1, 30, 600, 5000, 20_000][self.abaixo(6)];
        (0..tamanho)
            .map(|_| match self.abaixo(16) {
                i if i < RUIM.len() => RUIM[i],
                _ => 'a',
            })
            .collect()
    }

    fn valor(&mut self, fundo: usize) -> Value {
        let itens = [0, 1, 5, 256][self.abaixo(4)];
        match self.abaixo(if fundo == 0 { 4 } else { 7 }) {
            0 => t(&self.texto()),
            1 => n(
                [0, -7, i64::MIN, i64::MAX][self.abaixo(4)],
                [0, 3, 18][self.abaixo(3)],
            ),
            2 => Value::bool(true, DE),
            3 => Value::date(20_000, DE),
            4 => {
                let itens = if fundo > 1 { itens.min(5) } else { itens };
                lista((0..itens).map(|_| t(&self.texto())).collect())
            }
            5 => lista(
                (0..itens)
                    .map(|i| arquivo(&"\"".repeat(i), i64::MAX))
                    .collect(),
            ),
            _ => {
                let campos = Vec::from([
                    t(&self.texto()),
                    lista(Vec::from([t(&self.texto())])),
                    lista(Vec::new()),
                ]);
                Value::record(&SCHEMAS[0], campos, DE)
            }
        }
    }
}

#[test]
fn nenhum_valor_quebra_o_cartao() {
    let mut a = Acaso(0x0841);
    for caso in 0..200 {
        let mut c = Cartao::novo(u32::MAX);
        c.plano(&a.texto(), Confianca::Baixa);
        for _ in 0..a.abaixo(60) {
            c.passo(&a.texto());
            c.situacao(&a.texto());
        }
        for _ in 0..a.abaixo(40) {
            let v = a.valor(2);
            c.mostra(&a.texto(), &v);
        }
        if a.abaixo(2) == 0 {
            c.fecha(true, &a.texto());
        }
        let json = c.spec();
        assert!(json.len() <= 64 * 1024, "caso {caso}: {}", json.len());
        valida(&json);
        valida(&pergunta("pergunta-1-1", &a.texto(), true));
        valida(&aviso("ai-exec", "Aviso", &a.texto()));
    }
}

#[test]
fn a_resposta_da_pergunta_e_estrita() {
    assert_eq!(resposta(br#"{"resposta":"Sim"}"#), Some(true));
    assert_eq!(resposta("{\"resposta\": \"Não\"}".as_bytes()), Some(false));
    for ruim in [
        r#"{"resposta":"Talvez"}"#,
        r#"{"outra":"Sim"}"#,
        r#"{"resposta":"Sim","x":"Sim"}"#,
        r#"{"resposta":true}"#,
        "{}",
        "",
    ] {
        assert_eq!(resposta(ruim.as_bytes()), None, "{ruim}");
    }
}

#[test]
fn por_extenso_respeita_o_teto() {
    let v = lista((0..256).map(|_| t(&"é".repeat(1000))).collect());
    assert!(por_extenso(&v, 1000).len() <= 1001);
    let v = lista(Vec::from([arquivo("a", 1), arquivo("b", 25)]));
    assert_eq!(
        por_extenso(&v, 100),
        "nome: a; tamanho: 1\nnome: b; tamanho: 25"
    );
    assert!(matches!(v.data(), Data::List(_)));
}
