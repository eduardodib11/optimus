//! O registro no disco. Cada item é um cabeçalho, um corpo e o BLAKE3 dos
//! dois; o cabeçalho leva o hash do item anterior, o que encadeia o log
//! inteiro. Os números são little-endian.
//!
//! ```text
//! "OAUD" | versão u8 | tipo u8 | tamanho u16 | seq u64 | hash anterior [32]
//! corpo
//! BLAKE3(cabeçalho e corpo) [32]
//! ```

use optcrypt::blake3;

const MAGIC: [u8; 4] = *b"OAUD";
const VERSION: u8 = 1;
const KIND_ENTRY: u8 = 1;
const KIND_SEAL: u8 = 2;
/// Bytes do cabeçalho.
pub const HEADER: usize = 48;
const HASH: usize = 32;
/// Bytes do corpo de um registro antes dos textos.
const FIXED: usize = 80;
/// Bytes do corpo de um selo: época, primeiro, último e assinatura.
const SEAL: usize = 88;
/// Maior item.
pub const MAX_ITEM: usize = 1024;
/// Maiores textos de um registro, em bytes. Um resumo tem até 160
/// caracteres (ADR 0086, item 9).
pub const MAX_NAME: usize = 31;
/// O do nome de uma ferramenta.
pub const MAX_TOOL: usize = 63;
/// O do resumo.
pub const MAX_SUMMARY: usize = 640;

/// Um registro (ADR 0086, item 9): quem gravou, por quem, qual ferramenta, a
/// decisão, as etiquetas, o hash dos argumentos e um resumo sem conteúdo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Entry<'a> {
    /// Badge de quem gravou.
    pub writer: u64,
    /// Badge de quem pediu o passo.
    pub caller: u64,
    /// O pedido do usuário.
    pub request: u64,
    /// Nanossegundos desde o boot.
    pub mono_ns: u64,
    /// UTC em nanossegundos desde 1970; zero se não há relógio.
    pub utc_ns: i64,
    /// A decisão (`Verdict` do contrato).
    pub verdict: u8,
    /// Motivo de uma negativa (`Denial` do `policyd`), ou zero.
    pub reason: u8,
    /// As etiquetas de origem somadas.
    pub labels: u8,
    /// BLAKE3 dos argumentos.
    pub args_hash: [u8; 32],
    /// Nome do serviço que gravou.
    pub writer_name: &'a str,
    /// Nome do serviço que pediu.
    pub caller_name: &'a str,
    /// Nome da ferramenta.
    pub tool: &'a str,
    /// Sem o conteúdo de arquivos nem de páginas.
    pub summary: &'a str,
}

/// O fecho de uma época, assinado pelo `keyd`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seal {
    /// A época, que é o número do segmento.
    pub epoch: u64,
    /// Primeiro e último registros que ele cobre.
    pub first: u64,
    /// Último.
    pub last: u64,
    /// Ed25519 sobre [`optcrypt::keyring::audit_message`].
    pub signature: [u8; 64],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// O que um item leva.
pub enum Body<'a> {
    /// Um registro.
    Entry(Entry<'a>),
    /// O fecho de uma época.
    Seal(Seal),
}

/// Um item lido.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item<'a> {
    /// Posição na cadeia, a partir de 1.
    pub seq: u64,
    /// Hash do item anterior.
    pub prev: [u8; 32],
    /// Hash deste item.
    pub hash: [u8; 32],
    /// Bytes que ocupa.
    pub len: usize,
    /// O conteúdo.
    pub body: Body<'a>,
}

/// O que há no começo de um trecho do disco.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant, reason = "sem heap")]
pub enum Parsed<'a> {
    /// Um item íntegro.
    Item(Item<'a>),
    /// Falta o resto do item.
    Short,
    /// Não é um item íntegro.
    Corrupt,
}

struct Out<'a> {
    buf: &'a mut [u8; MAX_ITEM],
    at: usize,
}

impl Out<'_> {
    fn put(&mut self, b: &[u8]) {
        self.buf[self.at..self.at + b.len()].copy_from_slice(b);
        self.at += b.len();
    }
}

/// `s` cortado em até `max` bytes, sem partir um caractere.
#[must_use]
pub fn clip(s: &str, max: usize) -> &str {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Escreve o item em `buf` e devolve o tamanho e o hash dele. Textos grandes
/// demais são cortados.
pub fn encode(
    buf: &mut [u8; MAX_ITEM],
    seq: u64,
    prev: &[u8; 32],
    body: &Body<'_>,
) -> (usize, [u8; 32]) {
    let mut o = Out { buf, at: HEADER };
    let kind = match body {
        Body::Entry(e) => {
            let writer = clip(e.writer_name, MAX_NAME);
            let caller = clip(e.caller_name, MAX_NAME);
            let tool = clip(e.tool, MAX_TOOL);
            let summary = clip(e.summary, MAX_SUMMARY);
            for n in [e.writer, e.caller, e.request, e.mono_ns] {
                o.put(&n.to_le_bytes());
            }
            o.put(&e.utc_ns.to_le_bytes());
            #[allow(clippy::cast_possible_truncation, reason = "textos já cortados")]
            {
                o.put(&[e.verdict, e.reason, e.labels]);
                o.put(&[writer.len() as u8, caller.len() as u8, tool.len() as u8]);
                o.put(&(summary.len() as u16).to_le_bytes());
            }
            o.put(&e.args_hash);
            for s in [writer, caller, tool, summary] {
                o.put(s.as_bytes());
            }
            KIND_ENTRY
        }
        Body::Seal(s) => {
            for n in [s.epoch, s.first, s.last] {
                o.put(&n.to_le_bytes());
            }
            o.put(&s.signature);
            KIND_SEAL
        }
    };
    let at = o.at;
    let len = at + HASH;
    buf[..4].copy_from_slice(&MAGIC);
    buf[4] = VERSION;
    buf[5] = kind;
    #[allow(clippy::cast_possible_truncation, reason = "len ≤ MAX_ITEM")]
    buf[6..8].copy_from_slice(&(len as u16).to_le_bytes());
    buf[8..16].copy_from_slice(&seq.to_le_bytes());
    buf[16..HEADER].copy_from_slice(prev);
    let hash = blake3::hash(&buf[..at]);
    buf[at..len].copy_from_slice(&hash);
    (len, hash)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut n = [0; 8];
    n.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(n)
}

fn entry(b: &[u8]) -> Option<Entry<'_>> {
    if b.len() < FIXED {
        return None;
    }
    let lens = [
        usize::from(b[43]),
        usize::from(b[44]),
        usize::from(b[45]),
        usize::from(u16::from_le_bytes([b[46], b[47]])),
    ];
    if FIXED + lens.iter().sum::<usize>() != b.len() {
        return None;
    }
    let mut rest = &b[FIXED..];
    let mut texts = [""; 4];
    for (text, len) in texts.iter_mut().zip(lens) {
        let (head, tail) = rest.split_at(len);
        *text = core::str::from_utf8(head).ok()?;
        rest = tail;
    }
    let [writer_name, caller_name, tool, summary] = texts;
    let mut args_hash = [0; 32];
    args_hash.copy_from_slice(&b[48..FIXED]);
    #[allow(clippy::cast_possible_wrap, reason = "o mesmo padrão de bits")]
    Some(Entry {
        writer: u64_at(b, 0),
        caller: u64_at(b, 8),
        request: u64_at(b, 16),
        mono_ns: u64_at(b, 24),
        utc_ns: u64_at(b, 32) as i64,
        verdict: b[40],
        reason: b[41],
        labels: b[42],
        args_hash,
        writer_name,
        caller_name,
        tool,
        summary,
    })
}

fn seal(b: &[u8]) -> Option<Seal> {
    let b: &[u8; SEAL] = b.try_into().ok()?;
    let mut signature = [0; 64];
    signature.copy_from_slice(&b[24..]);
    Some(Seal {
        epoch: u64_at(b, 0),
        first: u64_at(b, 8),
        last: u64_at(b, 16),
        signature,
    })
}

/// Lê o item do começo de `buf`.
#[must_use]
pub fn parse(buf: &[u8]) -> Parsed<'_> {
    if buf.len() < HEADER {
        let seen = buf.len().min(4);
        return if buf[..seen] == MAGIC[..seen] {
            Parsed::Short
        } else {
            Parsed::Corrupt
        };
    }
    let len = usize::from(u16::from_le_bytes([buf[6], buf[7]]));
    if buf[..4] != MAGIC || buf[4] != VERSION || !(HEADER + HASH..=MAX_ITEM).contains(&len) {
        return Parsed::Corrupt;
    }
    let Some(item) = buf.get(..len) else {
        return Parsed::Short;
    };
    let (data, tail) = item.split_at(len - HASH);
    let hash = blake3::hash(data);
    if hash != tail {
        return Parsed::Corrupt;
    }
    let body = match data[5] {
        KIND_ENTRY => entry(&data[HEADER..]).map(Body::Entry),
        KIND_SEAL => seal(&data[HEADER..]).map(Body::Seal),
        _ => None,
    };
    let Some(body) = body else {
        return Parsed::Corrupt;
    };
    let mut prev = [0; 32];
    prev.copy_from_slice(&data[16..HEADER]);
    Parsed::Item(Item {
        seq: u64_at(data, 8),
        prev,
        hash,
        len,
        body,
    })
}
