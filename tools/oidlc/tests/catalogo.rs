//! Catálogo de ferramentas da IA (T-832; ADR 0085, itens 9 a 11).

use std::fs;
use std::path::Path;

use oidlc::catalogo::{self, Ferramenta, Papel};
use oidlc::parse;

const GOLDEN: &str = include_str!("golden/catalogo.json");

/// Catálogo da imagem: todos os `.oidl` de `idl/optimus`.
fn imagem() -> Vec<Ferramenta> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../idl/optimus");
    catalogo::do_diretorio(&dir).unwrap_or_else(|e| panic!("{e}"))
}

fn de(fontes: &[&str]) -> Result<Vec<Ferramenta>, Vec<String>> {
    let files: Vec<_> = fontes.iter().map(|s| parse(s).expect("sintaxe")).collect();
    catalogo::gera(&files).map_err(|e| e.iter().map(|(_, e)| e.to_string()).collect())
}

const UM: &str = "package optimus.a @1.0;\ninterface I {\n    @tool(risk = R0, desc = \"d\", name = \"a.b\", origin = SYSTEM)\n    m() -> result<(), u8>;\n}\n";

#[test]
fn catalogo_da_imagem_e_o_golden() {
    let atual = catalogo::json(&imagem());
    if std::env::var_os("OIDLC_ATUALIZA").is_some() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/catalogo.json");
        fs::write(p, &atual).expect("grava o golden");
    }
    assert_eq!(atual, GOLDEN);
}

/// A tabela do item 10 da ADR 0085, com as duas da ADR 0098 e as classes da 0103: nome, risco e
/// origem de cada ferramenta.
#[test]
fn catalogo_da_imagem_e_o_da_adr_0085() {
    let atual: Vec<String> = imagem()
        .iter()
        .map(|f| format!("{} {:?} {:?}", f.nome, f.risco, f.origem))
        .collect();
    let adr = [
        "calc.eval R0 Args",
        "files.create R1 System",
        "files.delete_forever R3 System",
        "files.list R0 Stored",
        "files.move R2 System",
        "files.read R0 Stored",
        "files.restore R1 System",
        "files.search R0 Stored",
        "files.trash R2 System",
        "files.trust R3 System",
        // Do `ai-exec`, no "desfazer" do usuário; o planejador não a vê (ADR 0100).
        "files.undo R3 System",
        "files.write R2 System",
        "memory.forget R3 System",
        "memory.list R0 Stored",
        "memory.recording R2 System",
        "memory.retention R3 System",
        "memory.save R3 System",
        "memory.search R0 Stored",
        "status.get R0 System",
        "time.now R0 System",
        "ui.mode R1 System",
        "web.fetch R2 External",
    ];
    assert_eq!(atual, adr);
}

#[test]
fn quem_grava_conteudo_leva_a_origem_dos_dados() {
    let grava: Vec<String> = imagem()
        .into_iter()
        .filter(|f| f.params.iter().any(|p| p.papel == Papel::Rotulos))
        .map(|f| f.nome)
        .collect();
    assert_eq!(
        grava,
        ["files.create", "files.move", "files.write", "memory.save"]
    );
}

#[test]
fn auth_e_labels_nao_aparecem_para_o_planejador() {
    let cat = imagem();
    let escrita = cat
        .iter()
        .find(|f| f.nome == "files.write")
        .expect("existe");
    let papeis: Vec<Papel> = escrita.params.iter().map(|p| p.papel).collect();
    assert_eq!(
        papeis,
        [Papel::Auth, Papel::Rotulos, Papel::Plano, Papel::Plano]
    );
    let json = catalogo::json(&cat);
    assert!(!json.contains("\"auth\""), "auth é do ai-exec");
    assert!(!json.contains("\"labels\""), "labels é do ai-exec");
}

#[test]
fn so_metodos_com_tool_entram() {
    let src = "package optimus.a @1.0;\ninterface I { m() -> result<(), u8>; }\n";
    assert!(de(&[src]).expect("gera").is_empty());
}

#[test]
fn nome_e_unico_no_catalogo_inteiro() {
    let outro = UM.replace("optimus.a", "optimus.c");
    let erros = de(&[UM, &outro]).expect_err("nome repetido");
    assert_eq!(erros, ["3:5: erro: ferramenta 'a.b' repetida no catálogo"]);
}

#[test]
fn erro_semantico_de_um_arquivo_derruba_o_catalogo() {
    let r4 = UM.replace("R0", "R4");
    let erros = de(&[&r4]).expect_err("R4");
    assert!(erros[0].contains("R4"), "{erros:?}");
}

#[test]
fn parametro_composto_e_recusado() {
    let src = UM.replace("m()", "m(x: vec<u8, 4>)");
    let erros = de(&[&src]).expect_err("vec em parâmetro");
    assert!(erros[0].contains("só leva valores simples"), "{erros:?}");
}

#[test]
fn rotulo_de_ipc_leva_interface_versao_e_ordinal() {
    let src = UM.replace("@1.0", "@1.2");
    let cat = de(&[&src]).expect("gera");
    let id = oidlc::ids::interface_id("optimus.a", "I", 1);
    assert_eq!(cat[0].rotulo, oidlc::ids::rotulo_pedido(id, 2, 0));
    assert_eq!(cat[0].interface, "optimus.a.I@1");
}

#[test]
fn texto_escapa_aspas_e_barras() {
    let src = UM.replace("desc = \"d\"", "desc = \"a \\\"b\\\" \\\\ c\"");
    let json = catalogo::json(&de(&[&src]).expect("gera"));
    assert!(json.contains(r#""descricao": "a \"b\" \\ c""#), "{json}");
}
