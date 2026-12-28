use std::string::String;
use std::vec::Vec;

use ai_exec::ponte::Ponte;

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
        (
            "Pare de gravar nossas conversas.",
            "memory.recording(on: false)",
        ),
        ("volte a gravar as conversas", "memory.recording(on: true)"),
        (
            "guarde as conversas só por 30 dias",
            "memory.retention(days: 30)",
        ),
        (
            "keep my conversations for 7 days",
            "memory.retention(days: 7)",
        ),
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

#[test]
fn apagar_de_vez_e_so_por_comando() {
    for (texto, caminho) in [
        ("apague de vez o arquivo a.txt", "a.txt"),
        (
            "Exclua definitivamente antiga/velho.txt.",
            "antiga/velho.txt",
        ),
        ("apague o arquivo a.txt para sempre", "a.txt"),
        ("apague de vez a pasta antiga", "antiga"),
        ("permanently delete notes.txt", "notes.txt"),
        ("delete the file notes.txt for good", "notes.txt"),
    ] {
        let p = plano(texto);
        assert!(p.contains("files.delete_forever"), "{texto}: {p}");
        assert!(p.contains(&std::format!("\"{caminho}\"")), "{texto}: {p}");
    }
    let r = Roteador::novo().unwrap();
    for texto in [
        "jogue fora o a.txt",
        "apague de vez o contrato velho",
        "apague de vez o a.txt e o b.txt",
    ] {
        let destino = r.roteia(texto);
        assert!(
            !matches!(&destino, Destino::Plano(p) if p.contains("delete_forever")),
            "{texto}: {destino:?}"
        );
    }
}

#[test]
fn desfazer_nao_e_um_plano() {
    let roteador = Roteador::novo().unwrap();
    for texto in [
        "desfazer",
        "Desfaça isso.",
        "desfaz a última ação",
        "desfazer o que você fez",
        "undo",
        "undo the last change",
    ] {
        assert_eq!(roteador.roteia(texto), Destino::Desfazer, "{texto}");
    }
    assert_ne!(roteador.roteia("desfaça a mala"), Destino::Desfazer);
}

/// Os planos da gramática passam pela mesma conferência que o `ai-exec` faz.
#[test]
fn todo_plano_passa_na_checagem() {
    let ponte = Ponte::nova();
    let mut vistos = 0;
    // Cada bloco do arquivo, com a captura trocada por um valor.
    for bloco in COMANDOS.split("\n[").skip(1) {
        let fonte: String = bloco
            .lines()
            .skip(1)
            .filter(|l| !l.starts_with('>') && !l.starts_with('#'))
            .flat_map(|l| [l, "\n"])
            .collect();
        if fonte.trim_end() == "!desfazer" {
            continue;
        }
        // Num texto, `{n}` é uma conta (`calc.eval`); solto, um número.
        let fonte = fonte
            .replace("{x}", "a.txt")
            .replace("\"{n}\"", "\"1+1\"")
            .replace("{n}", "30");
        let plano = ops::load(fonte.as_bytes(), ponte.catalogo());
        let conferido = plano.and_then(|p| ponte.confere(&p, true));
        if let Err(e) = conferido {
            panic!("{fonte}: {e}");
        }
        vistos += 1;
    }
    assert!(vistos >= 12, "{vistos}");
}
