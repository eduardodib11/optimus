//! Um plano que termina numa leitura não diz nada ao usuário: ele só vê o que
//! `ui.show` mostra, e o modelo pequeno costuma esquecer (T-912). Aqui o plano
//! aceito ganha esse `ui.show`. Nada que muda ou sai da máquina é acrescentado,
//! e o resultado passa pelo `ai-exec` e pela política como qualquer plano.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ops::{ExprKind, StmtKind};

/// A variável do resultado que o modelo não nomeou.
const VARIAVEL: &str = "v_mostrar";

/// O `ui.show` de `dado`.
fn mostra(dado: &str) -> String {
    format!("ui.show(panel: \"texto\", data: {dado})")
}

/// O byte em que começa a linha `linha`, coluna `coluna` (em caracteres).
fn byte(texto: &str, linha: u32, coluna: u32) -> Option<usize> {
    let mut inicio = 0;
    for _ in 1..linha {
        inicio += texto[inicio..].find('\n')? + 1;
    }
    let coluna = usize::try_from(coluna).ok()?.checked_sub(1)?;
    texto[inicio..]
        .char_indices()
        .nth(coluna)
        .map(|(i, _)| inicio + i)
}

/// `plano` com o `ui.show` do que a última instrução leu; `None` se ela não é
/// uma leitura e o plano fica como está.
#[must_use]
pub fn completa(plano: &[u8]) -> Option<Vec<u8>> {
    let lido = ops::parse(plano).ok()?;
    let texto = core::str::from_utf8(plano).ok()?;
    let ultima = lido.body.last()?;
    let (nome, chamada) = match &ultima.kind {
        StmtKind::Call(c) => (None, c),
        StmtKind::Let { name, value } => match &value.kind {
            ExprKind::Call(c) => (Some(name.as_str()), c),
            _ => return None,
        },
        StmtKind::If { .. } | StmtKind::For { .. } => return None,
    };
    let v = nome.unwrap_or(VARIAVEL);
    let resto = match chamada.name.as_str() {
        "files.list" => mostra(&format!("{v}.entries")),
        "files.search" => mostra(&format!("{v}.hits")),
        "files.read" => mostra(&format!("{v}.text")),
        "memory.list" | "memory.search" => mostra(&format!("{v}.items")),
        "calc.eval" | "status.get" => mostra(v),
        // A busca guarda a página num arquivo; um desvio não guarda nada.
        "web.fetch" => format!(
            "if {v}.file != \"\" {{\nlet v_pagina = files.read({v}.file)\n{}\n}}",
            mostra("v_pagina.text")
        ),
        _ => return None,
    };
    if (nome.is_none() && texto.contains(VARIAVEL)) || texto.contains("v_pagina") {
        return None;
    }
    let inicio = byte(texto, ultima.pos.line, ultima.pos.col)?;
    let fecho = texto.rfind('}')?;
    let de = if nome.is_none() {
        format!("let {VARIAVEL} = ")
    } else {
        String::new()
    };
    let novo = format!(
        "{}{de}{}\n{resto}\n{}",
        texto.get(..inicio)?,
        texto.get(inicio..fecho)?.trim_end(),
        texto.get(fecho..)?
    )
    .into_bytes();
    ops::parse(&novo).ok()?;
    Some(novo)
}
