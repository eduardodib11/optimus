//! DNS (RFC 1035): monta a consulta `A` e lê a resposta, tratando-a como
//! entrada hostil (ADR 0069, item 6): nunca entra em pânico, confere o ID e a
//! pergunta, segue só a cadeia de `CNAME` que parte do nome pedido e ignora
//! qualquer registro de fora dela. O estado (consultas em andamento,
//! retransmissão, cache) está em [`crate::resolver`].

use crate::arp::Ip4;

/// Maior nome aceito (o das regras de política e dos clientes).
pub const MAX_NAME: usize = 64;
/// Endereços guardados por resposta.
pub const MAX_ADDRS: usize = 4;
/// Registros de resposta lidos no máximo.
const MAX_ANSWERS: usize = 32;
/// Maior mensagem que montamos ou aceitamos por UDP (sem EDNS: 512, e o
/// servidor responde `TC` se não couber).
pub const MAX_UDP: usize = 512;
const TYPE_A: u16 = 1;
const TYPE_CNAME: u16 = 5;
const CLASS_IN: u16 = 1;
/// Cabeçalho de 12 bytes.
const HEADER: usize = 12;
/// TTL máximo guardado (um dia).
pub const MAX_TTL: u32 = 86_400;

/// Por que uma resposta não vale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Curta demais ou truncada no meio de um campo.
    Short,
    /// Fora do formato (ponteiro para frente, rótulo grande, volta...).
    Malformed,
    /// O ID não é o da consulta: resposta falsa ou velha, ignorada.
    WrongId,
    /// Não é resposta (`QR` zero) ou o opcode não é consulta.
    NotAnswer,
    /// A pergunta não é a que foi feita.
    QuestionMismatch,
}

/// O que uma resposta válida diz.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Endereços (de 1 a [`MAX_ADDRS`]) e o menor TTL, em segundos.
    Addrs {
        /// Endereços IPv4.
        addrs: [Ip4; MAX_ADDRS],
        /// Quantos de `addrs` valem.
        n: usize,
        /// Menor TTL das respostas, limitado a [`MAX_TTL`].
        ttl: u32,
    },
    /// O nome existe mas não tem endereço `A`.
    NoData,
    /// O nome não existe (`NXDOMAIN`).
    NxDomain,
    /// A resposta não coube em UDP: repetir por TCP.
    Truncated,
    /// O servidor falhou (`SERVFAIL`, `REFUSED`...); o código.
    Failure(u8),
}

/// Um nome em minúsculas, em texto pontuado, de até [`MAX_NAME`] bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name {
    buf: [u8; MAX_NAME],
    len: u8,
}

impl Name {
    /// Nome válido: rótulos de 1 a 63 letras, dígitos, `-` e `_`, separados
    /// por `.` (um `.` final é aceito e descartado).
    #[must_use]
    pub fn new(text: &[u8]) -> Option<Self> {
        let text = text.strip_suffix(b".").unwrap_or(text);
        if text.is_empty() || text.len() > MAX_NAME {
            return None;
        }
        let ok = text.split(|&c| c == b'.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.iter()
                    .all(|&c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        });
        if !ok {
            return None;
        }
        let mut buf = [0u8; MAX_NAME];
        for (d, s) in buf.iter_mut().zip(text) {
            *d = s.to_ascii_lowercase();
        }
        Some(Self {
            buf,
            len: u8::try_from(text.len()).ok()?,
        })
    }

    /// O texto.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..usize::from(self.len)]
    }
}

/// Monta a consulta `A` de `name` com `id` e recursão pedida; devolve os
/// bytes escritos.
#[must_use]
pub fn build_query(id: u16, name: &Name, out: &mut [u8]) -> Option<usize> {
    let n = name.as_bytes();
    // Cabeçalho, rótulos (cada ponto vira um tamanho), zero final, tipo e
    // classe.
    let total = HEADER + n.len() + 2 + 4;
    let o = out.get_mut(..total)?;
    o[..2].copy_from_slice(&id.to_be_bytes());
    o[2..4].copy_from_slice(&0x0100u16.to_be_bytes());
    o[4..6].copy_from_slice(&1u16.to_be_bytes());
    o[6..HEADER].fill(0);
    let mut at = HEADER;
    for label in n.split(|&c| c == b'.') {
        o[at] = u8::try_from(label.len()).ok()?;
        o[at + 1..at + 1 + label.len()].copy_from_slice(label);
        at += 1 + label.len();
    }
    o[at] = 0;
    o[at + 1..at + 3].copy_from_slice(&TYPE_A.to_be_bytes());
    o[at + 3..at + 5].copy_from_slice(&CLASS_IN.to_be_bytes());
    Some(at + 5)
}

fn be16(m: &[u8], at: usize) -> Result<u16, ParseError> {
    let s = m.get(at..at + 2).ok_or(ParseError::Short)?;
    Ok(u16::from_be_bytes([s[0], s[1]]))
}

fn be32(m: &[u8], at: usize) -> Result<u32, ParseError> {
    let s = m.get(at..at + 4).ok_or(ParseError::Short)?;
    Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// Lê o nome em `at` (com compressão), minúsculo e pontuado, em `out`;
/// devolve o tamanho do texto e onde o nome acaba *no lugar de origem* (o
/// que vem depois dele). Ponteiros só vão para trás (impede laço) e há um
/// teto de saltos.
fn read_name(m: &[u8], at: usize, out: &mut [u8; 255]) -> Result<(usize, usize), ParseError> {
    let mut pos = at;
    let mut end = None;
    let mut len = 0usize;
    let mut jumps = 0;
    loop {
        let b = *m.get(pos).ok_or(ParseError::Short)?;
        match b & 0xC0 {
            0x00 => {
                if b == 0 {
                    pos += 1;
                    break;
                }
                let l = usize::from(b);
                let label = m.get(pos + 1..pos + 1 + l).ok_or(ParseError::Short)?;
                if len + l + 1 > out.len() {
                    return Err(ParseError::Malformed);
                }
                if len > 0 {
                    out[len] = b'.';
                    len += 1;
                }
                for (d, s) in out[len..len + l].iter_mut().zip(label) {
                    *d = s.to_ascii_lowercase();
                }
                len += l;
                pos += 1 + l;
            }
            0xC0 => {
                let target = usize::from(be16(m, pos)? & 0x3FFF);
                // Só para trás: o destino fica antes deste ponteiro.
                if target >= pos || jumps >= 10 {
                    return Err(ParseError::Malformed);
                }
                end.get_or_insert(pos + 2);
                jumps += 1;
                pos = target;
            }
            // 0x40 e 0x80 são tipos de rótulo que não existem mais.
            _ => return Err(ParseError::Malformed),
        }
    }
    Ok((len, end.unwrap_or(pos)))
}

/// Lê e valida a resposta de `msg` à consulta de `id` e `name`.
///
/// # Errors
///
/// [`ParseError`]; em particular [`ParseError::WrongId`] e
/// [`ParseError::QuestionMismatch`] para o que não é resposta a esta consulta.
pub fn parse_response(msg: &[u8], id: u16, name: &Name) -> Result<Reply, ParseError> {
    if msg.len() < HEADER {
        return Err(ParseError::Short);
    }
    if be16(msg, 0)? != id {
        return Err(ParseError::WrongId);
    }
    let flags = be16(msg, 2)?;
    if flags & 0x8000 == 0 || flags & 0x7800 != 0 {
        return Err(ParseError::NotAnswer);
    }
    // A pergunta tem de ser a nossa, mesmo na resposta de erro.
    if be16(msg, 4)? != 1 {
        return Err(ParseError::QuestionMismatch);
    }
    let mut qn = [0u8; 255];
    let (qlen, mut at) = read_name(msg, HEADER, &mut qn)?;
    if be16(msg, at)? != TYPE_A || be16(msg, at + 2)? != CLASS_IN || &qn[..qlen] != name.as_bytes()
    {
        return Err(ParseError::QuestionMismatch);
    }
    at += 4;
    if flags & 0x0200 != 0 {
        return Ok(Reply::Truncated);
    }
    match flags & 0x000F {
        0 => {}
        3 => return Ok(Reply::NxDomain),
        rc => return Ok(Reply::Failure(u8::try_from(rc).unwrap_or(0xFF))),
    }
    let ancount = usize::from(be16(msg, 6)?).min(MAX_ANSWERS);
    // A cadeia parte do nome pedido: só o que ela alcança entra.
    let mut target = [0u8; 255];
    let mut tlen = qlen;
    target[..qlen].copy_from_slice(&qn[..qlen]);
    let mut addrs = [[0u8; 4]; MAX_ADDRS];
    let mut n = 0;
    let mut ttl = u32::MAX;
    for _ in 0..ancount {
        let mut on = [0u8; 255];
        let (olen, next) = read_name(msg, at, &mut on)?;
        let ty = be16(msg, next)?;
        let class = be16(msg, next + 2)?;
        let rr_ttl = be32(msg, next + 4)?;
        let rdlen = usize::from(be16(msg, next + 8)?);
        let rd = next + 10;
        if rd + rdlen > msg.len() {
            return Err(ParseError::Short);
        }
        at = rd + rdlen;
        if class != CLASS_IN || on[..olen] != target[..tlen] {
            continue;
        }
        match ty {
            TYPE_CNAME => {
                let mut t = [0u8; 255];
                let (l, _) = read_name(&msg[..rd + rdlen], rd, &mut t)?;
                target = t;
                tlen = l;
                ttl = ttl.min(rr_ttl);
            }
            TYPE_A if rdlen == 4 => {
                if n < MAX_ADDRS {
                    addrs[n] = [msg[rd], msg[rd + 1], msg[rd + 2], msg[rd + 3]];
                    n += 1;
                }
                ttl = ttl.min(rr_ttl);
            }
            _ => {}
        }
    }
    if n == 0 {
        return Ok(Reply::NoData);
    }
    Ok(Reply::Addrs {
        addrs,
        n,
        ttl: ttl.min(MAX_TTL),
    })
}

#[cfg(test)]
mod tests;
