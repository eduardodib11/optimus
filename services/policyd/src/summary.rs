//! O resumo que a Faixa de Confiança mostra (ADR 0086, itens 1 e 7): um
//! modelo fixo por ferramenta, com os argumentos reais, a origem e o risco.
//! Nada nele é escrito por quem pede.
//!
//! Um argumento de texto aparece sempre entre aspas, com `"` e `\` escapados:
//! não tem como se passar pelo texto do `policyd`. O que não cabe mostra
//! começo, fim e tamanho; se nem isso cabe, não há resumo, e a ação não
//! acontece.

use core::fmt::{self, Write};

use opl::{Labels, Value};

use crate::args::Args;

/// Caracteres do resumo que a Faixa aceita.
pub const MAX_SUMMARY: usize = 160;
/// Menor pedaço visível de um argumento encurtado.
const MIN_VISIBLE: usize = 16;
/// Do fim de uma URL encurtada, no mínimo.
const MIN_TAIL: usize = 4;
/// Textos num modelo, no máximo.
const MAX_TEXTS: usize = 2;
const HTTPS: &str = "https://";

/// Pedaço de um modelo.
#[derive(Clone, Copy)]
enum Part {
    /// Texto fixo.
    Say(&'static str),
    /// O argumento de texto com este nome, entre aspas.
    Text(&'static str),
    /// Um texto que o usuário tem de ver inteiro: se não cabe, a ação é
    /// negada (ADR 0103).
    Whole(&'static str),
    /// Uma URL `https`, com o servidor sempre inteiro.
    Url(&'static str),
    /// O argumento numérico com este nome.
    Number(&'static str),
    /// O instante com este nome, na hora do relógio da Faixa.
    Moment(&'static str),
    /// O argumento lógico com este nome: a frase do sim ou a do não.
    Choice(&'static str, &'static str, &'static str),
}
use Part::{Choice, Moment, Number, Say, Text, Url, Whole};

/// O modelo de cada ferramenta R2 e R3. Sem modelo não há confirmação; um
/// teste cobra que todo argumento do plano apareça.
fn template(tool: &str) -> &'static [Part] {
    match tool {
        "files.delete_forever" => &[Say("Apagar de vez, sem volta: "), Text("path"), Say(".")],
        "files.move" => &[
            Say("Mover "),
            Text("from"),
            Say(" para "),
            Text("to"),
            Say("."),
        ],
        "files.trash" => &[Say("Mover para a lixeira: "), Text("path"), Say(".")],
        "files.trust" => &[
            Say("Passar a confiar em arquivo de fora: "),
            Text("path"),
            Say("."),
        ],
        "files.undo" => &[
            Say("Voltar a sua pasta ao que era "),
            Moment("made"),
            Say(". O que mudou depois também volta."),
        ],
        "files.write" => &[
            Say("Trocar o conteúdo de "),
            Text("path"),
            Say(" por "),
            Text("text"),
            Say("."),
        ],
        "memory.forget" => &[
            Say("Esquecer de vez o item "),
            Number("id"),
            Say(" da memória."),
        ],
        "memory.recording" => &[Choice(
            "on",
            "Voltar a gravar as conversas.",
            "Pausar a gravação das conversas.",
        )],
        "memory.retention" => &[
            Say("Guardar as conversas por "),
            Number("days"),
            Say(" dias. O que for mais antigo se apaga."),
        ],
        "memory.save" => &[Say("Lembrar: "), Whole("text"), Say(".")],
        "web.fetch" => &[Say("Buscar na internet: "), Url("url"), Say(".")],
        _ => &[],
    }
}

/// O de `web.fetch` quando o sim também guarda o site (ADR 0105, item 3).
const KEEPS_SITE: &[Part] = &[
    Say("Buscar na internet: "),
    Url("url"),
    Say(". O site fica na sua lista."),
];

/// O modelo do registro: o mesmo, sem o conteúdo de arquivos (ADR 0086, item
/// 9).
fn logged(tool: &str) -> &'static [Part] {
    match tool {
        "files.write" => &[Say("Trocar o conteúdo de "), Text("path"), Say(".")],
        "memory.save" => &[Say("Guardar um item no perfil.")],
        _ => template(tool),
    }
}

/// Quem lê o resumo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// O usuário, na Faixa.
    User,
    /// O mesmo, numa `web.fetch` em que o sim guarda o site.
    Keeping,
    /// O registro de auditoria.
    Log,
}

/// Os argumentos que o modelo de `tool` mostra.
#[cfg(test)]
pub fn shown(tool: &str) -> Vec<&'static str> {
    let names = template(tool).iter().filter_map(|p| match p {
        Say(_) => None,
        Text(n) | Whole(n) | Url(n) | Number(n) | Moment(n) | Choice(n, ..) => Some(*n),
    });
    names.collect()
}

/// Um resumo pronto.
#[derive(Clone, Copy)]
pub struct Summary {
    bytes: [u8; MAX_SUMMARY * 4],
    len: usize,
}

impl Summary {
    /// Nenhum texto.
    pub const EMPTY: Self = Self {
        bytes: [0; MAX_SUMMARY * 4],
        len: 0,
    };

    /// O texto.
    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }
}

impl Write for Summary {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let end = self.len + s.len();
        let room = self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?;
        room.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// Conta caracteres.
struct Count(usize);

impl Write for Count {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.0 += s.chars().count();
        Ok(())
    }
}

/// Até onde vai o servidor (domínio e porta) de uma URL `https`; `None` se o
/// domínio não é legível.
fn server_end(url: &str) -> Option<usize> {
    let rest = url.strip_prefix(HTTPS)?;
    opl::domain(url)?;
    Some(HTTPS.len() + rest.find(['/', '?', '#']).unwrap_or(rest.len()))
}

/// As URLs do pedido têm um domínio que se possa mostrar?
pub fn legible(tool: &str, args: &Args<'_>) -> bool {
    template(tool).iter().all(|p| match p {
        Url(name) => text(args, name).is_some_and(|t| server_end(t).is_some()),
        _ => true,
    })
}

/// O texto de um pedaço para quem lê e quanto do começo dele tem de aparecer.
/// De uma URL, o servidor. Se ela leva dado `LOCAL`, o usuário a vê inteira
/// (ADR 0090, item 5) e o registro só guarda o servidor.
fn shown_text<'a>(part: &Part, args: &Args<'a>, reader: Reader) -> Option<(&'a str, usize)> {
    match part {
        Text(name) => Some((text(args, name)?, 0)),
        // Com o começo do tamanho do texto, encurtar não cabe.
        Whole(name) => text(args, name).map(|t| (t, width(t))),
        Url(name) => {
            let url = text(args, name)?;
            let server = server_end(url)?;
            Some(match reader {
                _ if !args.taint.contains(Labels::LOCAL) => (url, server),
                Reader::User | Reader::Keeping => (url, width(url)),
                Reader::Log => (&url[..server], server),
            })
        }
        Say(_) | Number(_) | Moment(_) | Choice(..) => None,
    }
}

fn text<'a>(args: &Args<'a>, name: &str) -> Option<&'a str> {
    match args.get(name)?.value {
        Value::Text(t) => Some(t),
        _ => None,
    }
}

/// Os caracteres de `text` como aparecem, e se levam uma barra antes. A Faixa
/// junta espaços e quebras de linha: os que ela apagaria viram um sinal.
fn visible(text: &str) -> impl Iterator<Item = (char, bool)> {
    let mut before = ' ';
    let mut chars = text.chars().peekable();
    core::iter::from_fn(move || {
        let c = chars.next()?;
        let lone = c == ' ' && before != ' ' && chars.peek().is_some();
        before = c;
        Some(if (c.is_whitespace() || c.is_control()) && !lone {
            ('\u{fffd}', false)
        } else {
            (c, matches!(c, '"' | '\\'))
        })
    })
}

/// Caracteres que `text` ocupa na tela.
fn width(text: &str) -> usize {
    visible(text).map(|(_, bar)| 1 + usize::from(bar)).sum()
}

/// Escreve `text` em `room` caracteres; encurtado, mostra os `head` primeiros
/// no mínimo.
fn quoted(w: &mut dyn Write, text: &str, room: usize, head: usize) -> fmt::Result {
    let total = width(text);
    if total <= room {
        w.write_char('"')?;
        put(w, text, |_, _| true)?;
        return w.write_char('"');
    }
    let count = text.chars().count();
    let mut extra = Count(0);
    write!(extra, "… (encurtado de {count})")?;
    let least = MIN_VISIBLE.max(head + MIN_TAIL);
    let room = room.checked_sub(extra.0).filter(|r| *r >= least);
    let room = room.ok_or(fmt::Error)?;
    let head = head.max(room / 2);
    let tail = total - (room - head);
    w.write_char('"')?;
    put(w, text, |_, end| end <= head)?;
    w.write_char('…')?;
    put(w, text, |start, _| start >= tail)?;
    write!(w, "\" (encurtado de {count})")
}

/// Escreve os caracteres de `text` cuja posição (começo e fim, já com a barra
/// do escape) `keep` aceita: um escape entra inteiro ou não entra.
fn put(w: &mut dyn Write, text: &str, keep: impl Fn(usize, usize) -> bool) -> fmt::Result {
    let mut at = 0;
    for (c, bar) in visible(text) {
        let end = at + 1 + usize::from(bar);
        if keep(at, end) {
            if bar {
                w.write_char('\\')?;
            }
            w.write_char(c)?;
        }
        at = end;
    }
    Ok(())
}

/// Escreve um instante, em segundos UTC, como a Faixa mostra a hora. Zero é
/// sem relógio.
fn moment(w: &mut dyn Write, secs: i64) -> fmt::Result {
    let secs = match u64::try_from(secs) {
        Ok(0) => return w.write_str("antes, sem hora marcada"),
        secs => secs.map_err(|_| fmt::Error)?,
    };
    let (days, minute) = (secs / 86_400, secs % 86_400 / 60);
    // Calendário civil a partir de 0000-03-01, em eras de 400 anos.
    let doe = (days + 719_468) % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let (hour, minute) = (minute / 60, minute % 60);
    write!(w, "em {day:02}/{month:02} às {hour:02}:{minute:02}")
}

/// Escreve o resumo com `rooms` caracteres para cada texto; sem eles, só o
/// que é fixo (e as aspas).
fn render(
    w: &mut dyn Write,
    parts: &[Part],
    args: &Args<'_>,
    reader: Reader,
    rooms: Option<[usize; MAX_TEXTS]>,
    risk: &str,
    warns: &mut dyn Iterator<Item = &str>,
) -> fmt::Result {
    let mut n = 0;
    for part in parts {
        match part {
            Say(s) => w.write_str(s)?,
            Number(name) => match args.get(name).map(|a| a.value) {
                Some(Value::Number(v)) if v.scale == 0 => write!(w, "{}", v.mantissa)?,
                _ => return Err(fmt::Error),
            },
            Moment(name) => match args.get(name).map(|a| a.value) {
                Some(Value::Number(v)) if v.scale == 0 => moment(w, v.mantissa)?,
                _ => return Err(fmt::Error),
            },
            Choice(name, sim, nao) => match args.get(name).map(|a| a.value) {
                Some(Value::Bool(v)) => w.write_str(if v { sim } else { nao })?,
                _ => return Err(fmt::Error),
            },
            Text(_) | Whole(_) | Url(_) => {
                let (text, head) = shown_text(part, args, reader).ok_or(fmt::Error)?;
                match rooms {
                    Some(rooms) => quoted(w, text, *rooms.get(n).ok_or(fmt::Error)?, head)?,
                    None => w.write_str("\"\"")?,
                }
                n += 1;
            }
        }
    }
    for warn in warns.filter(|s| !s.is_empty()) {
        write!(w, " Aviso: {warn}.")?;
    }
    origin(w, args.taint, risk)
}

/// O fim de todo resumo: de onde veio o que se pede, e o risco.
fn origin(w: &mut dyn Write, labels: Labels, risk: &str) -> fmt::Result {
    w.write_str(" Origem: ")?;
    let mut comma = "";
    for (label, name) in [
        (Labels::EXTERNAL, "externa"),
        (Labels::AI, "IA"),
        (Labels::LOCAL, "local"),
        (Labels::SYSTEM, "sistema"),
        (Labels::USER, "você"),
    ] {
        if labels.contains(label) {
            write!(w, "{comma}{name}")?;
            comma = ", ";
        }
    }
    write!(w, ". Risco {risk}.")
}

/// O resumo de uma regra proposta (ADR 0105, item 4), com o texto inteiro e
/// como ele é: `None` se não cabe, ou se a Faixa apagaria um espaço dele.
pub fn proposal(rule: &str, labels: Labels) -> Option<Summary> {
    if visible(rule).any(|(c, _)| c == '\u{fffd}') {
        return None;
    }
    let mut out = Summary::EMPTY;
    write!(out, "Regra nova, sem como apagar: «{rule}».").ok()?;
    origin(&mut out, labels, "R3").ok()?;
    (out.text().chars().count() <= MAX_SUMMARY).then_some(out)
}

/// Monta o resumo de um passo para `reader`; `None` se ele não pode ser
/// mostrado.
pub fn build<'r, I: Iterator<Item = &'r str>>(
    tool: &str,
    risk: &str,
    args: &Args<'_>,
    reader: Reader,
    warns: impl Fn() -> I,
) -> Option<Summary> {
    let parts = match reader {
        Reader::User => template(tool),
        Reader::Keeping => KEEPS_SITE,
        Reader::Log => logged(tool),
    };
    if parts.is_empty() {
        return None;
    }
    let mut fixed = Count(0);
    render(&mut fixed, parts, args, reader, None, risk, &mut warns()).ok()?;
    let mut free = MAX_SUMMARY.checked_sub(fixed.0)?;
    // O que sobra se divide entre os textos; o que um não usa vai ao outro.
    let mut wants = [0; MAX_TEXTS];
    let mut n = 0;
    for part in parts {
        if let Text(_) | Whole(_) | Url(_) = part {
            *wants.get_mut(n)? = width(shown_text(part, args, reader)?.0);
            n += 1;
        }
    }
    let mut rooms = [0; MAX_TEXTS];
    let short = usize::from(n == MAX_TEXTS && wants[1] < wants[0]);
    for (i, left) in [short, 1 - short].into_iter().zip([n.max(1), 1]) {
        rooms[i] = wants[i].min(free / left);
        free -= rooms[i];
    }
    let mut out = Summary::EMPTY;
    render(
        &mut out,
        parts,
        args,
        reader,
        Some(rooms),
        risk,
        &mut warns(),
    )
    .ok()?;
    Some(out)
}
