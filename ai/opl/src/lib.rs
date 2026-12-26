//! `opl`: a linguagem de políticas do `policyd` (SDD v1.0, seção 12.6;
//! ADR 0086, item 5; T-834). A especificação é `docs/spec/opl.md`.
//!
//! [`compile_into`] transforma o texto em um formato binário, sem heap;
//! [`Policy::load`] confere o binário inteiro e [`Policy::evaluate`] decide,
//! sem heap e sem recursão. **Uma regra só endurece:** não existe `permit`, e a decisão é a
//! mais severa entre as regras que casam. As classes de base (R0 a R4) são do
//! `policyd`, que fica com a maior entre a base e o que este avaliador diz.
//!
//! Falha fechada: o que não dá para conferir (lista indisponível, domínio
//! ilegível, tipo trocado) vale "talvez", e a regra se aplica.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod compile;
mod policy;

pub use compile::{CompileError, compile, compile_into};
pub use policy::{Invalid, Policy, Rule, domain};

/// Maior texto de política, em bytes.
pub const MAX_SOURCE: usize = 16 * 1024;
/// Maior política compilada, em bytes.
pub const MAX_BINARY: usize = 64 * 1024;
/// Regras por política.
pub const MAX_RULES: usize = 128;
/// Bytes de um texto entre aspas (nome, aviso ou valor).
pub const MAX_STRING: usize = 200;
/// Itens de `show` e de uma lista literal.
pub const MAX_ITEMS: usize = 32;
/// `not` e parênteses aninhados.
pub const MAX_NESTING: usize = 16;

/// O que a política pede, do mais brando ao mais severo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Decision {
    /// Nenhuma regra casou; vale a classe de base.
    Allow,
    /// Confirmação na tela.
    ConfirmScreen,
    /// Confirmação física.
    ConfirmPhysical,
    /// Negado.
    Deny,
}

/// Classe de risco da ferramenta (SDD 12.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    /// Só lê.
    R0,
    /// Reversível.
    R1,
    /// Altera dados.
    R2,
    /// Irreversível ou para fora.
    R3,
    /// Proibido à IA.
    R4,
}

impl Risk {
    const ALL: [Self; 5] = [Self::R0, Self::R1, Self::R2, Self::R3, Self::R4];
}

/// Conjunto de etiquetas de origem (ADR 0085, item 4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Labels(u8);

impl Labels {
    /// Sem etiqueta.
    pub const NONE: Self = Self(0);
    /// Entrada direta do usuário.
    pub const USER: Self = Self(1);
    /// Do próprio sistema.
    pub const SYSTEM: Self = Self(2);
    /// Dado do usuário na máquina.
    pub const LOCAL: Self = Self(4);
    /// Rede, e-mail, web, arquivo baixado.
    pub const EXTERNAL: Self = Self(8);
    /// Gerado por modelo.
    pub const AI: Self = Self(16);

    const NAMES: [(&'static str, Self); 5] = [
        ("USER", Self::USER),
        ("SYSTEM", Self::SYSTEM),
        ("LOCAL", Self::LOCAL),
        ("EXTERNAL", Self::EXTERNAL),
        ("AI", Self::AI),
    ];

    /// O conjunto do byte `Origin` do OIDL (os mesmos bits). `None` com bit que
    /// não existe.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Option<Self> {
        if bits < 32 { Some(Self(bits)) } else { None }
    }

    /// O byte `Origin` do OIDL.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// União dos dois conjuntos.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// `true` se todas as etiquetas de `other` estão aqui.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Número decimal exato: `mantissa / 10^scale`, com `scale` até 18.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Number {
    /// Dígitos.
    pub mantissa: i64,
    /// Casas decimais.
    pub scale: u8,
}

/// Valor de um argumento da ferramenta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    /// Texto.
    Text(&'a str),
    /// Número (datas são segundos Unix).
    Number(Number),
    /// Lógico.
    Bool(bool),
    /// Lista ou registro: a OPL não olha dentro.
    Other,
}

/// Um argumento, com o nome do contrato e a origem dele.
#[derive(Clone, Copy, Debug)]
pub struct Arg<'a> {
    /// Nome no contrato da ferramenta.
    pub name: &'a str,
    /// Valor recebido.
    pub value: Value<'a>,
    /// Etiquetas do valor.
    pub labels: Labels,
}

/// O passo que o `ai-exec` quer executar.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    /// Nome da ferramenta, como `files.trash`.
    pub tool: &'a str,
    /// Classe de risco, do catálogo.
    pub risk: Risk,
    /// Argumentos.
    pub args: &'a [Arg<'a>],
    /// Etiquetas do contexto (fluxo implícito), que valem para todo argumento.
    pub context: Labels,
}

/// Janela de um contador de taxa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    /// 60 s.
    Minute,
    /// 3600 s.
    Hour,
    /// 86400 s.
    Day,
}

impl Window {
    const NAMES: [(&'static str, Self); 3] = [
        ("minute", Self::Minute),
        ("hour", Self::Hour),
        ("day", Self::Day),
    ];
}

/// O estado que as regras consultam, guardado pelo `policyd`.
pub trait Env {
    /// `item` está na lista `user.<list>`? `None` se a lista não pôde ser
    /// lida. Lista que não existe ainda é vazia: `Some(false)`.
    fn list_contains(&self, list: &str, item: &str, ignore_case: bool) -> Option<bool>;

    /// Pedidos anteriores desta ferramenta na janela, sem contar este.
    fn rate(&self, window: Window) -> Option<u32>;
}

/// Caracteres que forjam texto na tela (os mesmos do HUD Spec).
fn forbidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

#[cfg(test)]
mod tests;
