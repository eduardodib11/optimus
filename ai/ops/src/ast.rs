//! Árvore de um plano.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use ojson::Number;

/// Posição no texto do plano, a partir de 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pos {
    /// Linha.
    pub line: u32,
    /// Coluna, em caracteres.
    pub col: u32,
}

/// `plan "..." { ... }`.
#[derive(Clone, Debug)]
pub struct Plan {
    /// A descrição escrita pelo planejador.
    pub title: String,
    /// As instruções, na ordem.
    pub body: Vec<Stmt>,
}

/// Uma instrução: dá no máximo um passo.
#[derive(Clone, Debug)]
pub struct Stmt {
    /// Onde começa.
    pub pos: Pos,
    /// O que é.
    pub kind: StmtKind,
}

/// Os tipos de instrução.
#[derive(Clone, Debug)]
pub enum StmtKind {
    /// `let nome = valor`.
    Let {
        /// Nome novo.
        name: String,
        /// Expressão pura ou uma chamada.
        value: Expr,
    },
    /// Chamada solta (ferramenta, `ask_user`, `ui.show`, `reader.extract`).
    Call(Call),
    /// `if` com os seus `else if` e `else`.
    If {
        /// Cada condição e o seu bloco, na ordem.
        branches: Vec<(Expr, Vec<Stmt>)>,
        /// O bloco do `else` (vazio se não há).
        otherwise: Vec<Stmt>,
    },
    /// `for x in lista`.
    For {
        /// Nome do item.
        name: String,
        /// A lista.
        list: Expr,
        /// O corpo.
        body: Vec<Stmt>,
    },
}

/// Uma expressão.
#[derive(Clone, Debug)]
pub struct Expr {
    /// Onde começa (o operador, nas binárias).
    pub pos: Pos,
    /// O que é.
    pub kind: ExprKind,
    /// Altura da árvore, limitada a [`crate::MAX_EXPR_DEPTH`].
    pub(crate) height: usize,
}

/// Os tipos de expressão.
#[derive(Clone, Debug)]
pub enum ExprKind {
    /// Texto, já sem os escapes.
    Text(String),
    /// Decimal exato.
    Number(Number),
    /// `true` ou `false`.
    Bool(bool),
    /// Variável, ou nome de esquema num argumento.
    Var(String),
    /// `[a, b]`.
    List(Vec<Expr>),
    /// `base.campo`.
    Field(Box<Expr>, String),
    /// `lista[i]`.
    Index(Box<Expr>, Box<Expr>),
    /// `base.len()`.
    Len(Box<Expr>),
    /// `not a`.
    Not(Box<Expr>),
    /// `a and b and ...`.
    And(Vec<Expr>),
    /// `a or b or ...`.
    Or(Vec<Expr>),
    /// Comparação.
    Compare(Op, Box<Expr>, Box<Expr>),
    /// Chamada.
    Call(Call),
}

/// Operadores de comparação.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// `==`
    Eq,
    /// `!=`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
}

/// `nome(args)` ou `espaco.nome(args)`.
#[derive(Clone, Debug)]
pub struct Call {
    /// Nome completo, como `files.list`.
    pub name: String,
    /// Argumentos, na ordem escrita.
    pub args: Vec<Arg>,
}

/// Um argumento, posicional ou nomeado.
#[derive(Clone, Debug)]
pub struct Arg {
    /// `nome:` antes do valor, se houver.
    pub name: Option<String>,
    /// O valor.
    pub value: Expr,
}
