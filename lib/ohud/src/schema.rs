//! O esquema da HUD Spec v1: um leitor por componente, todos de campos
//! fechados (ADR 0077, itens 2 a 5). A profundidade das chamadas é a da
//! gramática (documento, painéis, painel, campos), no máximo 8 níveis.

use alloc::string::String;
use alloc::vec::Vec;
use ojson::{Number, Token};

use crate::reader::{KEY_BUF, Reader, key_name};
use crate::types::{
    Body, Cell, ChartData, ChartKind, Control, Data, Emphasis, Event, Field, FieldKind, Layout,
    MediaKind, MetricValue, Panel, ProgressValue, Rows, Series, Spec, TextLevel,
};
use crate::{
    Error, MAX_COLUMNS, MAX_EVENTS, MAX_FIELDS, MAX_ITEMS, MAX_MARKDOWN, MAX_OPTIONS, MAX_PANELS,
    MAX_POINTS, MAX_ROWS, MAX_SERIES, MAX_TEXT, MAX_TITLE, VERSION,
};

/// Guarda o valor de um campo, recusando a segunda aparição da chave.
macro_rules! set {
    ($slot:expr, $value:expr) => {{
        if $slot.is_some() {
            return Err(Error::DuplicateField);
        }
        $slot = Some($value);
    }};
}

/// Desembrulha um campo obrigatório.
macro_rules! need {
    ($slot:expr, $name:literal) => {
        $slot.ok_or(Error::Missing($name))?
    };
}

const EMPHASIS: [(&str, Emphasis); 4] = [
    ("normal", Emphasis::Normal),
    ("sucesso", Emphasis::Success),
    ("aviso", Emphasis::Warning),
    ("perigo", Emphasis::Danger),
];

/// Os doze componentes da v1 (item 4).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Markdown,
    Table,
    List,
    Metric,
    Progress,
    Chart,
    Timeline,
    FileGrid,
    Form,
    Image,
    Media,
}

const KINDS: [(&str, Kind); 12] = [
    ("text", Kind::Text),
    ("markdown", Kind::Markdown),
    ("table", Kind::Table),
    ("list", Kind::List),
    ("metric", Kind::Metric),
    ("progress", Kind::Progress),
    ("chart", Kind::Chart),
    ("timeline", Kind::Timeline),
    ("file-grid", Kind::FileGrid),
    ("form", Kind::Form),
    ("image", Kind::Image),
    ("media", Kind::Media),
];

/// Documento inteiro.
pub fn spec(input: &[u8]) -> Result<Spec, Error> {
    let mut rd = Reader::new(input)?;
    rd.start_object("spec")?;
    let (mut version, mut id, mut title, mut layout) = (None, None, None, None);
    let mut panels: Option<Vec<Panel>> = None;
    let mut ids = Vec::new();
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        match key_name(k, &mut buf) {
            "hud" => {
                let n = rd.number("hud")?;
                if n.to_i64() != Some(VERSION) {
                    return Err(Error::Version);
                }
                set!(version, ());
            }
            "id" => set!(id, rd.id()?),
            "titulo" => set!(title, rd.name("titulo", MAX_TITLE)?),
            "layout" => set!(
                layout,
                rd.pick(
                    "layout",
                    &[
                        ("coluna", Layout::Column),
                        ("linha", Layout::Row),
                        ("grade", Layout::Grid)
                    ]
                )?
            ),
            "paineis" => set!(panels, panel_list(&mut rd, &mut ids)?),
            _ => return Err(Error::UnknownField),
        }
    }
    rd.p.finish()?;
    need!(version, "hud");
    Ok(Spec {
        id: need!(id, "id"),
        title: need!(title, "titulo"),
        layout: need!(layout, "layout"),
        panels: need!(panels, "paineis"),
        sources: rd.sources,
    })
}

fn panel_list(rd: &mut Reader<'_>, ids: &mut Vec<String>) -> Result<Vec<Panel>, Error> {
    rd.start_array("paineis")?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        if !matches!(t, Token::StartObject) {
            return Err(Error::WrongType("painel"));
        }
        if out.len() == MAX_PANELS {
            return Err(Error::Limit("paineis"));
        }
        out.push(panel(rd, ids)?);
    }
    if out.is_empty() {
        return Err(Error::Invalid("paineis"));
    }
    Ok(out)
}

/// O `tipo` do objeto que acabou de abrir, lido numa cópia do leitor: o
/// campo pode vir em qualquer ordem, e cada tipo tem os seus campos.
fn peek_kind(rd: &Reader<'_>) -> Result<Kind, Error> {
    let mut q = rd.p.clone();
    let mut buf = [0; KEY_BUF];
    loop {
        match q.next_token()? {
            Some(Token::Key(k)) if key_name(k, &mut buf) == "tipo" => {
                let Some(Token::Str(s)) = q.next_token()? else {
                    return Err(Error::WrongType("tipo"));
                };
                return KINDS
                    .iter()
                    .find(|(n, _)| s.eq_str(n))
                    .map(|&(_, k)| k)
                    .ok_or(Error::UnknownType);
            }
            Some(Token::Key(_)) => q.skip_value()?,
            Some(Token::EndObject) => return Err(Error::Missing("tipo")),
            _ => return Err(Error::WrongType("painel")),
        }
    }
}

/// Campos que todo painel aceita.
#[derive(Default)]
struct Common {
    kind_seen: bool,
    id: Option<String>,
    title: Option<String>,
}

impl Common {
    /// Consome o valor se a chave for comum a todos os painéis.
    fn take(&mut self, rd: &mut Reader<'_>, name: &str) -> Result<bool, Error> {
        match name {
            "tipo" => {
                if self.kind_seen {
                    return Err(Error::DuplicateField);
                }
                self.kind_seen = true;
                // Já conferido por `peek_kind`.
                rd.tok()?;
            }
            "id" => set!(self.id, rd.id()?),
            "titulo" => set!(self.title, rd.name("titulo", MAX_TITLE)?),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn panel(rd: &mut Reader<'_>, ids: &mut Vec<String>) -> Result<Panel, Error> {
    let kind = peek_kind(rd)?;
    let mut c = Common::default();
    let body = match kind {
        Kind::Text => text(rd, &mut c)?,
        Kind::Markdown => markdown(rd, &mut c)?,
        Kind::Table => table(rd, &mut c)?,
        Kind::List => list(rd, &mut c)?,
        Kind::Metric => metric(rd, &mut c)?,
        Kind::Progress => progress(rd, &mut c)?,
        Kind::Chart => chart(rd, &mut c)?,
        Kind::Timeline => timeline(rd, &mut c)?,
        Kind::FileGrid => file_grid(rd, &mut c)?,
        Kind::Form => form(rd, &mut c)?,
        Kind::Image => image(rd, &mut c)?,
        Kind::Media => media(rd, &mut c)?,
    };
    // O formulário é endereçado pelo `id` do painel (item 8).
    if kind == Kind::Form && c.id.is_none() {
        return Err(Error::Missing("id"));
    }
    if let Some(id) = &c.id {
        if ids.contains(id) {
            return Err(Error::Invalid("id"));
        }
        ids.push(id.clone());
    }
    Ok(Panel {
        id: c.id,
        title: c.title,
        body,
    })
}

fn text(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut text, mut level, mut emphasis) = (None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "texto" => set!(text, rd.block("texto", MAX_TEXT)?),
            "nivel" => set!(
                level,
                rd.pick(
                    "nivel",
                    &[
                        ("titulo", TextLevel::Title),
                        ("subtitulo", TextLevel::Subtitle),
                        ("corpo", TextLevel::Body),
                        ("legenda", TextLevel::Caption)
                    ]
                )?
            ),
            "enfase" => set!(emphasis, rd.pick("enfase", &EMPHASIS)?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::Text {
        text: need!(text, "texto"),
        level: level.unwrap_or_default(),
        emphasis: emphasis.unwrap_or_default(),
    })
}

fn markdown(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let mut text: Option<String> = None;
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "texto" => set!(text, rd.block("texto", MAX_MARKDOWN)?),
            _ => return Err(Error::UnknownField),
        }
    }
    let text = need!(text, "texto");
    // Imagem em markdown não existe na v1 (item 4): nada de buscar bytes.
    if text.contains("![") {
        return Err(Error::Invalid("markdown"));
    }
    Ok(Body::Markdown(text))
}

/// Vetor de textos de uma linha, de 1 até `max_count`.
fn texts(
    rd: &mut Reader<'_>,
    what: &'static str,
    max_each: usize,
    max_count: usize,
) -> Result<Vec<String>, Error> {
    rd.start_array(what)?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        if out.len() == max_count {
            return Err(Error::Limit(what));
        }
        out.push(Reader::text_of(t, what, max_each, false)?);
    }
    if out.is_empty() {
        return Err(Error::Invalid(what));
    }
    Ok(out)
}

fn rows(rd: &mut Reader<'_>) -> Result<Vec<Vec<Cell>>, Error> {
    rd.start_array("linhas")?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        if !matches!(t, Token::StartArray) {
            return Err(Error::WrongType("linha"));
        }
        if out.len() == MAX_ROWS {
            return Err(Error::Limit("linhas"));
        }
        let mut row = Vec::new();
        while let Some(t) = rd.elem()? {
            if row.len() == MAX_COLUMNS {
                return Err(Error::Limit("colunas"));
            }
            row.push(match t {
                Token::Null => Cell::Empty,
                Token::Num(n) => Cell::Number(n),
                t => Cell::Text(Reader::text_of(t, "celula", MAX_TEXT, false)?),
            });
        }
        out.push(row);
    }
    Ok(out)
}

fn table(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut columns, mut lines, mut source) = (None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "colunas" => set!(columns, texts(rd, "colunas", MAX_TITLE, MAX_COLUMNS)?),
            "linhas" => set!(lines, rows(rd)?),
            "fonte" => set!(source, rd.source()?),
            _ => return Err(Error::UnknownField),
        }
    }
    match (source, columns, lines) {
        (Some(s), None, None) => Ok(Body::Table(Data::Token(s))),
        (Some(_), _, _) => Err(Error::Invalid("fonte")),
        (None, Some(columns), Some(rows)) => {
            if rows.iter().any(|r| r.len() != columns.len()) {
                return Err(Error::Invalid("linhas"));
            }
            Ok(Body::Table(Data::Inline(Rows { columns, rows })))
        }
        (None, None, _) => Err(Error::Missing("colunas")),
        (None, Some(_), None) => Err(Error::Missing("linhas")),
    }
}

fn list(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut items, mut ordered) = (None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "itens" => set!(items, texts(rd, "itens", MAX_TEXT, MAX_ITEMS)?),
            "ordenada" => set!(ordered, rd.boolean("ordenada")?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::List {
        items: need!(items, "itens"),
        ordered: ordered.unwrap_or(false),
    })
}

fn metric(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut label, mut value, mut change, mut unit, mut source, mut emphasis) =
        (None, None, None, None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "rotulo" => set!(label, rd.name("rotulo", MAX_TITLE)?),
            "valor" => set!(value, rd.number("valor")?),
            "variacao" => set!(change, rd.number("variacao")?),
            "unidade" => set!(unit, rd.text("unidade", 32)?),
            "fonte" => set!(source, rd.source()?),
            "enfase" => set!(emphasis, rd.pick("enfase", &EMPHASIS)?),
            _ => return Err(Error::UnknownField),
        }
    }
    let value = match (source, value) {
        (Some(s), None) if change.is_none() => Data::Token(s),
        (Some(_), _) => return Err(Error::Invalid("fonte")),
        (None, v) => Data::Inline(MetricValue {
            value: need!(v, "valor"),
            change,
        }),
    };
    Ok(Body::Metric {
        label: need!(label, "rotulo"),
        unit,
        emphasis: emphasis.unwrap_or_default(),
        value,
    })
}

fn progress(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut label, mut fraction, mut indeterminate, mut source, mut emphasis) =
        (None, None, None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "rotulo" => set!(label, rd.text("rotulo", MAX_TITLE)?),
            "fracao" => {
                let n = rd.number("fracao")?;
                if n < Number::int(0) || n > Number::int(1) {
                    return Err(Error::Limit("fracao"));
                }
                set!(fraction, n);
            }
            "indeterminado" => {
                // Só `true` diz algo: `false` seria um segundo jeito de não dizer.
                if !rd.boolean("indeterminado")? {
                    return Err(Error::Invalid("indeterminado"));
                }
                set!(indeterminate, ());
            }
            "fonte" => set!(source, rd.source()?),
            "enfase" => set!(emphasis, rd.pick("enfase", &EMPHASIS)?),
            _ => return Err(Error::UnknownField),
        }
    }
    let value = match (fraction, indeterminate, source) {
        (Some(n), None, None) => ProgressValue::Fraction(n),
        (None, Some(()), None) => ProgressValue::Indeterminate,
        (None, None, Some(s)) => ProgressValue::Token(s),
        (None, None, None) => return Err(Error::Missing("fracao")),
        _ => return Err(Error::Invalid("progress")),
    };
    Ok(Body::Progress {
        label,
        emphasis: emphasis.unwrap_or_default(),
        value,
    })
}

fn series(rd: &mut Reader<'_>) -> Result<Vec<Series>, Error> {
    rd.start_array("series")?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        if !matches!(t, Token::StartObject) {
            return Err(Error::WrongType("serie"));
        }
        if out.len() == MAX_SERIES {
            return Err(Error::Limit("series"));
        }
        let (mut name, mut points) = (None, None);
        let mut buf = [0; KEY_BUF];
        while let Some(k) = rd.key()? {
            match key_name(k, &mut buf) {
                "nome" => set!(name, rd.name("nome", MAX_TITLE)?),
                "pontos" => set!(points, numbers(rd)?),
                _ => return Err(Error::UnknownField),
            }
        }
        out.push(Series {
            name: need!(name, "nome"),
            points: need!(points, "pontos"),
        });
    }
    if out.is_empty() {
        return Err(Error::Invalid("series"));
    }
    Ok(out)
}

fn numbers(rd: &mut Reader<'_>) -> Result<Vec<Number>, Error> {
    rd.start_array("pontos")?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        if out.len() == MAX_POINTS {
            return Err(Error::Limit("pontos"));
        }
        out.push(Reader::number_of(t, "pontos")?);
    }
    if out.is_empty() {
        return Err(Error::Invalid("pontos"));
    }
    Ok(out)
}

fn chart(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut kind, mut lines, mut labels, mut source) = (None, None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "grafico" => set!(
                kind,
                rd.pick(
                    "grafico",
                    &[
                        ("linha", ChartKind::Line),
                        ("barras", ChartKind::Bars),
                        ("area", ChartKind::Area)
                    ]
                )?
            ),
            "series" => set!(lines, series(rd)?),
            "rotulos" => set!(labels, texts(rd, "rotulos", MAX_TITLE, MAX_POINTS)?),
            "fonte" => set!(source, rd.source()?),
            _ => return Err(Error::UnknownField),
        }
    }
    let data = match (source, lines) {
        (Some(s), None) if labels.is_none() => Data::Token(s),
        (Some(_), _) => return Err(Error::Invalid("fonte")),
        (None, lines) => {
            let series = need!(lines, "series");
            let labels = labels.unwrap_or_default();
            // Todas as séries têm o mesmo número de pontos, e os rótulos, um por ponto.
            let n = series[0].points.len();
            if series.iter().any(|s| s.points.len() != n)
                || (!labels.is_empty() && labels.len() != n)
            {
                return Err(Error::Invalid("pontos"));
            }
            Data::Inline(ChartData { labels, series })
        }
    };
    Ok(Body::Chart {
        kind: need!(kind, "grafico"),
        data,
    })
}

fn timeline(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let mut events: Option<Vec<Event>> = None;
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "eventos" => set!(events, event_list(rd)?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::Timeline(need!(events, "eventos")))
}

fn event_list(rd: &mut Reader<'_>) -> Result<Vec<Event>, Error> {
    rd.start_array("eventos")?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        if !matches!(t, Token::StartObject) {
            return Err(Error::WrongType("evento"));
        }
        if out.len() == MAX_EVENTS {
            return Err(Error::Limit("eventos"));
        }
        let (mut time, mut text, mut emphasis) = (None, None, None);
        let mut buf = [0; KEY_BUF];
        while let Some(k) = rd.key()? {
            match key_name(k, &mut buf) {
                // Até 9999-12-31, como os certificados.
                "hora" => set!(time, rd.int("hora", 0, 253_402_300_799)?),
                "texto" => set!(text, rd.name("texto", MAX_TEXT)?),
                "enfase" => set!(emphasis, rd.pick("enfase", &EMPHASIS)?),
                _ => return Err(Error::UnknownField),
            }
        }
        out.push(Event {
            time: need!(time, "hora"),
            text: need!(text, "texto"),
            emphasis: emphasis.unwrap_or_default(),
        });
    }
    if out.is_empty() {
        return Err(Error::Invalid("eventos"));
    }
    Ok(out)
}

fn file_grid(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let mut source = None;
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "fonte" => set!(source, rd.source()?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::FileGrid {
        source: need!(source, "fonte"),
    })
}

fn image(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut source, mut alt) = (None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "fonte" => set!(source, rd.source()?),
            "descricao" => set!(alt, rd.name("descricao", MAX_TITLE)?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::Image {
        source: need!(source, "fonte"),
        alt: need!(alt, "descricao"),
    })
}

fn media(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut kind, mut source, mut alt, mut controls) = (None, None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "midia" => set!(
                kind,
                rd.pick(
                    "midia",
                    &[("audio", MediaKind::Audio), ("video", MediaKind::Video)]
                )?
            ),
            "fonte" => set!(source, rd.source()?),
            "descricao" => set!(alt, rd.name("descricao", MAX_TITLE)?),
            "controles" => set!(controls, control_list(rd)?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::Media {
        kind: need!(kind, "midia"),
        source: need!(source, "fonte"),
        alt: need!(alt, "descricao"),
        controls: controls.unwrap_or_default(),
    })
}

fn control_list(rd: &mut Reader<'_>) -> Result<Vec<Control>, Error> {
    const ALL: [(&str, Control); 5] = [
        ("tocar", Control::Play),
        ("pausar", Control::Pause),
        ("parar", Control::Stop),
        ("anterior", Control::Previous),
        ("proximo", Control::Next),
    ];
    rd.start_array("controles")?;
    let mut out = Vec::new();
    while let Some(t) = rd.elem()? {
        let Token::Str(s) = t else {
            return Err(Error::WrongType("controles"));
        };
        let Some(&(_, ctl)) = ALL.iter().find(|(n, _)| s.eq_str(n)) else {
            return Err(Error::UnknownValue("controles"));
        };
        if out.contains(&ctl) {
            return Err(Error::Invalid("controles"));
        }
        out.push(ctl);
    }
    Ok(out)
}

fn form(rd: &mut Reader<'_>, c: &mut Common) -> Result<Body, Error> {
    let (mut fields, mut submit) = (None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        let name = key_name(k, &mut buf);
        if c.take(rd, name)? {
            continue;
        }
        match name {
            "campos" => set!(fields, field_list(rd)?),
            "enviar" => set!(submit, rd.name("enviar", 64)?),
            _ => return Err(Error::UnknownField),
        }
    }
    Ok(Body::Form {
        fields: need!(fields, "campos"),
        submit: need!(submit, "enviar"),
    })
}

fn field_list(rd: &mut Reader<'_>) -> Result<Vec<Field>, Error> {
    rd.start_array("campos")?;
    let mut out: Vec<Field> = Vec::new();
    while let Some(t) = rd.elem()? {
        if !matches!(t, Token::StartObject) {
            return Err(Error::WrongType("campo"));
        }
        if out.len() == MAX_FIELDS {
            return Err(Error::Limit("campos"));
        }
        let f = field(rd)?;
        if out.iter().any(|o| o.name == f.name) {
            return Err(Error::Invalid("nome"));
        }
        out.push(f);
    }
    if out.is_empty() {
        return Err(Error::Invalid("campos"));
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum FieldType {
    Text,
    Number,
    Choice,
    Check,
    Date,
}

fn field(rd: &mut Reader<'_>) -> Result<Field, Error> {
    let (mut name, mut label, mut kind, mut required) = (None, None, None, None);
    let (mut min, mut max, mut options) = (None, None, None);
    let mut buf = [0; KEY_BUF];
    while let Some(k) = rd.key()? {
        match key_name(k, &mut buf) {
            "nome" => {
                let n = rd.name("nome", 32)?;
                let ok = n.as_bytes()[0].is_ascii_lowercase()
                    && n.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
                if !ok {
                    return Err(Error::Invalid("nome"));
                }
                set!(name, n);
            }
            "rotulo" => set!(label, rd.name("rotulo", MAX_TITLE)?),
            "tipo" => set!(
                kind,
                rd.pick(
                    "tipo",
                    &[
                        ("texto", FieldType::Text),
                        ("numero", FieldType::Number),
                        ("escolha", FieldType::Choice),
                        ("marca", FieldType::Check),
                        ("data", FieldType::Date)
                    ]
                )?
            ),
            "obrigatorio" => set!(required, rd.boolean("obrigatorio")?),
            "min" => set!(min, rd.number("min")?),
            "max" => set!(max, rd.number("max")?),
            "opcoes" => set!(options, option_list(rd)?),
            _ => return Err(Error::UnknownField),
        }
    }
    let kind = match need!(kind, "tipo") {
        FieldType::Text if min.is_none() && options.is_none() => {
            let max = max
                .map_or(Some(256), Number::to_i64)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| (1..=MAX_TEXT).contains(n))
                .ok_or(Error::Limit("max"))?;
            FieldKind::Text { max }
        }
        FieldType::Number if options.is_none() => {
            if matches!((min, max), (Some(a), Some(b)) if a > b) {
                return Err(Error::Invalid("min"));
            }
            FieldKind::Number { min, max }
        }
        FieldType::Choice if min.is_none() && max.is_none() => FieldKind::Choice {
            options: need!(options, "opcoes"),
        },
        FieldType::Check if min.is_none() && max.is_none() && options.is_none() => FieldKind::Check,
        FieldType::Date if min.is_none() && max.is_none() && options.is_none() => FieldKind::Date,
        _ => return Err(Error::Invalid("campo")),
    };
    Ok(Field {
        name: need!(name, "nome"),
        label: need!(label, "rotulo"),
        required: required.unwrap_or(false),
        kind,
    })
}

fn option_list(rd: &mut Reader<'_>) -> Result<Vec<String>, Error> {
    let out = texts(rd, "opcoes", 64, MAX_OPTIONS)?;
    if out
        .iter()
        .enumerate()
        .any(|(i, o)| o.is_empty() || out[..i].contains(o))
    {
        return Err(Error::Invalid("opcoes"));
    }
    Ok(out)
}
