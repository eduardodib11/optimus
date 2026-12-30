//! As regras e listas do usuário, de `/data/policy` (ADR 0099). Aqui fica o que
//! não toca no kernel; quem lê a pasta é o `main.rs`.
//!
//! Uma regra só endurece, então perder uma afrouxa: o que não carrega não é
//! ignorado. Regras que não carregam negam todo passo R2 e R3, e listas que não
//! carregam valem "talvez" (a regra que as consulta se aplica).
//!
//! Gravar (ADR 0105) é só acrescentar no fim, numa escrita só: a queda no meio
//! não deixa uma política mais fraca.

use opl::{Decision, Env, Policy, Window};

use crate::{Addition, What};

/// O arquivo das regras, em OPL.
pub const RULES: &str = "regras.opl";
/// O arquivo das listas: uma linha `nome item` por item.
pub const LISTS: &str = "listas";
/// Maior arquivo, em bytes.
pub const MAX_FILE: usize = opl::MAX_SOURCE;
/// A lista dos domínios aceitos (ADR 0090, item 5).
pub const KNOWN: &str = "known_domains";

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

    /// Escreve `data` na posição `at` de `name`, criando-o, numa escrita só.
    ///
    /// # Errors
    /// [`Unreadable`] em qualquer falha: não se sabe se gravou.
    fn write_at(&mut self, name: &str, at: usize, data: &[u8]) -> Result<(), Unreadable>;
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

    /// `rule` pode ser acrescentada às regras de agora? Uma regra só,
    /// `confirm`, numa linha e sem comentário, que compila com as que há.
    pub fn accepts(&mut self, folder: &mut dyn Folder, rule: &str) -> bool {
        self.joined(folder, rule).is_some()
    }

    /// Grava o que o usuário aceitou. `false`: não gravou, ou não se sabe.
    pub fn add(&mut self, folder: &mut dyn Folder, add: &Addition) -> bool {
        match add.what {
            What::Domain => self.add_domain(folder, add.text()),
            What::Rule => {
                let Some((at, end)) = self.joined(folder, add.text()) else {
                    return false;
                };
                let tail = &self.source[at..end];
                folder.write_at(RULES, at, tail).is_ok()
            }
        }
    }

    /// As regras de agora com `rule` no fim, em `source`: onde o que é novo
    /// começa e acaba.
    fn joined(&mut self, folder: &mut dyn Folder, rule: &str) -> Option<(usize, usize)> {
        if !alone(rule, &mut self.binary) {
            return None;
        }
        let have = text(folder, RULES, &mut self.source).ok()?;
        let (at, gap) = have.map_or((0, false), |t| (t.len(), !t.ends_with('\n')));
        let start = at + usize::from(gap);
        let end = start + rule.len() + 1;
        let tail = self.source.get_mut(at..end).filter(|_| end <= MAX_FILE)?;
        tail.fill(b'\n');
        tail[start - at..end - 1 - at].copy_from_slice(rule.as_bytes());
        // Regras que já não carregam, ou um nome repetido, param aqui.
        let all = core::str::from_utf8(&self.source[..end]).ok()?;
        opl::compile_into(all, &mut self.binary).ok()?;
        Some((at, end))
    }

    fn add_domain(&mut self, folder: &mut dyn Folder, domain: &str) -> bool {
        let Ok(have) = lists(folder, &mut self.lists) else {
            return false;
        };
        if Lists(Some(have)).list_contains(KNOWN, domain, true) == Some(true) {
            return true;
        }
        let (at, gap) = (have.len(), !(have.is_empty() || have.ends_with('\n')));
        let parts = [if gap { "\n" } else { "" }, KNOWN, " ", domain, "\n"];
        let mut end = at;
        for part in parts {
            let next = end + part.len();
            let Some(to) = self.lists.get_mut(end..next).filter(|_| next <= MAX_FILE) else {
                return false;
            };
            to.copy_from_slice(part.as_bytes());
            end = next;
        }
        folder.write_at(LISTS, at, &self.lists[at..end]).is_ok()
    }
}

/// Uma regra só, que só pede confirmação, numa linha que o usuário pode ler
/// inteira: sem comentário e sem as aspas que a delimitam na Faixa.
fn alone(rule: &str, binary: &mut [u8]) -> bool {
    let mut quoted = false;
    let mut chars = rule.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => {
                chars.next();
            }
            '/' if !quoted && chars.peek() == Some(&'/') => return false,
            '«' | '»' => return false,
            c if c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}') =>
            {
                return false;
            }
            _ => {}
        }
    }
    let Ok(len) = opl::compile_into(rule, binary) else {
        return false;
    };
    let Some(Ok(policy)) = binary.get(..len).map(Policy::load) else {
        return false;
    };
    let mut rules = policy.rules();
    let asks = |d| matches!(d, Decision::ConfirmScreen | Decision::ConfirmPhysical);
    rules.next().is_some_and(|r| asks(r.decision)) && rules.next().is_none()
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
