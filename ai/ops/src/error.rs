//! Erros de um plano. A mensagem volta ao planejador (ADR 0085, item 3).

use alloc::string::String;
use core::fmt;

use crate::ast::Pos;
use crate::types::Type;

/// Por que o plano foi recusado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// Mais de [`crate::MAX_PLAN_LEN`] bytes.
    TooLarge,
    /// Os bytes não são UTF-8 válido.
    Utf8,
    /// Caractere de controle ou de direção no texto do plano.
    ForbiddenChar,
    /// Caractere, texto ou escape que não forma um símbolo da linguagem.
    Token,
    /// Faltou o que a gramática pede.
    Expected(&'static str),
    /// Mais de [`crate::MAX_STATEMENTS`] instruções.
    TooManyStatements,
    /// Mais de [`crate::MAX_NESTING`] blocos aninhados.
    TooDeep,
    /// Expressão mais alta que [`crate::MAX_EXPR_DEPTH`].
    ExprTooDeep,
    /// Lista com mais de [`crate::MAX_LIST`] itens.
    ListTooLong,
    /// Lista vazia escrita no plano: não há como saber o tipo dos itens.
    EmptyList,
    /// Número fora dos limites do decimal exato.
    Number,
    /// `date(...)` que não é uma data `AAAA-MM-DD` escrita no plano.
    Date,
    /// Variável que não existe neste ponto.
    UnknownVariable(String),
    /// Nome já declarado, ou reservado: variáveis não são reatribuídas.
    Redeclared(String),
    /// Ferramenta ou função que não existe.
    UnknownTool(String),
    /// Método que não existe (só há `len`).
    UnknownMethod(String),
    /// Campo que o registro não tem.
    UnknownField(String),
    /// Nome de esquema do leitor que não existe.
    UnknownSchema(String),
    /// Tipo errado.
    Mismatch {
        /// O que cabia ali.
        expected: &'static str,
        /// O que foi escrito.
        found: Type,
    },
    /// Argumento de mais, de menos, repetido, desconhecido ou fora de ordem.
    Argument(String),
    /// Chamada com efeito dentro de uma expressão.
    NestedCall(String),
    /// `let` de uma chamada que não devolve valor.
    NoValue(String),
    /// `today()` ou `date()` soltos, como instrução.
    UnusedValue,
}

/// Um erro e onde ele está.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// Motivo.
    pub kind: ErrorKind,
    /// Linha e coluna, a partir de 1.
    pub pos: Pos,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use ErrorKind as K;
        write!(f, "linha {}, coluna {}: ", self.pos.line, self.pos.col)?;
        match &self.kind {
            K::TooLarge => f.write_str("plano maior que 16 KiB"),
            K::Utf8 => f.write_str("o plano não é UTF-8 válido"),
            K::ForbiddenChar => f.write_str("caractere de controle ou de direção"),
            K::Token => f.write_str("símbolo ou texto inválido"),
            K::Expected(what) => write!(f, "esperava {what}"),
            K::TooManyStatements => f.write_str("mais de 64 instruções"),
            K::TooDeep => f.write_str("mais de 4 blocos aninhados"),
            K::ExprTooDeep => f.write_str("expressão complexa demais"),
            K::ListTooLong => f.write_str("lista com mais de 256 itens"),
            K::EmptyList => f.write_str("lista vazia não tem tipo"),
            K::Number => f.write_str("número fora dos limites"),
            K::Date => f.write_str("date() pede um texto AAAA-MM-DD de uma data que existe"),
            K::UnknownVariable(n) => write!(f, "variável desconhecida: {n}"),
            K::Redeclared(n) => write!(f, "nome já usado ou reservado: {n}"),
            K::UnknownTool(n) => write!(f, "ferramenta desconhecida: {n}"),
            K::UnknownMethod(n) => write!(f, "método desconhecido: {n}"),
            K::UnknownField(n) => write!(f, "campo desconhecido: {n}"),
            K::UnknownSchema(n) => write!(f, "esquema desconhecido: {n}"),
            K::Mismatch { expected, found } => {
                write!(f, "tipo errado: esperava {expected}, veio {found}")
            }
            K::Argument(n) => write!(f, "argumento errado: {n}"),
            K::NestedCall(n) => write!(
                f,
                "a chamada {n} só pode ficar sozinha na instrução ou logo depois de `let x =`"
            ),
            K::NoValue(n) => write!(f, "{n} não devolve valor"),
            K::UnusedValue => f.write_str("valor sem uso"),
        }
    }
}
