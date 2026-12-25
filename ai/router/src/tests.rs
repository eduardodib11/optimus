use std::boxed::Box;
use std::string::String;
use std::vec::Vec;

use catalogo::{FERRAMENTAS, Papel as Quem, Tipo};
use ops::{Labels, Origin, Param, Record, Ret, Tool, Type};

use super::*;

const TESTE: &str = include_str!("../../../data/router/teste.tsv");

fn plano(texto: &str) -> String {
    match Roteador::novo().unwrap().roteia(texto) {
        Destino::Plano(p) => p,
        outro => panic!("{texto}: {outro:?}"),
    }
}

#[test]
fn comandos_em_portugues_e_ingles() {
    for (texto, ferramenta) in [
        ("Quanta memória está livre?", "status.get"),
        ("how much memory is free?", "status.get"),
        ("Como está o sistema?", "status.get"),
        ("Que horas são?", "time.now"),
        ("what time is it", "time.now"),
        ("quanto é 2 * (3 + 4)?", "calc.eval"),
        ("Liste meus arquivos", "files.list"),
        ("procure o arquivo contrato", "files.search"),
        ("Leia o arquivo Notas.txt.", "files.read"),
        ("mova o arquivo velho.txt para a lixeira", "files.trash"),
        ("restaure o arquivo velho.txt da lixeira", "files.restore"),
        ("o que você sabe sobre mim?", "memory.list"),
    ] {
        assert!(
            plano(texto).contains(ferramenta),
            "{texto}: {}",
            plano(texto)
        );
    }
}

#[test]
fn a_captura_guarda_o_texto_original() {
    assert!(plano("Leia o arquivo Relatório Final.txt").contains("\"Relatório Final.txt\""));
    assert!(plano("leia o arquivo \"a.txt\"").contains("\"a.txt\""));
    assert!(plano("mova o arquivo x.txt para a lixeira").contains("path: \"x.txt\""));
    // Aspas e barras não escapam do texto do plano.
    let p = plano(r#"leia o arquivo a")files.trash("b\"#);
    assert!(p.contains(r#"path: "a\")files.trash(\"b\\""#), "{p}");
    // O marcador escrito pelo usuário não é trocado de novo.
    assert!(plano("apague o arquivo {n}.txt").contains("path: \"{n}.txt\""));
    assert!(plano("restore the file a.txt from the trash").contains("path: \"a.txt\""));
    assert!(plano("leia o arquivo \"ata e anexos\"").contains("\"ata e anexos\""));
}

#[test]
fn o_que_nao_e_comando_vai_ao_classificador() {
    let r = Roteador::novo().unwrap();
    for texto in [
        "quanto é a taxa de juros?",
        "leia o arquivo a\u{202e}txt",
        "apague o arquivo x e depois mande um resumo",
        "leia o arquivo contrato.pdf e resuma",
        "leia o arquivo a.txt e o b.txt",
        "delete the file a.txt please",
        "leia o arquivo \"a\" e \"b\"",
        "",
    ] {
        assert!(!matches!(r.roteia(texto), Destino::Plano(_)), "{texto:?}");
    }
    let longo = std::format!("leia o arquivo {}", "a".repeat(2000));
    assert_eq!(r.roteia(&longo), Destino::Planejar);
}

#[test]
fn na_duvida_planeja() {
    let zeros = {
        let mut m = Vec::from(*classificador::MAGIA);
        m.resize(classificador::TAMANHO, 0);
        m
    };
    let m = classificador::Modelo::le(&zeros).unwrap();
    assert!(!m.conversa("bom dia"));
    assert!(classificador::Modelo::le(&zeros[1..]).is_none());
}

#[test]
fn acerto_no_conjunto_separado() {
    let m = classificador::Modelo::le(PESOS).unwrap();
    let casos: Vec<(bool, &str)> = TESTE
        .lines()
        .map(|l| l.split_once('\t').unwrap())
        .map(|(c, t)| (c == "conversa", t))
        .collect();
    let certos = casos.iter().filter(|(c, t)| m.conversa(t) == *c).count();
    assert!(certos * 100 >= casos.len() * 80, "{certos}/{}", casos.len());
    // O erro que custa é tratar uma tarefa como conversa.
    let tarefas = casos.iter().filter(|(c, _)| !c);
    let perdidas = tarefas.clone().filter(|(_, t)| m.conversa(t)).count();
    assert!(perdidas * 100 <= tarefas.count() * 10, "{perdidas}");
}

/// O tipo do catálogo como o plano o vê. A ponte de verdade é do `ai-exec`
/// (T-841); aqui ela só confere que os planos da gramática têm os nomes e os
/// argumentos das ferramentas.
fn tipo(t: &'static Tipo) -> Type {
    match t {
        Tipo::Texto(_) | Tipo::Enum { .. } => Type::Text,
        Tipo::Bool => Type::Bool,
        Tipo::Data => Type::Date,
        Tipo::Lista(t, _) => Type::List(Box::leak(Box::new(tipo(t)))),
        Tipo::Registro(campos) => Type::Record(Box::leak(Box::new(Record {
            name: "Registro",
            fields: Vec::leak(campos.iter().map(|(n, t)| (*n, tipo(t))).collect()),
        }))),
        _ => Type::Number,
    }
}

#[test]
fn todo_plano_passa_na_checagem() {
    let ferramentas: Vec<Tool> = FERRAMENTAS
        .iter()
        .map(|f| Tool {
            name: f.nome,
            params: Vec::leak(
                f.params
                    .iter()
                    .filter(|p| p.papel == Quem::Plano)
                    .map(|p| (p.nome, Param::Value(tipo(&p.tipo))))
                    .collect(),
            ),
            ret: match &f.saida {
                Tipo::Vazio => Ret::Nothing,
                t => Ret::Value(tipo(t)),
            },
            origin: Origin::Fixed(Labels::default()),
            effect: false,
        })
        .collect();
    let mut vistos = 0;
    // Cada bloco do arquivo, com a captura trocada por um valor.
    for bloco in COMANDOS.split("\n[").skip(1) {
        let fonte: String = bloco
            .lines()
            .skip(1)
            .filter(|l| !l.starts_with('>') && !l.starts_with('#'))
            .flat_map(|l| [l, "\n"])
            .collect();
        let fonte = fonte.replace("{x}", "a.txt").replace("{n}", "1+1");
        if let Err(e) = ops::load(fonte.as_bytes(), &ferramentas) {
            panic!("{fonte}: {e:?}");
        }
        vistos += 1;
    }
    assert!(vistos >= 12, "{vistos}");
}
