//! Os tokens de leitura das specs vivas (T-746; ADR 0077, item 6): o que foi
//! entregue e como cada painel o usa. O painel com token vira o mesmo painel
//! com o dado escrito, e o desenho não muda.

use alloc::string::String;
use alloc::vec::Vec;

use ohud::token::Snapshot;
use ohud::{
    Body, Cell, ChartData, Data, MAX_SERIES, MetricValue, Number, ProgressValue, Rows, Series,
};

/// Um token de uma spec viva.
#[derive(Clone, Debug, PartialEq)]
pub struct Fonte {
    /// `id` da spec.
    pub spec: String,
    /// Nome local do token.
    pub nome: String,
    /// É um `fluxo` (só `metric` e `progress` o aceitam).
    pub fluxo: bool,
    /// O último conteúdo; `None` se ainda não veio ou a fonte falhou.
    pub dados: Option<Snapshot>,
}

/// O que o painel faz com o seu token.
pub(crate) enum Resolvido {
    /// Sem token, ou token não entregue: desenha o painel como está.
    Original,
    /// O painel com o dado do token no lugar do nome.
    Pronto(Body),
    /// Token de tipo errado ou com dados que o componente não usa.
    Errado,
}

fn fonte_de(body: &Body) -> Option<&str> {
    match body {
        Body::Table(Data::Token(t))
        | Body::Metric {
            value: Data::Token(t),
            ..
        }
        | Body::Progress {
            value: ProgressValue::Token(t),
            ..
        }
        | Body::Chart {
            data: Data::Token(t),
            ..
        }
        | Body::FileGrid { source: t } => Some(t),
        Body::Image { source, .. } | Body::Media { source, .. } => Some(source),
        _ => None,
    }
}

/// Número da coluna `i` da primeira linha.
fn primeiro(t: &Rows, i: usize) -> Option<Number> {
    match t.rows.first()?.get(i)? {
        Cell::Number(n) => Some(*n),
        _ => None,
    }
}

/// Cada coluna só de números é uma série, com o nome da coluna.
fn series(t: &Rows) -> Option<ChartData> {
    let series: Vec<Series> = (0..t.columns.len())
        .filter_map(|i| {
            let points = t
                .rows
                .iter()
                .map(|r| match r.get(i)? {
                    Cell::Number(n) => Some(*n),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            (!points.is_empty()).then(|| Series {
                name: t.columns[i].clone(),
                points,
            })
        })
        .take(MAX_SERIES)
        .collect();
    (!series.is_empty()).then_some(ChartData {
        labels: Vec::new(),
        series,
    })
}

/// O painel `body` com o dado de `fontes` (as da spec dele).
pub(crate) fn resolver(body: &Body, spec: &str, fontes: &[Fonte]) -> Resolvido {
    let Some(nome) = fonte_de(body) else {
        return Resolvido::Original;
    };
    let Some(f) = fontes.iter().find(|f| f.spec == spec && f.nome == nome) else {
        return Resolvido::Original;
    };
    let muda = matches!(body, Body::Metric { .. } | Body::Progress { .. });
    if f.fluxo && !muda {
        return Resolvido::Errado;
    }
    let Some(dados) = &f.dados else {
        return Resolvido::Original;
    };
    // `image` e `media` são desenhados direto da imagem.
    let novo = match (body, dados) {
        (Body::Table(_) | Body::FileGrid { .. }, Snapshot::Table(t)) => {
            Some(Body::Table(Data::Inline(t.clone())))
        }
        (
            Body::Metric {
                label,
                unit,
                emphasis,
                ..
            },
            Snapshot::Table(t),
        ) => primeiro(t, 0).map(|value| Body::Metric {
            label: label.clone(),
            unit: unit.clone(),
            emphasis: *emphasis,
            value: Data::Inline(MetricValue {
                value,
                change: primeiro(t, 1),
            }),
        }),
        (
            Body::Progress {
                label, emphasis, ..
            },
            Snapshot::Table(t),
        ) => primeiro(t, 0).map(|n| Body::Progress {
            label: label.clone(),
            emphasis: *emphasis,
            value: ProgressValue::Fraction(n),
        }),
        (Body::Chart { kind, .. }, Snapshot::Table(t)) => series(t).map(|d| Body::Chart {
            kind: *kind,
            data: Data::Inline(d),
        }),
        _ => None,
    };
    novo.map_or(Resolvido::Errado, Resolvido::Pronto)
}

/// A imagem do token de um `image` ou `media`.
pub(crate) fn imagem<'a>(body: &Body, spec: &str, fontes: &'a [Fonte]) -> Option<&'a Snapshot> {
    let (Body::Image { source, .. } | Body::Media { source, .. }) = body else {
        return None;
    };
    let f = fontes
        .iter()
        .find(|f| f.spec == spec && &f.nome == source && !f.fluxo)?;
    f.dados
        .as_ref()
        .filter(|d| matches!(d, Snapshot::Image { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::sync::Arc;
    use alloc::vec;

    fn tabela(valores: &[i64]) -> Snapshot {
        Snapshot::Table(Rows {
            columns: vec![String::from("nome"), String::from("v")],
            rows: valores
                .iter()
                .map(|&v| vec![Cell::Text(String::from("x")), Cell::Number(Number::int(v))])
                .collect(),
        })
    }

    fn corpo(painel: &str) -> Body {
        let json = alloc::format!(
            r#"{{"hud":1,"id":"s","titulo":"t","layout":"coluna","paineis":[{painel}]}}"#
        );
        ohud::validate(json.as_bytes())
            .unwrap()
            .panels
            .remove(0)
            .body
    }

    fn fonte(fluxo: bool, dados: Snapshot) -> [Fonte; 1] {
        [Fonte {
            spec: String::from("s"),
            nome: String::from("t1"),
            fluxo,
            dados: Some(dados),
        }]
    }

    #[test]
    fn grafico_le_as_colunas_de_numeros() {
        let body = corpo(r#"{"tipo":"chart","grafico":"linha","fonte":"t1"}"#);
        let Resolvido::Pronto(Body::Chart {
            data: Data::Inline(d),
            ..
        }) = resolver(&body, "s", &fonte(false, tabela(&[1, 2])))
        else {
            panic!("não resolveu");
        };
        assert_eq!((d.series.len(), d.series[0].name.as_str()), (1, "v"));
    }

    #[test]
    fn tipo_errado_token_ausente_e_outra_spec() {
        let tab = corpo(r#"{"tipo":"table","fonte":"t1"}"#);
        let fluxo = fonte(true, tabela(&[1]));
        assert!(matches!(resolver(&tab, "s", &fluxo), Resolvido::Errado));
        assert!(matches!(resolver(&tab, "s", &[]), Resolvido::Original));
        assert!(matches!(
            resolver(&tab, "outra", &fluxo),
            Resolvido::Original
        ));
        let img = Snapshot::Image {
            width: 1,
            height: 1,
            pixels: Arc::from([0u32]),
        };
        let fontes = fonte(false, img);
        assert!(matches!(resolver(&tab, "s", &fontes), Resolvido::Errado));
        let body = corpo(r#"{"tipo":"image","fonte":"t1","descricao":"d"}"#);
        assert!(imagem(&body, "s", &fontes).is_some());
        assert!(imagem(&body, "s", &fonte(false, tabela(&[1]))).is_none());
    }

    #[test]
    fn metrica_aceita_fluxo_e_instantaneo() {
        let body = corpo(r#"{"tipo":"metric","rotulo":"r","fonte":"t1"}"#);
        let m = Snapshot::Table(Rows {
            columns: vec![String::from("v")],
            rows: vec![vec![Cell::Number(Number::int(25))]],
        });
        for fluxo in [false, true] {
            assert!(matches!(
                resolver(&body, "s", &fonte(fluxo, m.clone())),
                Resolvido::Pronto(_)
            ));
        }
    }
}
