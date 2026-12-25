//! Tipos, esquemas do leitor e a forma do catálogo de ferramentas.
//!
//! Tudo é `'static` e `Copy`: o catálogo é fixo na imagem (ADR 0085, item
//! 11) e gerado no build pelo `oidlc` (T-832).

use core::fmt;

use opl::Labels;

/// O tipo de um valor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    /// `texto`.
    Text,
    /// `numero`: decimal exato.
    Number,
    /// `logico`.
    Bool,
    /// `data`.
    Date,
    /// `lista<T>`.
    List(&'static Type),
    /// `registro` com nome e campos fixos.
    Record(&'static Record),
}

/// Um registro.
#[derive(Debug, PartialEq, Eq)]
pub struct Record {
    /// Nome que aparece nas mensagens.
    pub name: &'static str,
    /// Campos, na ordem.
    pub fields: &'static [(&'static str, Type)],
}

impl Record {
    /// O tipo de um campo.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<Type> {
        self.fields.iter().find(|f| f.0 == name).map(|f| f.1)
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text => f.write_str("texto"),
            Self::Number => f.write_str("numero"),
            Self::Bool => f.write_str("logico"),
            Self::Date => f.write_str("data"),
            Self::List(t) => write!(f, "lista<{t}>"),
            Self::Record(r) => f.write_str(r.name),
        }
    }
}

/// O que um parâmetro aceita.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Param {
    /// Um valor deste tipo.
    Value(Type),
    /// Qualquer valor.
    Any,
    /// O nome de um dos [`SCHEMAS`].
    Schema,
}

/// O que uma chamada devolve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ret {
    /// Nada: não cabe em `let`.
    Nothing,
    /// Um valor deste tipo.
    Value(Type),
    /// O registro do esquema passado no argumento [`Param::Schema`].
    Schema,
}

/// O que o retorno de uma ferramenta acrescenta à origem dos argumentos (ADR
/// 0085, itens 8 a 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Sempre estas etiquetas. Sem nenhuma, o retorno só depende dos argumentos
    /// (`calc.eval`), e não do que os passos anteriores mudaram.
    Fixed(Labels),
    /// As gravadas no arquivo ou na memória: quem executa o passo as põe no
    /// valor. Um valor com parte sem etiqueta é `EXTERNAL`.
    Stored,
}

/// Uma ferramenta como o plano a vê (o parâmetro `auth` não aparece).
#[derive(Clone, Copy, Debug)]
pub struct Tool {
    /// Nome `espaco.nome`, como `files.list`.
    pub name: &'static str,
    /// Parâmetros; todos obrigatórios.
    pub params: &'static [(&'static str, Param)],
    /// Retorno.
    pub ret: Ret,
    /// Origem do retorno.
    pub origin: Origin,
    /// `true` se ela muda algo que outra ferramenta pode ler (toda classe
    /// acima de R0).
    pub effect: bool,
}

/// As ferramentas que um plano pode chamar.
pub type Catalog<'a> = &'a [Tool];

const TEXTS: Type = Type::List(&Type::Text);

const PERSON: Record = Record {
    name: "Pessoa",
    fields: &[
        ("nome", Type::Text),
        ("email", Type::Text),
        ("telefone", Type::Text),
    ],
};

const APPOINTMENT: Record = Record {
    name: "Compromisso",
    fields: &[("data", Type::Date), ("descricao", Type::Text)],
};

/// Os seis esquemas do leitor (ADR 0085, item 8). A T-844 os preenche.
pub const SCHEMAS: [Record; 6] = [
    Record {
        name: "Resumo",
        fields: &[
            ("texto", Type::Text),
            ("pontos", TEXTS),
            ("urgentes", TEXTS),
        ],
    },
    Record {
        name: "Fatos",
        fields: &[("fatos", TEXTS)],
    },
    Record {
        name: "Contatos",
        fields: &[("pessoas", Type::List(&Type::Record(&PERSON)))],
    },
    Record {
        name: "Compromissos",
        fields: &[("itens", Type::List(&Type::Record(&APPOINTMENT)))],
    },
    Record {
        name: "Tabela",
        fields: &[("colunas", TEXTS), ("linhas", Type::List(&TEXTS))],
    },
    Record {
        name: "Resposta",
        fields: &[("resposta", Type::Text), ("encontrada", Type::Bool)],
    },
];

/// O esquema com este nome.
pub(crate) fn schema(name: &str) -> Option<&'static Record> {
    const ALL: &[Record] = &SCHEMAS;
    ALL.iter().find(|r| r.name == name)
}
