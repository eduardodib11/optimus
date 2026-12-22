//! Árvore tipada que o validador devolve.

use alloc::string::String;
use alloc::vec::Vec;
use ojson::Number;

/// Disposição dos painéis (item 2 da ADR 0077).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Um embaixo do outro.
    Column,
    /// Um ao lado do outro.
    Row,
    /// Em grade.
    Grid,
}

/// Ênfase semântica (item 5): o tema traduz em cor e forma.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Emphasis {
    /// Sem destaque.
    #[default]
    Normal,
    /// Deu certo.
    Success,
    /// Pede atenção.
    Warning,
    /// Perigo ou falha.
    Danger,
}

/// Nível semântico de um `text`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextLevel {
    /// Título.
    Title,
    /// Subtítulo.
    Subtitle,
    /// Body do texto.
    #[default]
    Body,
    /// Legenda.
    Caption,
}

/// Dado que vem na spec ou por token de leitura.
#[derive(Clone, Debug, PartialEq)]
pub enum Data<T> {
    /// Escrito na própria spec.
    Inline(T),
    /// Nome local de um token de leitura.
    Token(String),
}

/// Célula de uma tabela.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// `null`.
    Empty,
    /// Texto.
    Text(String),
    /// Número.
    Number(Number),
}

/// Linhas e colunas de uma tabela escrita na spec.
#[derive(Clone, Debug, PartialEq)]
pub struct Rows {
    /// Cabeçalhos.
    pub columns: Vec<String>,
    /// Linhas, todas com `columns.len()` células.
    pub rows: Vec<Vec<Cell>>,
}

/// Tipo de um gráfico.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartKind {
    /// Linha.
    Line,
    /// Barras.
    Bars,
    /// Área.
    Area,
}

/// Uma série de um gráfico.
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    /// Nome.
    pub name: String,
    /// Pontos.
    pub points: Vec<Number>,
}

/// Gráfico escrito na spec: séries com o mesmo número de pontos.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartData {
    /// Rótulos do eixo, vazio ou um por ponto.
    pub labels: Vec<String>,
    /// De 1 a [`crate::MAX_SERIES`] séries.
    pub series: Vec<Series>,
}

/// Valor de um `progress`.
#[derive(Clone, Debug, PartialEq)]
pub enum ProgressValue {
    /// Fração de 0 a 1.
    Fraction(Number),
    /// Sem previsão.
    Indeterminate,
    /// Vem de um token.
    Token(String),
}

/// Valor de um `metric` escrito na spec.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricValue {
    /// Valor.
    pub value: Number,
    /// Variação em relação ao anterior.
    pub change: Option<Number>,
}

/// Um evento de uma linha do tempo.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// Segundos desde 1970-01-01 UTC.
    pub time: i64,
    /// Texto.
    pub text: String,
    /// Ênfase.
    pub emphasis: Emphasis,
}

/// Tipo de um campo de formulário.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    /// Texto de até `max` bytes.
    Text {
        /// Tamanho máximo, em bytes.
        max: usize,
    },
    /// Número dentro de um intervalo opcional.
    Number {
        /// Mínimo.
        min: Option<Number>,
        /// Máximo.
        max: Option<Number>,
    },
    /// Uma opção da lista.
    Choice {
        /// Opções, distintas.
        options: Vec<String>,
    },
    /// Caixa de marcar.
    Check,
    /// Data `AAAA-MM-DD`.
    Date,
}

/// Campo de um formulário.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// Nome do campo no pedido ao `ai-exec`, único no formulário.
    pub name: String,
    /// Rótulo mostrado.
    pub label: String,
    /// Se o envio exige o campo.
    pub required: bool,
    /// Tipo e restrições.
    pub kind: FieldKind,
}

/// Tipo de mídia de um painel `media`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// Áudio.
    Audio,
    /// Vídeo.
    Video,
}

/// Controle de um painel `media`; cada um vira um pedido (item 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// Tocar.
    Play,
    /// Pausar.
    Pause,
    /// Parar.
    Stop,
    /// Faixa anterior.
    Previous,
    /// Próxima faixa.
    Next,
}

/// O conteúdo de um painel, um por componente da v1 (item 4).
#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    /// `text`.
    Text {
        /// Texto puro.
        text: String,
        /// Nível semântico.
        level: TextLevel,
        /// Ênfase.
        emphasis: Emphasis,
    },
    /// `markdown`: o subconjunto do `CommonMark` da ADR, sem imagem.
    Markdown(String),
    /// `table`.
    Table(Data<Rows>),
    /// `list`.
    List {
        /// Itens.
        items: Vec<String>,
        /// Numerada.
        ordered: bool,
    },
    /// `metric`.
    Metric {
        /// Rótulo.
        label: String,
        /// Unidade (`%`, `MiB`...).
        unit: Option<String>,
        /// Ênfase.
        emphasis: Emphasis,
        /// Valor ou token.
        value: Data<MetricValue>,
    },
    /// `progress`.
    Progress {
        /// Rótulo.
        label: Option<String>,
        /// Ênfase.
        emphasis: Emphasis,
        /// Valor.
        value: ProgressValue,
    },
    /// `chart`.
    Chart {
        /// Tipo.
        kind: ChartKind,
        /// Séries ou token.
        data: Data<ChartData>,
    },
    /// `timeline`.
    Timeline(Vec<Event>),
    /// `file-grid`: as entradas vêm de um token de diretório.
    FileGrid {
        /// Token.
        source: String,
    },
    /// `form`: o `id` do painel é o do formulário.
    Form {
        /// Campos.
        fields: Vec<Field>,
        /// Texto do botão de envio.
        submit: String,
    },
    /// `image`: só por token.
    Image {
        /// Token.
        source: String,
        /// Descrição para leitores de tela.
        alt: String,
    },
    /// `media`: quadro de capa por token e controles.
    Media {
        /// Áudio ou vídeo.
        kind: MediaKind,
        /// Token do quadro de capa.
        source: String,
        /// Descrição para leitores de tela.
        alt: String,
        /// Controles, sem repetição.
        controls: Vec<Control>,
    },
}

/// Um painel da spec.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    /// Identificador, único na spec (obrigatório no `form`).
    pub id: Option<String>,
    /// Título.
    pub title: Option<String>,
    /// Conteúdo.
    pub body: Body,
}

/// Uma HUD Spec validada.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    /// Identificador; uma spec nova com o mesmo `id` substitui a anterior.
    pub id: String,
    /// Título.
    pub title: String,
    /// Disposição.
    pub layout: Layout,
    /// De 1 a [`crate::MAX_PANELS`] painéis.
    pub panels: Vec<Panel>,
    pub(crate) sources: Vec<String>,
}
