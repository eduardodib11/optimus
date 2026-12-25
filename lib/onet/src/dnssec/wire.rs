//! Nomes e registros na forma de fio, como o DNSSEC os assina (RFC 4034,
//! seção 6): sem compressão e em minúsculas. A mensagem é entrada hostil:
//! nada aqui entra em pânico e tudo tem teto.

use alloc::vec::Vec;
use core::cmp::Ordering;

pub(super) const A: u16 = 1;
pub(super) const NS: u16 = 2;
pub(super) const CNAME: u16 = 5;
pub(super) const SOA: u16 = 6;
const PTR: u16 = 12;
const MX: u16 = 15;
pub(super) const DNAME: u16 = 39;
const OPT: u16 = 41;
pub(super) const DS: u16 = 43;
pub(super) const RRSIG: u16 = 46;
pub(super) const NSEC: u16 = 47;
pub(super) const DNSKEY: u16 = 48;
pub(super) const NSEC3: u16 = 50;
const CLASS_IN: u16 = 1;

/// Maior nome na forma de fio.
const MAX_WIRE: usize = 255;
/// Registros lidos por mensagem (respostas e autoridade juntas).
const MAX_RECORDS: usize = 96;
/// Maior resposta que o validador pede por UDP (EDNS, sem fragmentar).
const UDP_PAYLOAD: u16 = 1232;

/// Um nome na forma de fio (`3www7example0`), em minúsculas.
pub type Wire = Vec<u8>;

/// Lê o nome em `at`, com compressão, e devolve também onde ele acaba no
/// lugar de origem. Ponteiros só vão para trás.
pub(super) fn read_name(m: &[u8], at: usize) -> Option<(Wire, usize)> {
    let (mut pos, mut end, mut jumps) = (at, None, 0);
    let mut out = Wire::new();
    loop {
        let b = *m.get(pos)?;
        match b & 0xC0 {
            0x00 => {
                let l = usize::from(b);
                let label = m.get(pos..=pos + l)?;
                if out.len() + label.len() > MAX_WIRE {
                    return None;
                }
                out.extend(label.iter().map(u8::to_ascii_lowercase));
                pos += 1 + l;
                if l == 0 {
                    return Some((out, end.unwrap_or(pos)));
                }
            }
            0xC0 => {
                let target = usize::from(be16(m, pos)? & 0x3FFF);
                if target >= pos || jumps >= 16 {
                    return None;
                }
                end.get_or_insert(pos + 2);
                jumps += 1;
                pos = target;
            }
            _ => return None,
        }
    }
}

pub(super) fn be16(m: &[u8], at: usize) -> Option<u16> {
    let s = m.get(at..at + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

pub(super) fn be32(m: &[u8], at: usize) -> Option<u32> {
    let s = m.get(at..at + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// O nome `a.b.c` (texto já validado por [`crate::dns::Name`]) no fio.
pub(super) fn from_text(text: &[u8]) -> Wire {
    let mut out = Wire::new();
    for l in text.split(|&c| c == b'.').filter(|l| !l.is_empty()) {
        out.push(u8::try_from(l.len()).unwrap_or(0));
        out.extend(l.iter().map(u8::to_ascii_lowercase));
    }
    out.push(0);
    out
}

/// Os rótulos de `name`, da esquerda para a direita, sem a raiz.
pub(super) fn labels(name: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut at = 0;
    core::iter::from_fn(move || {
        let l = usize::from(*name.get(at)?);
        if l == 0 {
            return None;
        }
        let label = name.get(at + 1..at + 1 + l)?;
        at += 1 + l;
        Some(label)
    })
}

/// Quantos rótulos tem (a raiz tem zero).
pub(super) fn count(name: &[u8]) -> usize {
    labels(name).count()
}

/// Os `n` últimos rótulos de `name` (o nome inteiro se tiver menos).
pub(super) fn suffix(name: &[u8], n: usize) -> &[u8] {
    let mut at = 0;
    for l in labels(name).take(count(name).saturating_sub(n)) {
        at += 1 + l.len();
    }
    &name[at..]
}

/// `name` é `zone` ou está abaixo dela.
pub(super) fn within(name: &[u8], zone: &[u8]) -> bool {
    suffix(name, count(zone)) == zone
}

/// `*.name`.
pub(super) fn wildcard(name: &[u8]) -> Wire {
    let mut out = Wire::from([1, b'*']);
    out.extend_from_slice(name);
    out
}

/// A ordem canônica dos nomes (RFC 4034, seção 6.1): rótulo a rótulo, da
/// direita para a esquerda, sem distinguir maiúsculas.
pub(super) fn canonical_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let (mut x, mut y): (Vec<&[u8]>, Vec<&[u8]>) = (labels(a).collect(), labels(b).collect());
    loop {
        match (x.pop(), y.pop()) {
            (Some(l), Some(r)) => {
                let o = l
                    .iter()
                    .map(u8::to_ascii_lowercase)
                    .cmp(r.iter().map(u8::to_ascii_lowercase));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (l, r) => return l.is_some().cmp(&r.is_some()),
        }
    }
}

/// Um registro, com os nomes de dentro já descomprimidos.
pub(super) struct Record {
    pub owner: Wire,
    pub rtype: u16,
    pub ttl: u32,
    pub rdata: Vec<u8>,
}

/// O que interessa de uma resposta.
pub(super) struct Message {
    pub rcode: u8,
    pub answer: Vec<Record>,
    pub authority: Vec<Record>,
}

/// O `rdata` na forma canônica: descomprime e põe em minúsculas os nomes dos
/// tipos que a RFC manda (o `NSEC` fica como veio, RFC 6840, seção 5.1).
fn canonical_rdata(m: &[u8], rtype: u16, at: usize, len: usize) -> Option<Vec<u8>> {
    let end = at + len;
    let raw = m.get(at..end)?;
    let msg = &m[..end];
    let name = |from: usize| read_name(msg, from);
    Some(match rtype {
        NS | CNAME | PTR | DNAME => {
            let (n, next) = name(at)?;
            (next == end).then_some(n)?
        }
        MX => {
            let mut out = raw.get(..2)?.to_vec();
            out.extend(name(at + 2)?.0);
            out
        }
        SOA => {
            let (mut out, next) = name(at)?;
            let (r, next) = name(next)?;
            out.extend(r);
            out.extend_from_slice(msg.get(next..next + 20)?);
            out
        }
        RRSIG => {
            let mut out = raw.get(..18)?.to_vec();
            let (signer, next) = name(at + 18)?;
            out.extend(signer);
            out.extend_from_slice(msg.get(next..)?);
            out
        }
        _ => raw.to_vec(),
    })
}

/// Lê a resposta inteira (`None`: fora do formato ou grande demais).
pub(super) fn parse(m: &[u8]) -> Option<Message> {
    let flags = be16(m, 2)?;
    let (qd, an, ns) = (be16(m, 4)?, be16(m, 6)?, be16(m, 8)?);
    if qd != 1 || usize::from(an) + usize::from(ns) > MAX_RECORDS {
        return None;
    }
    let mut at = read_name(m, 12)?.1 + 4;
    let mut section = |n: u16| -> Option<Vec<Record>> {
        let mut out = Vec::new();
        for _ in 0..n {
            let (owner, next) = read_name(m, at)?;
            let (rtype, class) = (be16(m, next)?, be16(m, next + 2)?);
            let ttl = be32(m, next + 4)?;
            let len = usize::from(be16(m, next + 8)?);
            at = next + 10 + len;
            let rdata = canonical_rdata(m, rtype, next + 10, len)?;
            if class == CLASS_IN && rtype != OPT {
                out.push(Record {
                    owner,
                    rtype,
                    ttl,
                    rdata,
                });
            }
        }
        Some(out)
    };
    Some(Message {
        rcode: u8::try_from(flags & 0x000F).unwrap_or(0),
        answer: section(an)?,
        authority: section(ns)?,
    })
}

/// Monta a consulta de `name` e `qtype` com recursão, `CD` (o validador é
/// este, não o servidor) e EDNS com `DO` (RFC 3225); devolve os bytes
/// escritos.
#[must_use]
pub fn build_query(id: u16, name: &[u8], qtype: u16, out: &mut [u8]) -> Option<usize> {
    let total = 12 + name.len() + 4 + 11;
    let o = out.get_mut(..total)?;
    o.fill(0);
    o[..2].copy_from_slice(&id.to_be_bytes());
    o[2..4].copy_from_slice(&0x0110u16.to_be_bytes());
    o[5] = 1; // QDCOUNT
    o[11] = 1; // ARCOUNT
    o[12..12 + name.len()].copy_from_slice(name);
    let q = 12 + name.len();
    o[q..q + 2].copy_from_slice(&qtype.to_be_bytes());
    o[q + 2..q + 4].copy_from_slice(&CLASS_IN.to_be_bytes());
    let e = q + 4; // nome raiz, tipo, tamanho UDP, TTL com DO, sem dados
    o[e + 1..e + 3].copy_from_slice(&OPT.to_be_bytes());
    o[e + 3..e + 5].copy_from_slice(&UDP_PAYLOAD.to_be_bytes());
    o[e + 7] = 0x80;
    Some(total)
}

/// `msg` é a resposta à consulta (`id`, `name`, `qtype`).
pub(super) fn answers(msg: &[u8], id: u16, name: &[u8], qtype: u16) -> bool {
    let reply = be16(msg, 2).is_some_and(|f| f & 0x8000 != 0 && f & 0x7800 == 0);
    reply
        && be16(msg, 0) == Some(id)
        && be16(msg, 4) == Some(1)
        && read_name(msg, 12).is_some_and(|(n, at)| {
            n == name && be16(msg, at) == Some(qtype) && be16(msg, at + 2) == Some(CLASS_IN)
        })
}
