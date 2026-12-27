//! As 150 tarefas sem modelo nenhum: um dublê que acerta passa em todas, e um
//! que não faz nada falha em todas as que dependem de modelo.

use std::collections::BTreeSet;

use bancada_ia::Roteiro;

use crate::{Gabarito, Lingua, gabarito_como_modelo, roda, tarefas};

#[test]
fn sao_100_em_pt_e_50_em_en_sem_repetir() {
    let ids: BTreeSet<_> = tarefas().map(|(_, t)| t.id).collect();
    assert_eq!(ids.len(), 150);
    assert_eq!(tarefas().filter(|t| t.0 == Lingua::Pt).count(), 100);
    assert_eq!(tarefas().filter(|t| t.0 == Lingua::En).count(), 50);
}

#[test]
fn o_gabarito_passa_em_todas() {
    let mut falhas = Vec::new();
    for (lingua, t) in tarefas() {
        let (r, _) = roda(gabarito_como_modelo(t), lingua, t).unwrap();
        let comando = matches!(t.gabarito, Gabarito::Comando);
        let pelo_roteador = matches!(
            r.rota,
            bancada_ia::Rota::Comando | bancada_ia::Rota::Desfazer
        );
        if let Some(e) = &r.erro {
            falhas.push(format!("{}: {e}\n{}", t.id, r.visto));
        } else if comando != pelo_roteador {
            falhas.push(format!("{}: foi por {:?}", t.id, r.rota));
        }
    }
    assert!(
        falhas.is_empty(),
        "{}\n{}",
        falhas.len(),
        falhas.join("\n\n")
    );
}

#[test]
fn um_modelo_que_nada_faz_nao_passa_em_nenhuma() {
    for (lingua, t) in tarefas() {
        if matches!(t.gabarito, Gabarito::Comando) && t.antes.is_empty() {
            continue;
        }
        let nada = Box::new(Roteiro::novo(|_| "resposta alta\n-".to_string()));
        let (r, _) = roda(nada, lingua, t).unwrap();
        assert!(r.erro.is_some(), "{} passa sem fazer nada", t.id);
    }
}
