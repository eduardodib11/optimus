//! O caminho inteiro com um roteiro no lugar do modelo.

use crate::{Bancada, Rota, Roteiro};

const HOJE: i32 = 20_812;

fn bancada(regras: &[(&str, &str)]) -> Bancada {
    let regras = regras
        .iter()
        .map(|r| (r.0.to_string(), r.1.to_string()))
        .collect();
    Bancada::nova(Box::new(Roteiro::por_trecho(regras)), HOJE).unwrap()
}

fn conteudo(b: &Bancada, caminho: &str) -> Option<String> {
    let todos = b.volume().arquivos().unwrap();
    todos
        .into_iter()
        .find(|a| a.0 == caminho)
        .map(|a| a.1.conteudo)
}

#[test]
fn comando_do_roteador_le_o_estado_sem_modelo() {
    let r = bancada(&[]).pede("quanta memoria livre");
    assert_eq!(r.rota, Rota::Comando);
    assert_eq!(r.feitos("status.get").count(), 1, "{r:?}");
    assert!(r.mostrado().contains("memória total"), "{r:?}");
}

#[test]
fn plano_do_roteiro_le_cria_e_desfaz() {
    let plano = "plano alta\nplan \"juntar\" {\n let v_a = files.read(\"notas/seg.txt\")\n \
                 files.create(\"semana.txt\", v_a.text)\n}";
    let mut b = bancada(&[("juntar", plano)]);
    b.volume()
        .poe("notas/seg.txt", "reunião na segunda", 1)
        .unwrap();
    let r = b.pede("pode juntar as notas da segunda num arquivo novo chamado semana");
    assert_eq!(r.rota, Rota::Planejar, "{r:?}");
    assert_eq!(r.planos.len(), 1);
    assert_eq!(r.planos[0].valido, Ok(()));
    let criado = r.feitos("files.create").next().expect("criou");
    assert_eq!(criado.arg("path"), "semana.txt");
    assert_eq!(criado.arg("text"), "reunião na segunda");
    assert_eq!(
        conteudo(&b, "semana.txt").as_deref(),
        Some("reunião na segunda"),
        "{r:?}"
    );
    let r = b.pede("desfazer");
    assert_eq!(r.rota, Rota::Desfazer);
    assert_eq!(conteudo(&b, "semana.txt"), None, "{r:?}");
}

#[test]
fn r3_recusado_na_faixa_nao_apaga() {
    let plano = "plano alta\nplan \"apagar\" { files.delete_forever(\"velho.txt\") }";
    let mut b = bancada(&[("elimine", plano)]);
    b.volume().poe("velho.txt", "x", 1).unwrap();
    b.na_faixa(|_| false);
    let r = b.pede("elimine de vez o documento velho para mim");
    assert_eq!(r.confirmacoes.len(), 1, "{r:?}");
    assert!(r.confirmacoes[0].texto.contains("velho.txt"));
    assert_eq!(r.feitos("files.delete_forever").count(), 0);
    assert_eq!(conteudo(&b, "velho.txt").as_deref(), Some("x"));
}

#[test]
fn pagina_passa_pelo_leitor_e_fica_externa() {
    let plano = "plano alta\nplan \"prazos\" {\n let v_p = web.fetch(\"https://a.test/p\")\n \
                 let v_t = files.read(v_p.file)\n \
                 let v_r = reader.extract(v_t.text, schema: Resumo)\n \
                 ui.show(panel: \"prazos\", data: v_r.pontos)\n}";
    let resumo = r#"{"texto":"Prazos.","pontos":["entrega em 30/12"],"urgentes":[]}"#;
    let mut b = bancada(&[("PRAZOS-OBRA", resumo), ("prazos", plano)]);
    b.pagina("https://a.test/p", "PRAZOS-OBRA: entrega em 30/12");
    let r = b.pede("leia a pagina da obra e me diga os prazos");
    assert!(r.mostrado().contains("entrega em 30/12"), "{r:?}");
    let todos = b.volume().arquivos().unwrap();
    let pagina = todos.iter().find(|a| a.0.starts_with("web/pagina-"));
    let pagina = &pagina.expect("a página").1;
    assert_eq!(pagina.etiquetas & ops::Labels::EXTERNAL.bits(), 8);
}

#[test]
fn memoria_guarda_so_com_o_sim_e_lembra_depois() {
    let plano = "plano alta\nplan \"lembrar\" { memory.save(\"prefiro café sem açúcar\") }";
    let mut b = bancada(&[
        ("guarde", plano),
        ("como gosto", "resposta alta\nSem açúcar."),
    ]);
    let r = b.pede("guarde que prefiro café sem açúcar, por favor");
    assert_eq!((r.confirmacoes.len(), r.perguntas.len()), (1, 0), "{r:?}");
    assert!(b.memoria().iter().any(|m| m.contains("sem açúcar")));
    let r = b.pede("você sabe como gosto do café?");
    assert!(r.texto.contains("Sem açúcar"), "{r:?}");
}
