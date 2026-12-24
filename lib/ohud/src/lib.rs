//! `ohud`: validador de HUD Spec (ADR 0077; T-717).
//!
//! A HUD Spec é o JSON com que a IA descreve um painel (SDD 4.2, 11.3 e
//! 11.4). O texto vem de um modelo que pode ter sido manipulado por injeção
//! de prompt, então o validador é parser de entrada hostil: lê com o
//! [`ojson`] (limites de tamanho e profundidade, sem ponto flutuante),
//! confere cada objeto contra um esquema de campos fechados e só devolve uma
//! [`Spec`] se **tudo** estiver certo. Campo, tipo ou valor desconhecido,
//! campo repetido, limite estourado ou texto com caractere de controle
//! recusam a spec inteira ([`Error`]); nunca sai um painel pela metade.
//!
//! O esquema está em `docs/spec/hud-spec.md`; os exemplos de
//! `lib/ohud/testdata/` viram testes e sementes do fuzz.
//!
//! A [`Spec`] não carrega cor, fonte nem posição: só ênfase e nível
//! semânticos (item 5 da ADR). Dados que não são texto curto chegam por
//! token de leitura (`fonte`); aqui só se confere o *nome* do token (o conteúdo
//! é do módulo [`token`]), e o
//! `cockpit` resolve cada um (token ausente vira painel de erro, não falha
//! da spec). Nenhum campo é URL e nenhum painel abre rede (ADR 0041,
//! item 9).

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod reader;
mod schema;
pub mod token;
mod types;

pub use ojson::Number;
pub use types::{
    Body, Cell, ChartData, ChartKind, Control, Data, Emphasis, Event, Field, FieldKind, Layout,
    MediaKind, MetricValue, Panel, ProgressValue, Rows, Series, Spec, TextLevel,
};

/// Versão do esquema aceita (`"hud": 1`).
pub const VERSION: i64 = 1;
/// Painéis por spec.
pub const MAX_PANELS: usize = 32;
/// Bytes de um texto (`text`, rótulos, células, itens).
pub const MAX_TEXT: usize = 4 * 1024;
/// Bytes de um bloco de `markdown`.
pub const MAX_MARKDOWN: usize = 16 * 1024;
/// Bytes do `id` de uma spec ou de um painel.
pub const MAX_ID: usize = 64;
/// Bytes de um título.
pub const MAX_TITLE: usize = 256;
/// Colunas de uma tabela.
pub const MAX_COLUMNS: usize = 64;
/// Linhas de uma tabela.
pub const MAX_ROWS: usize = 1000;
/// Séries de um gráfico.
pub const MAX_SERIES: usize = 8;
/// Pontos de cada série de um gráfico.
pub const MAX_POINTS: usize = 2000;
/// Itens de uma lista.
pub const MAX_ITEMS: usize = 256;
/// Eventos de uma linha do tempo.
pub const MAX_EVENTS: usize = 256;
/// Campos de um formulário.
pub const MAX_FIELDS: usize = 32;
/// Opções de um campo `escolha`.
pub const MAX_OPTIONS: usize = 32;
/// Tokens de leitura distintos citados por uma spec (ADR 0077, item 6).
pub const MAX_SOURCES: usize = 16;

/// Por que a spec foi recusada. Nenhuma variante carrega texto do documento.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// O JSON em si (tamanho, profundidade, gramática, número, texto).
    Json(ojson::Error),
    /// `hud` diferente de [`VERSION`].
    Version,
    /// Chave que o esquema não conhece naquele objeto.
    UnknownField,
    /// A mesma chave duas vezes no mesmo objeto.
    DuplicateField,
    /// Campo obrigatório que falta.
    Missing(&'static str),
    /// `tipo` de painel desconhecido.
    UnknownType,
    /// Valor fora da lista de um campo enumerado.
    UnknownValue(&'static str),
    /// Valor de outro tipo JSON que o esperado.
    WrongType(&'static str),
    /// Passou de um limite fixo.
    Limit(&'static str),
    /// Regra de conteúdo violada (caractere proibido, campo vazio, etc.).
    Invalid(&'static str),
}

impl From<ojson::Error> for Error {
    fn from(e: ojson::Error) -> Self {
        Self::Json(e)
    }
}

/// Confere uma HUD Spec e devolve a árvore tipada.
///
/// A memória usada é proporcional à entrada (no máximo [`ojson::MAX_LEN`]
/// bytes); as estruturas internas nunca passam dos limites acima.
///
/// # Errors
/// [`Error`], na primeira violação encontrada.
pub fn validate(input: &[u8]) -> Result<Spec, Error> {
    schema::spec(input)
}

impl Spec {
    /// Nomes dos tokens de leitura que a spec cita (ADR 0077, item 6).
    #[must_use]
    pub fn sources(&self) -> &[alloc::string::String] {
        &self.sources
    }

    /// O painel com este `id`, se existir.
    #[must_use]
    pub fn panel(&self, id: &str) -> Option<&Panel> {
        self.panels.iter().find(|p| p.id.as_deref() == Some(id))
    }
}

#[cfg(test)]
mod tests;
