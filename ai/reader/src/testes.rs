use alloc::collections::VecDeque;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{format, vec};

use mkmanifest::NeedKind;
use oai::anel::{FIM, Fim, Motivo, TEXTO};
use oai::servidor::Papel;
use oie_roteiro::{Oie, Saida};
use ops::SCHEMAS;

use super::*;

/// Modelo que devolve respostas em fila e guarda o que pediram.
#[derive(Default)]
struct Fila {
    respostas: VecDeque<Result<String, Falha>>,
    dados: Vec<String>,
    colunas: Vec<String>,
}

impl Fila {
    fn com(respostas: &[&str]) -> Self {
        Self {
            respostas: respostas.iter().map(|r| Ok((*r).to_string())).collect(),
            ..Self::default()
        }
    }
}

impl Modelo for Fila {
    fn gerar(&mut self, pedido: &Pedido<'_>) -> Result<String, Falha> {
        self.dados.push(pedido.dado.to_string());
        self.colunas.push(pedido.colunas.to_string());
        self.respostas.pop_front().unwrap_or(Err(Falha::Modelo))
    }
}

/// Um exemplo válido, já na forma canônica, de cada esquema.
const VALIDOS: [&str; 6] = [
    r#"{"texto":"t","pontos":["a","b"],"urgentes":[]}"#,
    r#"{"fatos":["o contrato vence em maio"]}"#,
    r#"{"pessoas":[{"nome":"Ana","email":"ana@x.br","telefone":""}]}"#,
    r#"{"itens":[{"data":"2026-02-28","descricao":"entrega"}]}"#,
    r#"{"colunas":["a","b"],"linhas":[["1","2"],["1","2"]]}"#,
    r#"{"resposta":"em maio","encontrada":true}"#,
];

#[test]
fn os_seis_esquemas_saem_canonicos() {
    for (ordem, json) in VALIDOS.iter().enumerate() {
        let solto = json.replace(',', " ,\n ");
        let mut m = Fila::com(&[&solto]);
        let saida = extrair(&mut m, ordem, "quando?", "um texto").unwrap();
        // Os espaços de fora somem; os de dentro dos textos ficam.
        assert_eq!(saida, *json, "{}", SCHEMAS[ordem].name);
    }
    assert_eq!(
        extrair(&mut Fila::default(), 6, "", "x"),
        Err(Falha::Formato)
    );
}

#[test]
fn fora_do_esquema_tenta_de_novo_e_falha() {
    let ruins = [
        "claro! aqui está",
        "{}",
        r#"{"fatos":"um"}"#,
        r#"{"fatos":[1]}"#,
        r#"{"fatos":[],"extra":1}"#,
        r#"{"fatos":[],"fatos":[]}"#,
        r#"{"fatos":[]} sobra"#,
        r#"{"fatos":["a"#,
        "[]",
        "",
    ];
    for ruim in ruins {
        let mut m = Fila::com(&[ruim, ruim, VALIDOS[1]]);
        assert_eq!(extrair(&mut m, 1, "", "x"), Err(Falha::Formato), "{ruim}");
        assert_eq!(m.dados.len(), 2);
    }
    // A segunda tentativa vale.
    let mut m = Fila::com(&["nada", VALIDOS[1]]);
    assert_eq!(extrair(&mut m, 1, "", "x").unwrap(), VALIDOS[1]);
}

#[test]
fn qualquer_resposta_vira_o_esquema_ou_falha() {
    // Cada byte de cada exemplo trocado por bytes que mexem na gramática.
    for (ordem, json) in VALIDOS.iter().enumerate() {
        for i in 0..json.len() {
            for c in ['"', '{', '}', '[', ']', ',', ':', '\\', 'x', '9'] {
                let mut torto = json.as_bytes().to_vec();
                torto[i] = c as u8;
                let torto = String::from_utf8_lossy(&torto).into_owned();
                let mut m = Fila::com(&[&torto, &torto]);
                let Ok(saida) = extrair(&mut m, ordem, "?", "x") else {
                    continue;
                };
                // A saída é o esquema: relida, sai igual.
                let mut outra = Fila::com(&[&saida]);
                assert_eq!(extrair(&mut outra, ordem, "?", "x").unwrap(), saida);
            }
        }
    }
}

#[test]
fn limites_de_campo_lista_e_data() {
    let longo = "é".repeat(MAX_CAMPO);
    let itens = vec![r#""x""#; MAX_ITENS + 1].join(",");
    let json = format!(r#"{{"texto":"{longo}","pontos":[{itens}],"urgentes":["\u0001\n"]}}"#);
    let saida = extrair(&mut Fila::com(&[&json]), 0, "", "x").unwrap();
    assert!(saida.contains(&format!(r#""texto":"{}","#, "é".repeat(MAX_CAMPO / 2))));
    assert_eq!(
        saida.matches(r#""x""#).count(),
        1,
        "o resumo não repete pontos"
    );
    assert!(saida.ends_with(r#""urgentes":["\u0001\n"]}"#));
    // Uma data que não existe tira só o compromisso dela.
    let datas = r#"{"itens":[{"data":"2026-02-30","descricao":"a"},{"descricao":"b","data":"2028-02-29"}]}"#;
    assert_eq!(
        extrair(&mut Fila::com(&[datas]), 3, "", "x").unwrap(),
        r#"{"itens":[{"data":"2028-02-29","descricao":"b"}]}"#
    );
}

#[test]
fn saida_tem_orcamento() {
    let item = format!(r#""{}""#, "a".repeat(1000));
    let itens: Vec<_> = (0..64)
        .map(|i| item.replace("aaa", &format!("{i:03}")))
        .collect();
    let json = format!(r#"{{"fatos":[{}]}}"#, itens.join(","));
    let saida = extrair(&mut Fila::com(&[&json]), 1, "", "x").unwrap();
    assert!(saida.len() <= MAX_SAIDA && saida.len() > MAX_SAIDA - 2048);
    assert!(saida.ends_with("\"]}"));
}

#[test]
fn uma_lista_grande_nao_cala_as_outras() {
    let pontos: Vec<_> = (0..64)
        .map(|i| format!(r#""{i:03}{}""#, "a".repeat(900)))
        .collect();
    let json = format!(
        r#"{{"texto":"t","pontos":[{}],"urgentes":["vence hoje"]}}"#,
        pontos.join(",")
    );
    let saida = extrair(&mut Fila::com(&[&json]), 0, "", "x").unwrap();
    assert!(saida.len() <= MAX_SAIDA);
    assert!(saida.ends_with(r#""urgentes":["vence hoje"]}"#));
}

#[test]
fn tabela_larga_demais_e_recusada() {
    let colunas = vec![r#""c""#; MAX_ITENS + 1].join(",");
    let json = format!(r#"{{"colunas":[{colunas}],"linhas":[]}}"#);
    let mut m = Fila::com(&[&json, &json]);
    assert_eq!(extrair(&mut m, 4, "", "x"), Err(Falha::Formato));
}

#[test]
fn cabecalho_sem_linhas_cede_ao_da_tabela() {
    let fonte = "linha\n".repeat(BLOCO / 5);
    let prosa = r#"{"colunas":["item"],"linhas":[]}"#;
    let mut m = Fila::com(&[prosa, VALIDOS[4]]);
    assert_eq!(extrair(&mut m, 4, "", &fonte).unwrap(), VALIDOS[4]);
    assert_eq!(m.colunas[1], "");
}

#[test]
fn releitura_que_falha_nao_perde_os_blocos() {
    let um = format!(
        r#"{{"texto":"{}","pontos":["p"],"urgentes":[]}}"#,
        "a".repeat(1500)
    );
    let fonte = "palavra ".repeat(BLOCO / 8 + 10);
    let mut m = Fila::com(&[&um, &um, "ruim", "ruim"]);
    let saida = extrair(&mut m, 0, "", &fonte).unwrap();
    assert!(saida.len() > MAX_CAMPO && saida.ends_with(r#""pontos":["p"],"urgentes":[]}"#));
}

#[test]
fn divide_sem_perder_nem_estourar() {
    let texto = "Um parágrafo com acento: ção.\nOutra linha. E mais.\n\n".repeat(400);
    for max in [4, 5, 100, BLOCO] {
        let mut resto = texto.as_str();
        let mut juntos = String::new();
        while !resto.is_empty() {
            let (bloco, depois) = divide(resto, max);
            assert!(!bloco.is_empty() && bloco.len() <= max);
            juntos.push_str(bloco);
            resto = depois;
        }
        assert_eq!(juntos, texto);
    }
    assert_eq!(divide("aaaa\n\nbbbb cccc", 12), ("aaaa\n\n", "bbbb cccc"));
}

#[test]
fn texto_longo_junta_os_blocos() {
    let fonte = "palavra ".repeat(BLOCO / 3);
    let mut m = Fila::com(&[
        r#"{"fatos":["a","b"]}"#,
        r#"{"fatos":["b","c"]}"#,
        r#"{"fatos":["d"]}"#,
    ]);
    let saida = extrair(&mut m, 1, "", &fonte).unwrap();
    assert_eq!(saida, r#"{"fatos":["a","b","c","d"]}"#);
    assert_eq!(m.dados.concat(), fonte);
}

#[test]
fn resumos_longos_sao_resumidos_de_novo() {
    let um = format!(
        r#"{{"texto":"{}","pontos":["p"],"urgentes":[]}}"#,
        "a".repeat(1500)
    );
    let fonte = "palavra ".repeat(BLOCO / 8 + 10);
    let fim = r#"{"texto":"curto","pontos":["outro"],"urgentes":[]}"#;
    let mut m = Fila::com(&[&um, &um, fim]);
    let saida = extrair(&mut m, 0, "", &fonte).unwrap();
    assert_eq!(saida, r#"{"texto":"curto","pontos":["p"],"urgentes":[]}"#);
}

#[test]
fn tabela_mantem_as_colunas() {
    let fonte = "linha\n".repeat(BLOCO / 5);
    let outra = r#"{"colunas":["x"],"linhas":[["3"]]}"#;
    let resto = r#"{"colunas":[],"linhas":[["3","4"]]}"#;
    // Um bloco com outra largura é recusado; o certo entra.
    let mut m = Fila::com(&[VALIDOS[4], outra, resto]);
    let saida = extrair(&mut m, 4, "", &fonte).unwrap();
    assert_eq!(
        saida,
        r#"{"colunas":["a","b"],"linhas":[["1","2"],["1","2"],["3","4"]]}"#
    );
    assert_eq!(m.colunas[..2], [String::new(), r#"["a","b"]"#.to_string()]);
}

#[test]
fn resposta_para_no_primeiro_achado() {
    let fonte = "palavra ".repeat(BLOCO / 4);
    let nada = r#"{"resposta":"","encontrada":false}"#;
    let mut m = Fila::com(&[nada, VALIDOS[5]]);
    assert_eq!(extrair(&mut m, 5, "quando?", &fonte).unwrap(), VALIDOS[5]);
    assert_eq!(m.dados.len(), 2);
    let mut m = Fila::com(&[nada]);
    assert_eq!(extrair(&mut m, 5, "quando?", "x").unwrap(), nada);
}

#[test]
fn contexto_cheio_divide_e_erro_para() {
    let fonte = "palavra ".repeat(500);
    let mut m = Fila::com(&[r#"{"fatos":[]}"#; 2]);
    m.respostas.push_front(Err(Falha::Contexto));
    extrair(&mut m, 1, "", &fonte).unwrap();
    assert!(m.dados[1].len() < m.dados[0].len());
    assert_eq!(m.dados[1..].concat(), fonte);
    for erro in [Falha::Cancelado, Falha::Modelo] {
        let mut m = Fila::default();
        m.respostas.push_back(Err(erro));
        assert_eq!(extrair(&mut m, 1, "", &fonte), Err(erro));
    }
    // Sem o que ler, o registro vem vazio e o modelo não é chamado.
    let vazio = extrair(&mut Fila::default(), 0, "", " \n ").unwrap();
    assert_eq!(vazio, r#"{"texto":"","pontos":[],"urgentes":[]}"#);
}

#[test]
fn gramatica_cobre_os_campos() {
    for esquema in &SCHEMAS {
        let g = gramatica(esquema);
        assert!(g.starts_with("root ::= "));
        for (nome, _) in esquema.fields {
            assert!(g.contains(&format!("\\\"{nome}\\\":")), "{g}");
        }
    }
    assert!(gramatica(&SCHEMAS[1]).starts_with(
        "root ::= \"{\" \"\\\"fatos\\\":\" \"[\" ( texto ( \",\" texto )* )? \"]\" \"}\"\n"
    ));
}

#[derive(Default)]
struct Registros(Vec<(u16, Vec<u8>)>);

impl Saida for Registros {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.0.push((kind, carga.to_vec()));
        true
    }

    fn cabe(&mut self, _len: usize) -> bool {
        true
    }
}

/// O dublê do `oie` (T-829) como modelo, do jeito que o serviço o usa.
struct Duble(Oie<'static, Registros>);

impl Modelo for Duble {
    fn gerar(&mut self, pedido: &Pedido<'_>) -> Result<String, Falha> {
        let erro = |_| Falha::Modelo;
        let s = self.0.abrir(1, "granite", 4096).map_err(erro)?;
        self.0.anexar(1, s, Registros::default()).map_err(erro)?;
        for (papel, texto) in [(Papel::Sistema, pedido.sistema), (Papel::Dado, pedido.dado)] {
            self.0.acrescentar(1, s, papel, true, texto).map_err(erro)?;
        }
        self.0.gerar(1, s, 1024).map_err(erro)?;
        let saida = self.0.fechar(1, s).map_err(erro)?.ok_or(Falha::Modelo)?;
        let mut texto = Vec::new();
        for (kind, carga) in saida.0 {
            match kind {
                TEXTO => texto.extend(carga),
                FIM if Fim::decodifica(&carga).map(|f| f.motivo) == Some(Motivo::Fim) => {}
                _ => return Err(Falha::Modelo),
            }
        }
        String::from_utf8(texto).map_err(|_| Falha::Formato)
    }
}

#[test]
fn com_o_duble() {
    const ROTEIRO: &str = include_str!("../../oie-roteiro/roteiro.txt");
    let mut duble = Duble(Oie::new(ROTEIRO));
    let saida = extrair(&mut duble, 0, "", "DOC-LEITOR-A").unwrap();
    assert_eq!(
        saida,
        r#"{"texto":"Fatura de dezembro.","pontos":["total de R$ 90"],"urgentes":["vence hoje"]}"#
    );
    assert_eq!(
        extrair(&mut duble, 0, "", "DOC-LEITOR-RUIM"),
        Err(Falha::Formato)
    );
}

#[test]
fn manifesto_so_tem_o_infer() {
    let m = mkmanifest::parse(include_str!("../manifest.toml")).unwrap();
    let needs: Vec<_> = m.needs.iter().map(|n| (n.kind, n.name.as_str())).collect();
    assert_eq!(
        needs,
        [
            (NeedKind::Mem, ""),
            (NeedKind::Kernel, "debug"),
            (NeedKind::Svc, "optimus.ai.Infer"),
        ]
    );
    let provides: Vec<_> = m.provides.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(provides, ["optimus.ai.Leitor"]);
}
