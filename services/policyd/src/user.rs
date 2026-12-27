//! As regras e listas do usuário, de `/data/policy` (ADR 0099). Aqui fica o que
//! não toca no kernel; quem lê a pasta é o `main.rs`.
//!
//! Uma regra só endurece, então perder uma afrouxa: o que não carrega não é
//! ignorado. Regras que não carregam negam todo passo R2 e R3, e listas que não
//! carregam valem "talvez" (a regra que as consulta se aplica).

use opl::{Env, Policy, Window};

/// O arquivo das regras, em OPL.
pub const RULES: &str = "regras.opl";
/// O arquivo das listas: uma linha `nome item` por item.
pub const LISTS: &str = "listas";
/// Maior arquivo, em bytes.
pub const MAX_FILE: usize = opl::MAX_SOURCE;

/// Um arquivo que existe, ou pode existir, e não deu para ler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable;

/// A pasta `/data/policy`.
pub trait Folder {
    /// Copia o começo de `name` para `into` e devolve quantos bytes copiou;
    /// `None` se ele não existe. Um arquivo maior que `into` o enche.
    ///
    /// # Errors
    /// [`Unreadable`] em qualquer outra falha.
    fn read(&mut self, name: &str, into: &mut [u8]) -> Result<Option<usize>, Unreadable>;
}

/// As regras do usuário.
#[derive(Clone, Copy)]
pub enum Rules<'a> {
    /// Não há arquivo de regras.
    Absent,
    /// As regras do arquivo.
    Loaded(Policy<'a>),
    /// Não carregaram.
    Broken,
}

/// O que é do usuário numa decisão.
#[derive(Clone, Copy)]
pub struct User<'a> {
    /// As regras.
    pub rules: Rules<'a>,
    /// O texto das listas, já conferido; `None` se não carregaram.
    pub lists: Option<&'a str>,
}

impl User<'_> {
    /// Sem regra nem lista.
    pub const NONE: Self = Self {
        rules: Rules::Absent,
        lists: Some(""),
    };
    /// Nada pôde ser lido.
    pub const BROKEN: Self = Self {
        rules: Rules::Broken,
        lists: None,
    };
}

/// Por que um arquivo não carregou, para a serial.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    /// O arquivo.
    pub file: &'static str,
    /// A linha, a partir de 1; 0 se o arquivo nem foi lido.
    pub line: u32,
    /// O motivo.
    pub reason: &'static str,
}

/// Onde os arquivos são lidos e compilados. É grande: fica num estático.
pub struct Buffers {
    source: [u8; MAX_FILE + 1],
    binary: [u8; opl::MAX_BINARY],
    lists: [u8; MAX_FILE + 1],
}

impl Default for Buffers {
    fn default() -> Self {
        Self::new()
    }
}

impl Buffers {
    /// Buffers vazios.
    #[must_use]
    #[allow(
        clippy::large_stack_arrays,
        reason = "no `policyd` é o valor inicial de um estático"
    )]
    pub const fn new() -> Self {
        Self {
            source: [0; MAX_FILE + 1],
            binary: [0; opl::MAX_BINARY],
            lists: [0; MAX_FILE + 1],
        }
    }

    /// Lê, compila e confere o que está em `folder`. O [`Fault`] é o primeiro
    /// problema, o das regras antes do das listas.
    pub fn load(&mut self, folder: &mut dyn Folder) -> (User<'_>, Option<Fault>) {
        let (rules, rules_fault) = match rules(folder, &mut self.source, &mut self.binary) {
            Ok(None) => (Rules::Absent, None),
            Ok(Some(len)) => match self.binary.get(..len).map(Policy::load) {
                Some(Ok(policy)) => (Rules::Loaded(policy), None),
                _ => (Rules::Broken, Some(fault(RULES, 0, "binário inválido"))),
            },
            Err(f) => (Rules::Broken, Some(f)),
        };
        let (lists, lists_fault) = match lists(folder, &mut self.lists) {
            Ok(text) => (Some(text), None),
            Err(f) => (None, Some(f)),
        };
        (User { rules, lists }, rules_fault.or(lists_fault))
    }
}

const fn fault(file: &'static str, line: u32, reason: &'static str) -> Fault {
    Fault { file, line, reason }
}

/// O texto de `name`; vazio se ele não existe.
fn text<'a>(
    folder: &mut dyn Folder,
    name: &'static str,
    into: &'a mut [u8],
) -> Result<Option<&'a str>, Fault> {
    let read = folder
        .read(name, into)
        .map_err(|Unreadable| fault(name, 0, "não deu para ler"))?;
    let Some(len) = read else {
        return Ok(None);
    };
    let bytes = into
        .get(..len)
        .filter(|_| len <= MAX_FILE)
        .ok_or_else(|| fault(name, 0, "maior que 16 KiB"))?;
    core::str::from_utf8(bytes)
        .map(Some)
        .map_err(|_| fault(name, 0, "não é UTF-8"))
}

/// Compila as regras em `binary` e devolve o tamanho; `None` sem arquivo.
fn rules(
    folder: &mut dyn Folder,
    source: &mut [u8],
    binary: &mut [u8],
) -> Result<Option<usize>, Fault> {
    let Some(source) = text(folder, RULES, source)? else {
        return Ok(None);
    };
    opl::compile_into(source, binary)
        .map(Some)
        .map_err(|e| fault(RULES, e.line, e.reason))
}

/// O texto das listas, com toda linha conferida.
fn lists<'a>(folder: &mut dyn Folder, into: &'a mut [u8]) -> Result<&'a str, Fault> {
    let text = text(folder, LISTS, into)?.unwrap_or_default();
    for (line, n) in text.lines().zip(1..) {
        let line = line.trim();
        if !(line.is_empty() || line.starts_with("//") || entry(line).is_some()) {
            return Err(fault(LISTS, n, "a linha não é `nome item`"));
        }
    }
    Ok(text)
}

/// O nome da lista e o item de uma linha já sem os espaços das pontas.
fn entry(line: &str) -> Option<(&str, &str)> {
    let (name, item) = line.split_once([' ', '\t'])?;
    let first = |c: char| c.is_ascii_lowercase() || c == '_';
    let rest = |c: char| first(c) || c.is_ascii_digit();
    let named = name.len() <= 64 && name.starts_with(first) && name.chars().all(rest);
    named.then_some((name, item.trim_start()))
}

/// O que as regras consultam. Os contadores de taxa ainda não existem, então
/// são "talvez".
pub(crate) struct Lists<'a>(pub Option<&'a str>);

impl Env for Lists<'_> {
    fn list_contains(&self, list: &str, item: &str, ignore_case: bool) -> Option<bool> {
        let mut entries = self.0?.lines().filter_map(|l| {
            let l = l.trim();
            (!l.starts_with("//")).then(|| entry(l)).flatten()
        });
        Some(entries.any(|(name, have)| {
            name == list
                && if ignore_case {
                    have.eq_ignore_ascii_case(item)
                } else {
                    have == item
                }
        }))
    }

    fn rate(&self, _: Window) -> Option<u32> {
        None
    }
}
