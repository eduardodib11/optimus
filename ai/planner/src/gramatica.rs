//! O formato da saída do planejador, num subconjunto do GBNF do `llama.cpp`
//! (literais, classes, grupos e repetições; regra inicial `root`):
//!
//! ```text
//! resposta alta|media|baixa\n<texto>
//! plano alta|media|baixa\n<plano OPS>
//! ```
//!
//! **Proposta:** o formato que o `oie` lê é da T-826, que ainda não existe.
//! Por isso tudo o que depende dele está neste arquivo. Enquanto o `oie` não
//! aplica gramática, quem garante a forma é o [`crate::ciclo`], que confere o
//! cabeçalho e lê o plano com o leitor do OPS.
//!
//! As regras do plano são não recursivas: os limites de aninhamento e de
//! altura de expressão do OPS valem por construção: um argumento não leva
//! `and` nem `or`, e uma expressão não mistura os dois. O número total de
//! instruções não cabe numa gramática; o `ai-exec` o confere.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write as _;

use catalogo::{FERRAMENTAS, SUFIXO_HORA, Tipo, campo_do_plano};

/// Funções do OPS que não são ferramentas do catálogo.
const FUNCOES: [&str; 3] = ["ask_user", "ui.show", "reader.extract"];
/// Os argumentos delas.
const ARGUMENTOS: [&str; 4] = ["question", "panel", "data", "source"];
/// Campos dos registros do leitor (`docs/spec/ops.md`).
const CAMPOS: [&str; 15] = [
    "texto",
    "pontos",
    "urgentes",
    "fatos",
    "pessoas",
    "nome",
    "email",
    "telefone",
    "itens",
    "data",
    "descricao",
    "colunas",
    "linhas",
    "resposta",
    "encontrada",
];
/// Instruções por bloco.
const POR_BLOCO: u8 = 16;
/// Aninhamento (ADR 0085, item 2).
const NIVEIS: u8 = 4;

const CABECALHO: &str = r#"conf ::= "alta" | "media" | "baixa"
texto ::= [^\x00]{1,4000}
"#;

const PLANO: &str = r#"plano ::= "plan " string " " b0
chamada ::= ferramenta "(" (arg (", " arg){0,7})? ")"
arg ::= "schema: " esquema | (param ": ")? cond
esquema ::= "Resumo" | "Fatos" | "Contatos" | "Compromissos" | "Tabela" | "Resposta"
expr ::= cond ((" and " cond){1,3} | (" or " cond){1,3})?
cond ::= "not "? termo (" " op " " termo)?
op ::= "==" | "!=" | "<=" | ">=" | "<" | ">"
termo ::= valor ("." campo | "[" indice "]"){0,2} (".len()")?
indice ::= inteiro | var
valor ::= string | numero | "true" | "false" | var | "today()" | dia | lista
lista ::= "[" simples (", " simples){0,15} "]"
simples ::= string | numero | "true" | "false"
dia ::= "date(\"20" [0-9] [0-9] "-" mes "-" dd "\")"
mes ::= "0" [1-9] | "1" [0-2]
dd ::= "0" [1-9] | [1-2] [0-9] | "3" [0-1]
var ::= "v_" [a-z0-9_]{0,29}
numero ::= "-"? inteiro ("." [0-9]{1,3})?
inteiro ::= "0" | [1-9] [0-9]{0,14}
string ::= "\"" car{0,512} "\""
car ::= [^"\\\x00-\x1F\x7F-\x9F\u061C\u200E\u200F\u2028-\u202E\u2066-\u2069\uFEFF] | "\\" ["\\nt]
"#;

/// Os nomes dos campos de todos os registros que as ferramentas devolvem.
fn campos(t: &Tipo, out: &mut BTreeSet<String>) {
    match t {
        Tipo::Lista(item, _) => campos(item, out),
        Tipo::Registro(lista) => {
            for (nome, t) in lista.iter().filter(|c| campo_do_plano(c.0)) {
                out.insert(String::from(*nome));
                if *t == Tipo::Data {
                    out.insert(format!("{nome}{SUFIXO_HORA}"));
                }
                campos(t, out);
            }
        }
        _ => {}
    }
}

/// `nome ::= "a" | "b"`.
fn escolha<'a>(out: &mut String, regra: &str, nomes: impl IntoIterator<Item = &'a str>) {
    let alternativas: Vec<String> = nomes.into_iter().map(|n| format!("\"{n}\"")).collect();
    let _ = writeln!(out, "{regra} ::= {}", alternativas.join(" | "));
}

/// As regras do plano.
fn plano(out: &mut String) {
    for n in 0..=NIVEIS {
        let _ = writeln!(
            out,
            "b{n} ::= \"{{\\n\" (i{n} \"\\n\"){{0,{POR_BLOCO}}} \"}}\""
        );
        let _ = write!(
            out,
            "i{n} ::= \"let \" var \" = \" (chamada | expr) | chamada"
        );
        if n < NIVEIS {
            let m = n + 1;
            let _ = write!(
                out,
                " | \"if \" expr \" \" b{m} (\" else if \" expr \" \" b{m}){{0,3}} (\" else \" b{m})? | \"for \" var \" in \" expr \" \" b{m}"
            );
        }
        out.push('\n');
    }
    out.push_str(PLANO);
    let nomes = FERRAMENTAS.iter().map(|f| f.nome).chain(FUNCOES);
    escolha(out, "ferramenta", nomes);
    let params: BTreeSet<&str> = FERRAMENTAS
        .iter()
        .flat_map(|f| f.params.iter().filter(|p| p.do_plano()).map(|p| p.nome))
        .chain(ARGUMENTOS)
        .collect();
    escolha(out, "param", params);
    let mut todos: BTreeSet<String> = CAMPOS.map(String::from).into();
    for f in FERRAMENTAS {
        campos(&f.saida, &mut todos);
    }
    escolha(out, "campo", todos.iter().map(String::as_str));
}

/// Resposta em texto ou plano: a saída do primeiro `gerar`.
#[must_use]
pub fn completa() -> String {
    let mut s =
        String::from("root ::= \"resposta \" conf \"\\n\" texto | \"plano \" conf \"\\n\" plano\n");
    s.push_str(CABECALHO);
    plano(&mut s);
    s
}

/// Só plano: a saída da autocrítica.
#[must_use]
pub fn so_plano() -> String {
    let mut s = String::from("root ::= \"plano \" conf \"\\n\" plano\n");
    s.push_str(CABECALHO);
    plano(&mut s);
    s
}
