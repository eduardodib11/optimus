//! Negação de existência autenticada: NSEC (RFC 4035, seção 5.4) e NSEC3
//! (RFC 5155, seção 8), com os cuidados da RFC 6840, seção 4. Só entra aqui
//! registro cuja assinatura da zona já foi conferida.

use alloc::vec::Vec;
use core::cmp::Ordering;

use super::sig::{self, Zone};
use super::wire::{self, A, CNAME, DNAME, DS, NS, NSEC, NSEC3, Record, SOA, Wire, be16};
use super::{Reason, sha1};

/// Acima disto a zona conta como sem assinatura (RFC 9276, seção 3.2).
const MAX_ITERATIONS: u16 = 100;
/// Registros de negação por resposta.
const MAX_PROOFS: usize = 8;

struct Nsec {
    owner: Wire,
    next: Wire,
    bitmap: Vec<u8>,
}

struct Nsec3 {
    owner: [u8; 20],
    next: [u8; 20],
    opt_out: bool,
    bitmap: Vec<u8>,
}

/// O tipo está no mapa de tipos (RFC 4034, seção 4.1.2).
fn has(bitmap: &[u8], rtype: u16) -> bool {
    let [window, low] = rtype.to_be_bytes();
    let mut b = bitmap;
    while let [w, len, rest @ ..] = b {
        let Some(map) = rest.get(..usize::from(*len)) else {
            return false;
        };
        if *w == window {
            return map
                .get(usize::from(low / 8))
                .is_some_and(|x| x & (0x80 >> (low % 8)) != 0);
        }
        b = &rest[map.len()..];
    }
    false
}

/// Um corte de zona visto do pai: tem `NS` e não é o ápice.
fn delegation_bits(bitmap: &[u8]) -> bool {
    has(bitmap, NS) && !has(bitmap, SOA)
}

/// O primeiro rótulo de um nome NSEC3: 32 letras de base32hex.
fn base32hex(label: &[u8]) -> Option<[u8; 20]> {
    if label.len() != 32 {
        return None;
    }
    let mut out = [0u8; 20];
    let (mut acc, mut bits, mut at) = (0u32, 0, 0);
    for &c in label {
        let v = match c.to_ascii_lowercase() {
            d @ b'0'..=b'9' => d - b'0',
            d @ b'a'..=b'v' => d - b'a' + 10,
            _ => return None,
        };
        acc = (acc << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[at] = ((acc >> bits) & 0xFF).to_be_bytes()[3];
            at += 1;
        }
    }
    Some(out)
}

/// O que uma negação prova sobre um nome e o tipo pedido.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Negative {
    NxDomain,
    NoData,
    /// Coberto por um NSEC3 com `opt-out`, ou zona com iterações demais: o
    /// que está aqui pode não ter assinatura.
    Insecure,
}

/// As provas de uma resposta, todas da mesma zona.
#[derive(Default)]
pub(super) struct Proofs {
    nsec: Vec<Nsec>,
    nsec3: Vec<Nsec3>,
    salt: Vec<u8>,
    iterations: u16,
    too_slow: bool,
    /// O menor tempo de validade dos registros.
    pub ttl: u32,
}

impl Proofs {
    /// Junta os `NSEC` e `NSEC3` da autoridade assinados pela zona. Assinatura
    /// da zona que não confere recusa a resposta.
    pub fn collect(records: &[Record], zone: &Zone<'_>) -> Result<Self, Reason> {
        let mut p = Self {
            ttl: u32::MAX,
            ..Self::default()
        };
        let mut seen: Vec<(&[u8], u16)> = Vec::new();
        for r in records {
            if !matches!(r.rtype, NSEC | NSEC3) || seen.contains(&(&r.owner, r.rtype)) {
                continue;
            }
            seen.push((&r.owner, r.rtype));
            let ours = sig::sigs_of(records, &r.owner, r.rtype)
                .any(|s| sig::signer(&s.rdata).is_some_and(|(n, _)| n == zone.name));
            if !ours {
                continue;
            }
            if seen.len() > MAX_PROOFS {
                return Err(Reason::Limit);
            }
            let v = zone.verify_rrset(records, &r.owner, r.rtype)?;
            // Um NSEC expandido de curinga não prova nada.
            if v.wildcard.is_some() {
                return Err(Reason::BadDenial);
            }
            p.ttl = p.ttl.min(v.ttl);
            if r.rtype == NSEC {
                p.add_nsec(r).ok_or(Reason::Parse)?;
            } else {
                p.add_nsec3(r, zone.name).ok_or(Reason::Parse)?;
            }
        }
        Ok(p)
    }

    fn add_nsec(&mut self, r: &Record) -> Option<()> {
        let (next, at) = wire::read_name(&r.rdata, 0)?;
        self.nsec.push(Nsec {
            owner: r.owner.clone(),
            next,
            bitmap: r.rdata.get(at..)?.to_vec(),
        });
        Some(())
    }

    fn add_nsec3(&mut self, r: &Record, zone: &[u8]) -> Option<()> {
        let d = r.rdata.as_slice();
        let (&alg, &flags, iterations) = (d.first()?, d.get(1)?, be16(d, 2)?);
        let salt_len = usize::from(*d.get(4)?);
        let salt = d.get(5..5 + salt_len)?;
        let hash_len = usize::from(*d.get(5 + salt_len)?);
        let next = d.get(6 + salt_len..6 + salt_len + hash_len)?;
        let label = wire::labels(&r.owner).next()?;
        if wire::count(&r.owner) != wire::count(zone) + 1 {
            return None;
        }
        // Só SHA-1 existe; flag desconhecida: o registro é ignorado.
        if alg != 1 || flags > 1 {
            return Some(());
        }
        if iterations > MAX_ITERATIONS {
            self.too_slow = true;
            return Some(());
        }
        if self.nsec3.is_empty() {
            self.salt = salt.to_vec();
            self.iterations = iterations;
        } else if self.salt != salt || self.iterations != iterations {
            return Some(());
        }
        self.nsec3.push(Nsec3 {
            owner: base32hex(label)?,
            next: next.try_into().ok()?,
            opt_out: flags & 1 != 0,
            bitmap: d.get(6 + salt_len + hash_len..)?.to_vec(),
        });
        Some(())
    }

    fn hash(&self, name: &[u8]) -> [u8; 20] {
        let mut h = sha1::hash([name, &self.salt]);
        for _ in 0..self.iterations {
            h = sha1::hash([&h, &self.salt]);
        }
        h
    }

    fn matching3(&self, name: &[u8]) -> Option<&Nsec3> {
        let h = self.hash(name);
        self.nsec3.iter().find(|n| n.owner == h)
    }

    fn covering3(&self, name: &[u8]) -> Option<&Nsec3> {
        let h = self.hash(name);
        self.nsec3.iter().find(|n| {
            if n.owner < n.next {
                n.owner < h && h < n.next
            } else {
                h > n.owner || h < n.next
            }
        })
    }

    /// A prova do ancestral mais próximo (RFC 5155, seção 8.3): o nível dele
    /// e o NSEC3 que cobre o nome seguinte.
    fn closest_encloser3(&self, zone: &[u8], name: &[u8]) -> Option<(usize, &Nsec3)> {
        for level in (wire::count(zone)..wire::count(name)).rev() {
            let Some(m) = self.matching3(wire::suffix(name, level)) else {
                continue;
            };
            if delegation_bits(&m.bitmap) || has(&m.bitmap, DNAME) {
                return None;
            }
            let next = self.covering3(wire::suffix(name, level + 1))?;
            return Some((level, next));
        }
        None
    }

    fn matching(&self, name: &[u8]) -> Option<&Nsec> {
        self.nsec.iter().find(|n| n.owner == name)
    }

    /// O NSEC cujo intervalo contém `name`.
    fn covering(&self, zone: &[u8], name: &[u8]) -> Option<&Nsec> {
        let after = |a: &[u8], b: &[u8]| wire::canonical_cmp(a, b) == Ordering::Greater;
        self.nsec.iter().find(|n| {
            // O NSEC do pai, no corte, não fala do que está abaixo dele.
            let above_cut = wire::within(name, &n.owner)
                && (delegation_bits(&n.bitmap) || has(&n.bitmap, DNAME));
            wire::within(name, zone)
                && !above_cut
                && after(name, &n.owner)
                && (after(&n.next, name) || !after(&n.next, &n.owner))
        })
    }

    /// Quantos rótulos tem o ancestral mais próximo de `name` que o NSEC que
    /// o cobre deixa provado.
    fn encloser_level(n: &Nsec, name: &[u8]) -> usize {
        (0..=wire::count(name))
            .rev()
            .find(|&l| {
                let s = wire::suffix(name, l);
                wire::within(&n.owner, s) || wire::within(&n.next, s)
            })
            .unwrap_or(0)
    }

    /// O que se prova sobre `DS` em `name`: `Ok(true)` é uma delegação sem
    /// assinatura, `Ok(false)` é que ali não há corte de zona.
    pub fn delegation(&self, zone: &[u8], name: &[u8]) -> Result<bool, Reason> {
        let at = |bitmap: &[u8]| {
            // Com `SOA` é o NSEC do filho; com `DS`, ele devia ter vindo.
            if has(bitmap, DS) || has(bitmap, SOA) {
                Err(Reason::BadDenial)
            } else {
                Ok(has(bitmap, NS))
            }
        };
        if let Some(n) = self.matching(name) {
            return at(&n.bitmap);
        }
        if self.covering(zone, name).is_some() {
            return Ok(false);
        }
        if let Some(n) = self.matching3(name) {
            return at(&n.bitmap);
        }
        if let Some((_, next)) = self.closest_encloser3(zone, name) {
            return Ok(next.opt_out);
        }
        if self.too_slow {
            return Ok(true);
        }
        Err(Reason::BadDenial)
    }

    /// Confere a resposta sem dados: `nx` diz se o servidor alegou que o nome
    /// não existe.
    pub fn negative(&self, zone: &[u8], name: &[u8], nx: bool) -> Result<Negative, Reason> {
        let no_address =
            |bitmap: &[u8]| !has(bitmap, A) && !has(bitmap, CNAME) && !delegation_bits(bitmap);
        let nodata = Ok(Negative::NoData);
        if !nx
            && (self.matching(name).is_some_and(|n| no_address(&n.bitmap))
                || self.matching3(name).is_some_and(|n| no_address(&n.bitmap)))
        {
            return nodata;
        }
        if let Some(n) = self.covering(zone, name) {
            // Nome com descendentes (vazio não terminal) existe, sem dados.
            if wire::within(&n.next, name) {
                return if nx { Err(Reason::BadDenial) } else { nodata };
            }
            let star = wire::wildcard(wire::suffix(name, Self::encloser_level(n, name)));
            if nx && self.covering(zone, &star).is_some() {
                return Ok(Negative::NxDomain);
            }
            if !nx && self.matching(&star).is_some_and(|n| no_address(&n.bitmap)) {
                return nodata;
            }
        }
        if let Some((level, next)) = self.closest_encloser3(zone, name) {
            let star = wire::wildcard(wire::suffix(name, level));
            let proven = if nx {
                self.covering3(&star).is_some()
            } else {
                self.matching3(&star).is_some_and(|n| no_address(&n.bitmap))
            };
            if next.opt_out {
                return Ok(Negative::Insecure);
            }
            if proven {
                return Ok(if nx {
                    Negative::NxDomain
                } else {
                    Negative::NoData
                });
            }
        }
        if self.too_slow {
            return Ok(Negative::Insecure);
        }
        Err(Reason::BadDenial)
    }

    /// A resposta veio de um curinga de `level` rótulos: prova que não há nada
    /// mais específico que ele para `name` (RFC 4035, seção 5.3.4).
    pub fn no_closer_match(&self, zone: &[u8], name: &[u8], level: usize) -> bool {
        self.covering(zone, name)
            .is_some_and(|n| Self::encloser_level(n, name) == level)
            || self.covering3(wire::suffix(name, level + 1)).is_some()
    }
}
