//! Chaves, resumos e assinaturas (RFC 4034 e 4035, seção 5). Só dois
//! algoritmos (ADR 0090, item 8): RSA/SHA-256 (8) e ECDSA P-256/SHA-256 (13).
//! Os tetos abaixo limitam o trabalho que um servidor hostil consegue pedir
//! (chaves com a mesma etiqueta, muitas assinaturas).

use alloc::vec::Vec;

use optcrypt::{p256, rsa, sha256, sha512};

use super::wire::{self, DNSKEY, Record, Wire, be16, be32};
use super::{Anchor, Reason};

/// Chaves por zona, `DS` por delegação.
pub(super) const MAX_KEYS: usize = 16;
pub(super) const MAX_DS: usize = 8;
/// Assinaturas tentadas por conjunto, chaves tentadas por assinatura.
const MAX_SIGS: usize = 4;
const MAX_SAME_TAG: usize = 2;
/// Menor módulo RSA aceito numa zona: muitas ainda assinam com 1024 e 1280.
const RSA_MIN_BITS: usize = 1024;

const RSASHA256: u8 = 8;
const ECDSAP256: u8 = 13;
/// Bit "chave de zona" e bit "revogada" (RFC 5011).
const FLAG_ZONE: u16 = 0x0100;
const FLAG_REVOKE: u16 = 0x0080;

pub(super) const fn supported(alg: u8) -> bool {
    matches!(alg, RSASHA256 | ECDSAP256)
}

/// Uma chave de zona que já foi conferida.
#[derive(Clone)]
pub(super) struct Key {
    pub alg: u8,
    pub tag: u16,
    pub public: Vec<u8>,
}

/// A etiqueta da chave (RFC 4034, apêndice B).
fn key_tag(rdata: &[u8]) -> u16 {
    let mut ac: u32 = rdata
        .iter()
        .enumerate()
        .map(|(i, &b)| u32::from(b) << if i % 2 == 0 { 8 } else { 0 })
        .fold(0, u32::wrapping_add);
    ac = ac.wrapping_add((ac >> 16) & 0xFFFF);
    u16::try_from(ac & 0xFFFF).unwrap_or(0)
}

/// A chave de um `DNSKEY`, se serve para assinar zona.
pub(super) fn key(rdata: &[u8]) -> Option<Key> {
    let flags = be16(rdata, 0)?;
    if flags & FLAG_ZONE == 0 || flags & FLAG_REVOKE != 0 || *rdata.get(2)? != 3 {
        return None;
    }
    Some(Key {
        alg: *rdata.get(3)?,
        tag: key_tag(rdata),
        public: rdata.get(4..)?.to_vec(),
    })
}

/// Os tipos de resumo de `DS` que se conferem: SHA-256 e SHA-384.
pub(super) const fn digest_supported(t: u8) -> bool {
    matches!(t, 2 | 4)
}

/// O `DNSKEY` (`rdata`) de `owner` é o que a delegação `ds` aponta.
pub(super) fn matches(ds: &Anchor<'_>, owner: &[u8], rdata: &[u8]) -> bool {
    let Some(k) = key(rdata) else { return false };
    if k.tag != ds.key_tag || k.alg != ds.alg {
        return false;
    }
    let mut data = owner.to_vec();
    data.extend_from_slice(rdata);
    match ds.digest_type {
        2 => ds.digest == sha256::hash(&data),
        4 => ds.digest == sha512::hash384(&data),
        _ => false,
    }
}

fn verify(k: &Key, data: &[u8], sig: &[u8]) -> bool {
    let hash = sha256::hash(data);
    match k.alg {
        ECDSAP256 => {
            let (Some(r), Some(s)) = (sig.get(..32), sig.get(32..)) else {
                return false;
            };
            let (Ok(r), Ok(s)) = (r.try_into(), s.try_into()) else {
                return false;
            };
            let mut pk = Vec::from([4]);
            pk.extend_from_slice(&k.public);
            p256::verify_prehashed(&pk, &hash, r, s)
        }
        RSASHA256 => {
            // RFC 3110: tamanho do expoente (1 byte, ou 0 e 2 bytes), o
            // expoente e o módulo.
            let p = k.public.as_slice();
            let (elen, at) = match p.first() {
                Some(0) => (usize::from(be16(p, 1).unwrap_or(0)), 3),
                Some(&n) => (usize::from(n), 1),
                None => return false,
            };
            let (Some(e), Some(n)) = (p.get(at..at + elen), p.get(at + elen..)) else {
                return false;
            };
            rsa::PublicKey::with_min_bits(n, e, RSA_MIN_BITS)
                .is_ok_and(|pk| pk.verify_pkcs1v15(rsa::Hash::Sha256, &hash, sig))
        }
        _ => false,
    }
}

/// `a <= b` na aritmética de número de série (RFC 4034, seção 3.1.5).
const fn not_after(a: u32, b: u32) -> bool {
    b.wrapping_sub(a) < 0x8000_0000
}

/// O que uma assinatura válida diz.
#[derive(Clone, Copy)]
pub(super) struct Verified {
    /// O conjunto veio de um curinga com tantos rótulos à direita.
    pub wildcard: Option<usize>,
    /// Por quantos segundos vale.
    pub ttl: u32,
}

/// O campo `signer` e o começo da assinatura de um `RRSIG`.
pub(super) fn signer(rdata: &[u8]) -> Option<(Wire, usize)> {
    wire::read_name(rdata, 18)
}

/// Os `RRSIG` de `owner` que cobrem `rtype`.
pub(super) fn sigs_of<'a>(
    records: &'a [Record],
    owner: &'a [u8],
    rtype: u16,
) -> impl Iterator<Item = &'a Record> + 'a {
    records.iter().filter(move |r| {
        r.rtype == wire::RRSIG && r.owner == owner && be16(&r.rdata, 0) == Some(rtype)
    })
}

/// A zona, as chaves dela e a hora.
pub(super) struct Zone<'a> {
    pub name: &'a [u8],
    pub keys: &'a [Key],
    pub now: u32,
}

impl Zone<'_> {
    /// Confere o conjunto (`owner`, `rtype`) de `records`: basta uma das
    /// assinaturas da zona valer.
    pub fn verify_rrset(
        &self,
        records: &[Record],
        owner: &[u8],
        rtype: u16,
    ) -> Result<Verified, Reason> {
        let set: Vec<&Record> = records
            .iter()
            .filter(|r| r.rtype == rtype && r.owner == owner)
            .collect();
        let mut rdatas: Vec<&[u8]> = set.iter().map(|r| r.rdata.as_slice()).collect();
        rdatas.sort_unstable();
        rdatas.dedup();
        if rdatas.is_empty() {
            return Err(Reason::Unsigned);
        }
        let mut owner_labels = wire::count(owner);
        if wire::labels(owner).next() == Some(b"*") {
            owner_labels -= 1;
        }
        let mut why = Reason::Unsigned;
        for r in sigs_of(records, owner, rtype).take(MAX_SIGS) {
            let d = r.rdata.as_slice();
            let Some((name, sig_at)) = signer(d) else {
                continue;
            };
            let (Some(&alg), Some(&labels)) = (d.get(2), d.get(3)) else {
                continue;
            };
            let (Some(orig_ttl), Some(expiry), Some(inception), Some(tag)) =
                (be32(d, 4), be32(d, 8), be32(d, 12), be16(d, 16))
            else {
                continue;
            };
            let labels = usize::from(labels);
            if name != self.name || labels > owner_labels || !wire::within(owner, self.name) {
                why = Reason::BadSignature;
                continue;
            }
            if !not_after(inception, self.now) || !not_after(self.now, expiry) {
                why = Reason::Expired;
                continue;
            }
            // RRSIG sem a assinatura, e cada registro na forma canônica.
            let mut data = d[..sig_at].to_vec();
            let signed_owner = if labels < owner_labels {
                wire::wildcard(wire::suffix(owner, labels))
            } else {
                owner.to_vec()
            };
            for rdata in &rdatas {
                data.extend_from_slice(&signed_owner);
                data.extend_from_slice(&rtype.to_be_bytes());
                data.extend_from_slice(&1u16.to_be_bytes());
                data.extend_from_slice(&orig_ttl.to_be_bytes());
                data.extend_from_slice(&u16::try_from(rdata.len()).unwrap_or(0).to_be_bytes());
                data.extend_from_slice(rdata);
            }
            let ok = self
                .keys
                .iter()
                .filter(|k| k.tag == tag && k.alg == alg)
                .take(MAX_SAME_TAG)
                .any(|k| verify(k, &data, &d[sig_at..]));
            if !ok {
                why = Reason::BadSignature;
                continue;
            }
            let ttl = set.iter().map(|r| r.ttl).min().unwrap_or(0);
            return Ok(Verified {
                wildcard: (labels < owner_labels).then_some(labels),
                ttl: ttl.min(orig_ttl).min(expiry.wrapping_sub(self.now)),
            });
        }
        Err(why)
    }
}

/// O conjunto `DNSKEY` de `owner`, assinado por uma chave que um dos `ds`
/// aponta: devolve todas as chaves de zona dele.
pub(super) fn dnskeys(
    records: &[Record],
    owner: &[u8],
    ds: &[Anchor<'_>],
    now: u32,
) -> Result<(Vec<Key>, u32), Reason> {
    let set = || {
        records
            .iter()
            .filter(|r| r.rtype == DNSKEY && r.owner == owner)
    };
    if set().count() > MAX_KEYS {
        return Err(Reason::Limit);
    }
    let mut why = Reason::NoKey;
    for d in ds.iter().take(MAX_DS) {
        let trusted: Vec<Key> = set()
            .filter(|r| matches(d, owner, &r.rdata))
            .filter_map(|r| key(&r.rdata))
            .take(MAX_SAME_TAG)
            .collect();
        if trusted.is_empty() {
            continue;
        }
        let zone = Zone {
            name: owner,
            keys: &trusted,
            now,
        };
        match zone.verify_rrset(records, owner, DNSKEY) {
            Ok(v) => return Ok((set().filter_map(|r| key(&r.rdata)).collect(), v.ttl)),
            Err(e) => why = e,
        }
    }
    Err(why)
}
