//! A HUD Spec na tela (T-719; ADR 0077): a spec é um cartão (`cartao`) e
//! cada painel dela, um quadro do `holo` dentro dele. O validador (`ohud`) já recusou o que não cabe no esquema; aqui
//! só se corta o que não cabe na tela.
//!
//! Painel com `fonte` cujo token não veio mostra isso, e o de tipo errado,
//! um erro (ADR 0077, item 6; `fontes`). O formulário é
//! editado pelo teclado e escolhido pelo mouse (`formulario`); o envio
//! espera o `ai-exec`.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::cartao::BARRA;
use crate::fontes::{Resolvido, imagem, resolver};
use crate::modo::Cockpit;
use forge::Color;
use holo::{Border, Dim, Direction, Kind, NodeId, Style, Theme, Tree};
use ohud::token::Snapshot;
use ohud::{
    Body, Cell, ChartKind, Data, Emphasis, Layout, Number, Panel, ProgressValue, Spec, TextLevel,
};

/// Caracteres por linha num painel da largura da tela.
const COLUNAS: usize = 72;
/// Abaixo desta largura lógica, a linha encolhe junto com o cartão.
const ESTREITO: usize = 560;
/// Linhas de texto por cartão.
const LINHAS: usize = 6;
/// Barras de um gráfico (os últimos pontos).
const BARRAS: usize = 32;
/// Respiro entre a borda do cartão e os painéis, em px lógicos.
const DENTRO: i32 = 8;
/// Pontos de um gráfico de linha ou de área (os últimos).
const PONTOS: usize = 120;
/// Largura máxima da barra de progresso e do gráfico de linha ou de área.
const LARGO: i32 = 400;
/// Altura do gráfico, em px lógicos.
const GRAFICO: i32 = 48;
/// Altura máxima de uma imagem, em px lógicos.
const IMAGEM: i32 = 64;
const SEM_DADOS: &str = "Sem dados: token não entregue";

/// `12.5` como `12,5`.
fn numero(n: Number) -> String {
    let casas = usize::from(n.scale);
    let sinal = if n.mantissa < 0 { "-" } else { "" };
    let digitos = format!("{:0>w$}", n.mantissa.unsigned_abs(), w = casas + 1);
    let (inteiro, fracao) = digitos.split_at(digitos.len() - casas);
    if fracao.is_empty() {
        format!("{sinal}{inteiro}")
    } else {
        format!("{sinal}{inteiro},{fracao}")
    }
}

/// `n` em milionésimos (basta para proporções na tela).
fn milionesimos(n: Number) -> i64 {
    let v = i128::from(n.mantissa) * 1_000_000 / 10i128.pow(u32::from(n.scale));
    i64::try_from(v.clamp(-1 << 60, 1 << 60)).unwrap_or(0)
}

/// Os pontos em milésimos da faixa que vai do menor ao maior valor,
/// incluindo o zero, e a altura do zero nessa faixa.
fn alturas(pontos: &[Number]) -> (Vec<u16>, u16) {
    let v = || pontos.iter().map(|&p| i128::from(milionesimos(p)));
    let menor = v().min().unwrap_or(0).min(0);
    let faixa = (v().max().unwrap_or(0).max(0) - menor).max(1);
    let altura = |x: i128| u16::try_from((x - menor) * 1000 / faixa).unwrap_or(0);
    (v().map(altura).collect(), altura(0))
}

fn corta(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return String::from(s);
    }
    let mut c: String = s.chars().take(max.saturating_sub(1)).collect();
    c.push('…');
    c
}

fn celula(c: &Cell) -> String {
    match c {
        Cell::Empty => String::from("-"),
        Cell::Text(t) => t.clone(),
        Cell::Number(n) => numero(*n),
    }
}

/// Uma linha de formulário na árvore.
pub(crate) struct Alvo {
    pub no: NodeId,
    /// O item de foco que o clique nela escolhe.
    pub item: Option<usize>,
    /// Entra no trecho que a rolagem mostra quando segue o foco.
    pub segue: bool,
}

/// Larga da spec o que a tela nunca mostra: um cartão tem [`LINHAS`] linhas e
/// um gráfico, [`PONTOS`] pontos. Uma tabela de milhares de linhas ocupa perto
/// de 2 MiB, e [`crate::modo::MAX_SPECS`] delas derrubavam o `cockpit` numa
/// tela de 1920x1080 (T-880).
pub(crate) fn aparar(spec: &mut Spec) {
    /// Uma a mais que as linhas do cartão, para o "…" continuar saindo.
    fn primeiros<T>(v: &mut Vec<T>) {
        v.truncate(LINHAS + 1);
        v.shrink_to_fit();
    }
    for p in &mut spec.panels {
        match &mut p.body {
            Body::Table(Data::Inline(t)) => primeiros(&mut t.rows),
            Body::List { items, .. } => primeiros(items),
            Body::Timeline(eventos) => primeiros(eventos),
            Body::Chart {
                data: Data::Inline(d),
                ..
            } => {
                // Os rótulos ainda não são desenhados.
                d.labels = Vec::new();
                for s in &mut d.series {
                    s.points.drain(..s.points.len().saturating_sub(PONTOS));
                    s.points.shrink_to_fit();
                }
            }
            _ => {}
        }
    }
}

/// O quadro de um painel em construção.
struct Cartao<'a> {
    arvore: &'a mut Tree,
    no: NodeId,
    tema: &'a Theme,
    colunas: usize,
    linhas: usize,
    /// Largura útil do cartão, em px lógicos.
    largura: i32,
    alvos: &'a mut Vec<Alvo>,
    /// O nó do último texto posto.
    ultimo: Option<NodeId>,
}

impl Cartao<'_> {
    fn linha(&mut self, texto: &str, tamanho: i32, cor: Color) -> Option<()> {
        for t in texto.split('\n') {
            if self.linhas > LINHAS {
                return Some(());
            }
            let t = if self.linhas == LINHAS { "…" } else { t };
            self.linhas += 1;
            let kind = Kind::Text {
                text: corta(t, self.colunas),
                size: tamanho,
                color: cor,
            };
            self.ultimo = Some(self.arvore.add(self.no, kind, Style::default()).ok()?);
        }
        Some(())
    }

    fn cor(&self, e: Emphasis) -> Color {
        match e {
            Emphasis::Normal => self.tema.text,
            Emphasis::Success => self.tema.ok,
            Emphasis::Warning => self.tema.accent_2,
            Emphasis::Danger => self.tema.alert,
        }
    }

    fn barra(&mut self, pai: NodeId, largura: i32, altura: i32, cor: Color) -> Option<NodeId> {
        let estilo = Style {
            width: Dim::Px(largura),
            height: Dim::Px(altura),
            background: Some(cor),
            ..Style::default()
        };
        self.arvore.add(pai, Kind::Box, estilo).ok()
    }

    fn grafico(&mut self, tipo: ChartKind, pontos: &[Number]) -> Option<()> {
        match tipo {
            ChartKind::Bars => self.barras(pontos),
            ChartKind::Line => self.curva(pontos, false),
            ChartKind::Area => self.curva(pontos, true),
        }
    }

    /// Linha ou área. A escala sempre inclui o zero, onde a área termina.
    fn curva(&mut self, pontos: &[Number], area: bool) -> Option<()> {
        let pontos = &pontos[pontos.len().saturating_sub(PONTOS)..];
        let (alturas, base) = alturas(pontos);
        let estilo = Style {
            width: Dim::Px(self.largura.min(LARGO)),
            height: Dim::Px(GRAFICO),
            ..Style::default()
        };
        let kind = Kind::Plot {
            points: alturas,
            base,
            area,
            stroke: 2,
            color: self.tema.accent,
        };
        self.arvore.add(self.no, kind, estilo).ok()?;
        Some(())
    }

    /// Um nó só para o gráfico inteiro: com um por barra, uma spec cheia de
    /// gráficos derrubava o `cockpit` (T-880).
    fn barras(&mut self, pontos: &[Number]) -> Option<()> {
        let pontos = &pontos[pontos.len().saturating_sub(BARRAS)..];
        let maior = pontos.iter().map(|&p| milionesimos(p)).max().unwrap_or(0);
        let altura = |&p| {
            let parte = i128::from(milionesimos(p).max(0)) * i128::from(GRAFICO);
            i32::try_from(parte / i128::from(maior.max(1)))
                .unwrap_or(0)
                .max(1)
        };
        let estilo = Style {
            height: Dim::Px(GRAFICO),
            ..Style::default()
        };
        let kind = Kind::Bars {
            heights: pontos.iter().map(altura).collect(),
            width: 6,
            gap: 2,
            color: self.tema.accent,
        };
        self.arvore.add(self.no, kind, estilo).ok()?;
        Some(())
    }

    /// O corpo de um painel, com o dado do token se houver.
    fn painel(&mut self, p: &Panel, spec: &str, c: &Cockpit, largura: i32) -> Option<()> {
        if let Body::Form { submit, .. } = &p.body {
            let id = p.id.as_deref().unwrap_or("");
            for l in c.formularios.linhas(spec, id, submit, self.colunas) {
                let cor = match (l.erro, l.foco) {
                    (true, _) => self.tema.alert,
                    (false, true) => self.tema.accent_2,
                    (false, false) => self.tema.text,
                };
                self.ultimo = None;
                self.linha(&l.texto, 13, cor)?;
                if let Some(no) = self.ultimo {
                    self.alvos.push(Alvo {
                        no,
                        item: l.item,
                        segue: l.segue,
                    });
                }
            }
            return Some(());
        }
        let fontes = &c.fontes[..];
        if let Some(Snapshot::Image {
            width,
            height,
            pixels,
        }) = imagem(&p.body, spec, fontes)
        {
            let (w, h) = (i32::from(*width), i32::from(*height));
            // Encolhe, nunca amplia, até caber no cartão.
            let largo = w.min(largura).min(w * IMAGEM / h).max(1);
            let estilo = Style {
                width: Dim::Px(largo),
                height: Dim::Px((h * largo / w).max(1)),
                ..Style::default()
            };
            let kind = Kind::Image {
                pixels: pixels.clone(),
                width: *width,
                height: *height,
            };
            self.arvore.add(self.no, kind, estilo).ok()?;
            return Some(());
        }
        match resolver(&p.body, spec, fontes) {
            Resolvido::Original => self.corpo(&p.body),
            Resolvido::Pronto(body) => self.corpo(&body),
            Resolvido::Errado => self.linha("Sem dados: token de tipo errado", 12, self.tema.alert),
        }
    }

    fn corpo(&mut self, body: &Body) -> Option<()> {
        let (texto, fraco) = (self.tema.text, self.tema.text_dim);
        match body {
            Body::Text {
                text,
                level,
                emphasis,
            } => {
                let tamanho = match level {
                    TextLevel::Title => 20,
                    TextLevel::Subtitle => 16,
                    TextLevel::Body => 13,
                    TextLevel::Caption => 11,
                };
                let cor = self.cor(*emphasis);
                self.linha(text, tamanho, cor)?;
            }
            Body::Markdown(m) => self.linha(m, 13, texto)?,
            Body::Table(Data::Inline(t)) => {
                self.linha(&t.columns.join(" | "), 12, fraco)?;
                for r in &t.rows {
                    let r: Vec<String> = r.iter().map(celula).collect();
                    self.linha(&r.join(" | "), 13, texto)?;
                }
            }
            Body::List { items, ordered } => {
                for (i, item) in (1..).zip(items) {
                    let marca = if *ordered {
                        format!("{i}.")
                    } else {
                        String::from("•")
                    };
                    self.linha(&format!("{marca} {item}"), 13, texto)?;
                }
            }
            Body::Metric {
                label,
                unit,
                emphasis,
                value: Data::Inline(v),
            } => {
                let cor = self.cor(*emphasis);
                let unidade = unit.as_deref().unwrap_or("");
                self.linha(label, 12, fraco)?;
                self.linha(&format!("{} {unidade}", numero(v.value)), 24, cor)?;
                if let Some(d) = v.change {
                    self.linha(&format!("variação {}", numero(d)), 11, fraco)?;
                }
            }
            Body::Progress {
                label,
                emphasis,
                value,
            } => {
                if let Some(l) = label {
                    self.linha(l, 12, fraco)?;
                }
                match value {
                    ProgressValue::Fraction(f) => {
                        let cor = self.cor(*emphasis);
                        let parte = milionesimos(*f).clamp(0, 1_000_000);
                        let largo = i64::from(self.largura.min(LARGO));
                        let w = i32::try_from(parte * largo / 1_000_000).ok()?;
                        let largo = self.largura.min(LARGO);
                        let trilho = self.barra(self.no, largo, 8, self.tema.border)?;
                        self.barra(trilho, w, 8, cor)?;
                    }
                    ProgressValue::Indeterminate => self.linha("Em andamento", 13, texto)?,
                    ProgressValue::Token(_) => self.linha(SEM_DADOS, 12, fraco)?,
                }
            }
            Body::Chart {
                kind,
                data: Data::Inline(d),
            } => {
                for s in &d.series {
                    self.linha(&s.name, 12, fraco)?;
                    self.grafico(*kind, &s.points)?;
                }
            }
            Body::Timeline(eventos) => {
                for e in eventos {
                    let minuto = e.time.div_euclid(60).rem_euclid(24 * 60);
                    let cor = self.cor(e.emphasis);
                    let t = format!("{:02}:{:02} {}", minuto / 60, minuto % 60, e.text);
                    self.linha(&t, 13, cor)?;
                }
            }
            Body::Image { alt, .. } | Body::Media { alt, .. } => {
                self.linha(alt, 13, texto)?;
                self.linha(SEM_DADOS, 12, fraco)?;
            }
            // O formulário é desenhado por `painel`.
            Body::Form { .. } => {}
            Body::Table(_) | Body::Metric { .. } | Body::Chart { .. } | Body::FileGrid { .. } => {
                self.linha(SEM_DADOS, 12, fraco)?;
            }
        }
        Some(())
    }
}

/// Os nós do cartão de uma spec.
pub(crate) struct Montado {
    /// O lugar da barra de título, que o `cartao` desenha.
    pub barra: NodeId,
    /// Os painéis.
    pub corpo: NodeId,
    pub alvos: Vec<Alvo>,
}

/// Os caracteres por linha num cartão de `largura` px lógicos: o da Cabine é
/// mais estreito que a tela.
fn colunas(largura: i32) -> usize {
    let largura = usize::try_from(largura).unwrap_or(0);
    (COLUNAS * largura.min(ESTREITO) / ESTREITO).max(8)
}

/// Põe o lugar da barra de título e os painéis da spec dentro de `pai`, que
/// tem `largura` px lógicos.
pub(crate) fn montar(
    a: &mut Tree,
    pai: NodeId,
    tema: &Theme,
    spec: &Spec,
    cockpit: &Cockpit,
    largura: i32,
) -> Option<Montado> {
    let mut alvos = Vec::new();
    let barra = Style {
        height: Dim::Px(BARRA),
        ..Style::default()
    };
    let barra = a.add(pai, Kind::Box, barra).ok()?;
    let corpo = Style {
        direction: Direction::Column,
        padding: holo::Edges::all(DENTRO),
        gap: 6,
        ..Style::default()
    };
    let corpo = a.add(pai, Kind::Box, corpo).ok()?;
    let largura = largura - 2 * DENTRO;
    let por_linha = match spec.layout {
        Layout::Column => 1,
        Layout::Row => spec.panels.len().min(4),
        Layout::Grid => 2,
    };
    let n = i32::try_from(por_linha.max(1)).ok()?;
    let painel = (largura - 6 * (n - 1)) / n;
    for grupo in spec.panels.chunks(por_linha.max(1)) {
        let linha = Style {
            gap: 6,
            ..Style::default()
        };
        let linha = a.add(corpo, Kind::Box, linha).ok()?;
        for p in grupo {
            let estilo = Style {
                direction: Direction::Column,
                width: Dim::Px(painel),
                padding: holo::Edges::all(6),
                gap: 2,
                border: Some(Border {
                    width: tema.border_width,
                    color: tema.border,
                }),
                radius: tema.radius,
                clip: true,
                ..Style::default()
            };
            let no = a.add(linha, Kind::Box, estilo).ok()?;
            let mut c = Cartao {
                arvore: a,
                no,
                tema,
                colunas: colunas(largura) / por_linha.max(1),
                linhas: 0,
                largura: painel - 12,
                alvos: &mut alvos,
                ultimo: None,
            };
            if let Some(t) = &p.title {
                c.linha(t, 14, tema.accent_2)?;
                c.linhas = 0;
            }
            c.painel(p, &spec.id, cockpit, painel - 12)?;
        }
    }
    Some(Montado {
        barra,
        corpo,
        alvos,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estado::{Estado, Rede};
    use crate::repouso::Tela;
    use holo::Scale;

    #[test]
    fn numero_com_virgula() {
        for (mantissa, scale, texto) in [(125, 1, "12,5"), (-5, 2, "-0,05"), (7, 0, "7")] {
            assert_eq!(numero(Number { mantissa, scale }), texto);
        }
        assert_eq!(corta("abcdef", 4), "abc…");
    }

    #[test]
    fn alturas_incluem_o_zero() {
        let n = |mantissa| Number { mantissa, scale: 0 };
        assert_eq!(alturas(&[n(5), n(10)]), (alloc::vec![500, 1000], 0));
        assert_eq!(alturas(&[n(-10), n(10)]), (alloc::vec![0, 1000], 500));
        assert_eq!(alturas(&[n(-4), n(-2)]), (alloc::vec![0, 500], 1000));
        assert_eq!(alturas(&[n(0)]), (alloc::vec![0], 0));
        assert_eq!(alturas(&[]), (alloc::vec![], 0));
    }

    #[test]
    fn cada_tipo_de_grafico_tem_o_seu_desenho() {
        let quadro = |tipo: &str| {
            let spec = format!(
                r#"{{"hud":1,"id":"g","titulo":"g","layout":"coluna","paineis":[
                {{"tipo":"chart","grafico":"{tipo}","series":[{{"nome":"s","pontos":[1,3,2]}}]}}]}}"#
            );
            let mut c = Cockpit::default();
            c.mostrar(ohud::validate(spec.as_bytes()).unwrap());
            let mut t = Tela::new(640, 452, Scale::default()).unwrap();
            let e = estado();
            c.estado(&e);
            t.desenhar_modo(&c, &e).unwrap().to_vec()
        };
        let [barras, linha, area] = ["barras", "linha", "area"].map(quadro);
        assert!(barras != linha && linha != area && area != barras);
    }

    fn estado() -> Estado {
        Estado {
            cpu: 10,
            cpus: 1,
            ram: 25,
            rede: Rede::Segura,
            dma_isolado: true,
            minuto: None,
        }
    }

    /// 32 painéis iguais, cheios, de cada tipo e em todo layout: o cartão tem
    /// de caber nos nós do `holo`, senão o `cockpit` sai (T-880).
    #[test]
    fn nenhuma_spec_aceita_estoura_os_nos() {
        let lista = |item: &str, n: usize| alloc::vec![item; n].join(",");
        let serie = format!(r#"{{"nome":"s","pontos":[{}]}}"#, lista("1", BARRAS));
        let series = lista(&serie, ohud::MAX_SERIES);
        let campos: Vec<String> = (0..8)
            .map(|i| format!(r#"{{"nome":"c{i}","rotulo":"r","tipo":"marca"}}"#))
            .collect();
        let evento = r#"{"hora":0,"texto":"e"}"#;
        let paineis = [
            format!(r#""tipo":"chart","grafico":"barras","series":[{series}]"#),
            format!(r#""tipo":"chart","grafico":"linha","series":[{series}]"#),
            format!(r#""tipo":"chart","grafico":"area","series":[{series}]"#),
            format!(r#""tipo":"list","itens":[{}]"#, lista(r#""i""#, 16)),
            format!(r#""tipo":"markdown","texto":"{}""#, r"a\n".repeat(16)),
            format!(
                r#""tipo":"table","colunas":["a"],"linhas":[{}]"#,
                lista("[1]", 16)
            ),
            format!(r#""tipo":"timeline","eventos":[{}]"#, lista(evento, 16)),
            format!(
                r#""tipo":"form","id":"fID","enviar":"e","campos":[{}]"#,
                campos.join(",")
            ),
            String::from(r#""tipo":"progress","rotulo":"r","fracao":0.5"#),
            String::from(r#""tipo":"metric","rotulo":"r","valor":1,"variacao":1"#),
        ];
        let e = estado();
        for corpo in &paineis {
            for layout in ["coluna", "linha", "grade"] {
                let todos: Vec<String> = (0..ohud::MAX_PANELS)
                    .map(|i| {
                        let corpo = corpo.replace("fID", &format!("f{i}"));
                        format!(r#"{{"titulo":"t",{corpo}}}"#)
                    })
                    .collect();
                let json = format!(
                    r#"{{"hud":1,"id":"g","titulo":"g","layout":"{layout}","paineis":[{}]}}"#,
                    todos.join(",")
                );
                let mut c = Cockpit::default();
                c.estado(&e);
                c.mostrar(ohud::validate(json.as_bytes()).unwrap());
                let mut t = Tela::new(640, 452, Scale::default()).unwrap();
                assert!(t.desenhar_modo(&c, &e).is_some(), "{layout}: {corpo}");
            }
        }
    }

    /// O que a spec perde em `mostrar` não aparecia: o quadro é o mesmo, e
    /// tabelas compridas não se acumulam na memória (T-880).
    #[test]
    fn mostrar_so_guarda_o_que_se_desenha() {
        let ate =
            |n: usize, f: &dyn Fn(usize) -> String| (0..n).map(f).collect::<Vec<_>>().join(",");
        let linhas = ate(100, &|i| format!("[{i}]"));
        let itens = ate(100, &|i| format!(r#""{i}""#));
        let eventos = ate(100, &|i| format!(r#"{{"hora":{i},"texto":"{i}"}}"#));
        let pontos = ate(500, &|i| format!("{}", i % 97));
        let serie = format!(r#""series":[{{"nome":"s","pontos":[{pontos}]}}]"#);
        let json = format!(
            r#"{{"hud":1,"id":"g","titulo":"g","layout":"grade","paineis":[
            {{"tipo":"table","colunas":["a"],"linhas":[{linhas}]}},
            {{"tipo":"list","ordenada":true,"itens":[{itens}]}},
            {{"tipo":"timeline","eventos":[{eventos}]}},
            {{"tipo":"chart","grafico":"linha",{serie}}},
            {{"tipo":"chart","grafico":"barras",{serie}}}]}}"#
        );
        let spec = ohud::validate(json.as_bytes()).unwrap();
        let e = estado();
        let mut c = Cockpit::default();
        c.estado(&e);
        c.mostrar(spec.clone());
        let mut inteira = c.clone();
        inteira.specs = alloc::vec![spec];
        let quadro = |c: &Cockpit| {
            let mut t = Tela::new(640, 452, Scale::default()).unwrap();
            t.desenhar_modo(c, &e).unwrap().to_vec()
        };
        assert!(quadro(&c) == quadro(&inteira), "o quadro mudou");
        let guardado: Vec<usize> = c.specs[0]
            .panels
            .iter()
            .map(|p| match &p.body {
                Body::Table(Data::Inline(t)) => t.rows.len(),
                Body::List { items, .. } => items.len(),
                Body::Timeline(e) => e.len(),
                Body::Chart {
                    data: Data::Inline(d),
                    ..
                } => d.series[0].points.len(),
                _ => 0,
            })
            .collect();
        let n = LINHAS + 1;
        assert_eq!(guardado, [n, n, n, PONTOS, PONTOS]);
    }
}
