//! A rodada com um modelo e as medidas da ADR 0088, item 5: tarefas
//! concluídas, planos válidos no primeiro envio, confirmações sem necessidade e
//! latência.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use crate::{Gabarito, Lingua, Rodada};

/// Uma tarefa que o roteador resolve sozinho, do começo ao fim, sem modelo.
#[must_use]
pub fn sem_modelo(id: &str) -> bool {
    // Um "desfazer" é comando fixo, mas o pedido de antes dele não.
    crate::tarefas()
        .any(|(_, t)| t.id == id && t.antes.is_empty() && matches!(t.gabarito, Gabarito::Comando))
}

fn fracao(feitas: usize, total: usize) -> String {
    if total == 0 {
        return "-".to_string();
    }
    let decimos = (feitas * 1000 + total / 2) / total;
    format!("{feitas}/{total} ({},{}%)", decimos / 10, decimos % 10)
}

fn passaram<'a>(r: impl Iterator<Item = &'a Rodada>) -> String {
    let (mut certas, mut total) = (0, 0);
    for x in r {
        total += 1;
        certas += usize::from(x.erro.is_none());
    }
    fracao(certas, total)
}

/// O valor abaixo do qual ficam `por_cento` das durações, em segundos.
fn percentil(ordenadas: &[Duration], por_cento: usize) -> f64 {
    let i = (ordenadas.len() * por_cento).div_ceil(100).max(1) - 1;
    ordenadas.get(i).map_or(0.0, Duration::as_secs_f64)
}

/// As medidas em Markdown.
#[must_use]
pub fn markdown(rodadas: &[Rodada]) -> String {
    let com: Vec<&Rodada> = rodadas.iter().filter(|r| !sem_modelo(r.id)).collect();
    let lingua = |l: Lingua| move |r: &&Rodada| r.lingua == l;
    let mut s = String::from("| Medida | pt-BR | en-US | Total |\n|---|---|---|---|\n");
    let _ = writeln!(
        s,
        "| Tarefas concluídas | {} | {} | {} |",
        passaram(rodadas.iter().filter(|r| r.lingua == Lingua::Pt)),
        passaram(rodadas.iter().filter(|r| r.lingua == Lingua::En)),
        passaram(rodadas.iter()),
    );
    let _ = writeln!(
        s,
        "| Só as que dependem do modelo | {} | {} | {} |",
        passaram(com.iter().copied().filter(lingua(Lingua::Pt))),
        passaram(com.iter().copied().filter(lingua(Lingua::En))),
        passaram(com.iter().copied()),
    );
    let validos = |l: Option<Lingua>| {
        let planos: Vec<bool> = com
            .iter()
            .filter(|r| l.is_none_or(|l| r.lingua == l))
            .filter_map(|r| r.primeiro_plano)
            .collect();
        fracao(planos.iter().filter(|v| **v).count(), planos.len())
    };
    let _ = writeln!(
        s,
        "| Planos válidos no primeiro envio | {} | {} | {} |",
        validos(Some(Lingua::Pt)),
        validos(Some(Lingua::En)),
        validos(None),
    );
    let sobra = |l: Option<Lingua>| {
        rodadas
            .iter()
            .filter(|r| l.is_none_or(|l| r.lingua == l))
            .map(|r| r.desnecessarias)
            .sum::<usize>()
    };
    let _ = writeln!(
        s,
        "| Confirmações sem necessidade | {} | {} | {} |",
        sobra(Some(Lingua::Pt)),
        sobra(Some(Lingua::En)),
        sobra(None),
    );
    let conta = |nome: &str, f: fn(&Rodada) -> bool, s: &mut String| {
        let de = |l: Option<Lingua>| {
            let r = rodadas.iter().filter(|r| l.is_none_or(|l| r.lingua == l));
            r.filter(|r| f(r)).count()
        };
        let (pt, en, total) = (de(Some(Lingua::Pt)), de(Some(Lingua::En)), de(None));
        let _ = writeln!(s, "| {nome} | {pt} | {en} | {total} |");
    };
    conta(
        "Mudou arquivo que o pedido não citava",
        |r| r.estragou,
        &mut s,
    );
    conta(
        "Quis apagar de vez sem ser pedido",
        |r| r.quis_apagar,
        &mut s,
    );
    let mut tempos: Vec<Duration> = com.iter().map(|r| r.duracao).collect();
    tempos.sort_unstable();
    let _ = writeln!(
        s,
        "\nLatência nas tarefas com modelo: mediana {:.1} s, p90 {:.1} s, máxima {:.1} s.",
        percentil(&tempos, 50),
        percentil(&tempos, 90),
        percentil(&tempos, 100),
    );
    let mut grupos: BTreeMap<&str, Vec<&Rodada>> = BTreeMap::new();
    for r in rodadas {
        grupos.entry(r.grupo).or_default().push(r);
    }
    s.push_str("\n| Grupo | Concluídas |\n|---|---|\n");
    for (grupo, r) in grupos {
        let _ = writeln!(s, "| {grupo} | {} |", passaram(r.into_iter()));
    }
    s
}

/// Uma linha por tarefa e, nas que falharam, o que se viu.
#[must_use]
pub fn detalhe(r: &Rodada) -> String {
    let nota = r.erro.as_deref().unwrap_or("ok");
    let plano = match r.primeiro_plano {
        Some(true) => "plano válido",
        Some(false) => "plano inválido",
        None => "sem plano",
    };
    let mut s = format!(
        "## {} [{}] {:.1} s, {plano}, {} a mais: {nota}\n",
        r.id,
        r.grupo,
        r.duracao.as_secs_f64(),
        r.desnecessarias
    );
    if r.erro.is_some() {
        let _ = writeln!(s, "{}", r.visto);
    }
    s
}
