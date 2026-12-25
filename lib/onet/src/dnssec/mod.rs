//! Validação DNSSEC no resolvedor (T-854; ADR 0090, item 8; RFC 4033 a
//! 4035, 5155 e 6840). Toda resposta é entrada hostil.
//!
//! Sem E/S: o [`Validator`] pede as consultas que faltam ([`Progress::Query`]),
//! quem o usa as leva ao servidor pelo transporte que tiver (`DoT`, UDP ou
//! TCP) e devolve as respostas a [`Validator::accept`]. A cadeia é seguida de
//! cima para baixo, da âncora da raiz até a zona do nome:
//!
//! - assinatura inválida, vencida ou que falta numa zona assinada, e negação
//!   de existência que não se prova: [`Progress::Bogus`];
//! - delegação sem `DS` provada, ou só com algoritmos desconhecidos: a
//!   resposta é aceita e marcada como [`Progress::Insecure`].
//!
//! Zonas já conferidas ficam num [`Cache`].

use alloc::vec::Vec;

use crate::arp::Ip4;
use crate::dns::{MAX_ADDRS, MAX_TTL, Name, Reply};

mod denial;
mod sha1;
mod sig;
mod wire;

pub use wire::{Wire, build_query};

use denial::{Negative, Proofs};
use sig::{Key, Zone};
use wire::{A, CNAME, DNAME, DNSKEY, DS, Message, RRSIG, Record};

/// Consultas por nome resolvido, a primeira inclusive.
pub const MAX_QUERIES: usize = 24;
/// Saltos de `CNAME` seguidos.
const MAX_HOPS: usize = 8;
/// Zonas guardadas.
const CACHE_ZONES: usize = 32;

/// A delegação em que se confia: o `DS` de uma chave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor<'a> {
    /// Etiqueta da chave.
    pub key_tag: u16,
    /// Algoritmo da chave.
    pub alg: u8,
    /// Tipo do resumo (2: SHA-256; 4: SHA-384).
    pub digest_type: u8,
    /// Resumo do nome da zona e do `DNSKEY`.
    pub digest: &'a [u8],
}

/// As âncoras da raiz publicadas pela IANA (`root-anchors.xml`): KSK-2017 e
/// KSK-2024, que assina a raiz desde 2026-10-11.
pub const ROOT_ANCHORS: &[Anchor<'static>] = &[
    Anchor {
        key_tag: 20326,
        alg: 8,
        digest_type: 2,
        digest: &[
            0xE0, 0x6D, 0x44, 0xB8, 0x0B, 0x8F, 0x1D, 0x39, 0xA9, 0x5C, 0x0B, 0x0D, 0x7C, 0x65,
            0xD0, 0x84, 0x58, 0xE8, 0x80, 0x40, 0x9B, 0xBC, 0x68, 0x34, 0x57, 0x10, 0x42, 0x37,
            0xC7, 0xF8, 0xEC, 0x8D,
        ],
    },
    Anchor {
        key_tag: 38696,
        alg: 8,
        digest_type: 2,
        digest: &[
            0x68, 0x3D, 0x2D, 0x0A, 0xCB, 0x8C, 0x9B, 0x71, 0x2A, 0x19, 0x48, 0xB2, 0x7F, 0x74,
            0x12, 0x19, 0x29, 0x8D, 0x0A, 0x45, 0x0D, 0x61, 0x2C, 0x48, 0x3A, 0xF4, 0x44, 0xA4,
            0xC0, 0xFB, 0x2B, 0x16,
        ],
    },
];

/// Outra âncora para a raiz, no lugar de [`ROOT_ANCHORS`]: o `DS` com
/// SHA-256 que o `netd.dns` traz (imagem de teste).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RootKey {
    /// Etiqueta da chave.
    pub key_tag: u16,
    /// Algoritmo da chave.
    pub alg: u8,
    /// SHA-256 do nome raiz e do `DNSKEY`.
    pub digest: [u8; 32],
}

impl RootKey {
    /// A delegação em que confiar.
    #[must_use]
    pub const fn anchor(&self) -> Anchor<'_> {
        Anchor {
            key_tag: self.key_tag,
            alg: self.alg,
            digest_type: 2,
            digest: &self.digest,
        }
    }
}

/// Por que a resposta foi recusada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// Fora do formato.
    Parse,
    /// Assinatura que não confere, ou de quem não podia assinar.
    BadSignature,
    /// Assinatura vencida ou ainda não válida.
    Expired,
    /// Falta a assinatura numa zona assinada.
    Unsigned,
    /// Nenhum `DNSKEY` casa com a delegação.
    NoKey,
    /// A negação de existência não se prova.
    BadDenial,
    /// Passou de um dos tetos de trabalho.
    Limit,
}

impl Reason {
    /// Texto para o registro do sistema.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Parse => "resposta fora do formato",
            Self::BadSignature => "assinatura inválida",
            Self::Expired => "assinatura vencida",
            Self::Unsigned => "assinatura ausente",
            Self::NoKey => "chave não confere com a delegação",
            Self::BadDenial => "negação de existência falsa",
            Self::Limit => "resposta acima dos limites",
        }
    }
}

/// O próximo passo de uma validação.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Mandar a consulta (nome no fio e tipo) e devolver a resposta.
    Query(Wire, u16),
    /// Cadeia conferida até a âncora.
    Secure(Reply),
    /// Aceita, mas de uma zona sem assinatura.
    Insecure(Reply),
    /// Recusada.
    Bogus(Reason),
    /// O servidor falhou (`SERVFAIL`, `REFUSED`...); o código.
    Failed(u8),
}

/// O que há abaixo da zona de cima num nome.
#[derive(Clone)]
enum Cut {
    /// Zona assinada, com as chaves dela.
    Signed(Vec<Key>),
    /// Delegação sem assinatura.
    Unsigned,
    /// Não há corte de zona aqui.
    None,
}

struct Entry {
    name: Wire,
    cut: Cut,
    expires: u32,
}

/// Zonas já conferidas, pelo tempo que as assinaturas valem.
#[derive(Default)]
pub struct Cache {
    zones: Vec<Entry>,
}

impl Cache {
    /// Vazio.
    #[must_use]
    pub const fn new() -> Self {
        Self { zones: Vec::new() }
    }

    fn get(&self, name: &[u8], now: u32) -> Option<Cut> {
        self.zones
            .iter()
            .find(|e| e.name == name && now < e.expires)
            .map(|e| e.cut.clone())
    }

    fn put(&mut self, name: &[u8], cut: Cut, now: u32, ttl: u32) {
        self.zones.retain(|e| e.name != name && now < e.expires);
        if self.zones.len() >= CACHE_ZONES {
            self.zones.remove(0);
        }
        self.zones.push(Entry {
            name: name.to_vec(),
            cut,
            expires: now.saturating_add(ttl.min(MAX_TTL)),
        });
    }
}

/// Por que a avaliação parou antes do fim.
enum Stop {
    Need(Wire, u16),
    Bogus(Reason),
    Failed(u8),
}

impl From<Reason> for Stop {
    fn from(r: Reason) -> Self {
        Self::Bogus(r)
    }
}

/// A zona de um nome: `None` nas chaves é uma zona sem assinatura.
struct Found {
    name: Wire,
    keys: Option<Vec<Key>>,
}

/// O resultado conferido e por quantos segundos vale.
struct Done {
    secure: bool,
    reply: Reply,
}

/// A validação de um nome.
pub struct Validator {
    name: Wire,
    /// Respostas já recebidas. A avaliação recomeça a cada uma: o que já foi
    /// conferido vem do [`Cache`].
    got: Vec<(Wire, u16, Message)>,
    /// A consulta que falta responder.
    pending: (Wire, u16),
}

struct Run<'a> {
    got: &'a [(Wire, u16, Message)],
    anchors: &'a [Anchor<'a>],
    cache: &'a mut Cache,
    now: u32,
}

impl<'a> Run<'a> {
    fn need(&self, name: &[u8], qtype: u16) -> Result<&'a Message, Stop> {
        let got = self.got;
        let msg = got
            .iter()
            .find(|g| g.0 == name && g.1 == qtype)
            .map(|g| &g.2)
            .ok_or_else(|| Stop::Need(name.to_vec(), qtype))?;
        match msg.rcode {
            0 | 3 => Ok(msg),
            rc => Err(Stop::Failed(rc)),
        }
    }

    /// As chaves de `name`, delegado por `ds`.
    fn keys_of(&mut self, name: &[u8], ds: &[Anchor<'_>], ttl: u32) -> Result<Cut, Stop> {
        let msg = self.need(name, DNSKEY)?;
        let (keys, key_ttl) = sig::dnskeys(&msg.answer, name, ds, self.now)?;
        let cut = Cut::Signed(keys);
        self.cache
            .put(name, cut.clone(), self.now, ttl.min(key_ttl));
        Ok(cut)
    }

    /// O corte em `name`, visto da zona assinada `zone`.
    fn cut(&mut self, zone: &Zone<'_>, name: &[u8]) -> Result<Cut, Stop> {
        if let Some(c) = self.cache.get(name, self.now) {
            return Ok(c);
        }
        let msg = self.need(name, DS)?;
        let at = |t: u16| {
            msg.answer
                .iter()
                .filter(move |r| r.owner == name && r.rtype == t)
        };
        let (cut, ttl) = if at(DS).next().is_some() {
            let v = zone.verify_rrset(&msg.answer, name, DS)?;
            if v.wildcard.is_some() {
                return Err(Reason::BadSignature.into());
            }
            let usable: Vec<Anchor<'_>> = at(DS)
                .filter_map(|r| {
                    let d = r.rdata.as_slice();
                    Some(Anchor {
                        key_tag: wire::be16(d, 0)?,
                        alg: *d.get(2)?,
                        digest_type: *d.get(3)?,
                        digest: d.get(4..)?,
                    })
                })
                .filter(|a| sig::supported(a.alg) && sig::digest_supported(a.digest_type))
                .collect();
            if usable.is_empty() {
                (Cut::Unsigned, v.ttl)
            } else {
                return self.keys_of(name, &usable, v.ttl);
            }
        } else if at(CNAME).next().is_some() {
            // Um `CNAME` não convive com `NS`: não há corte.
            let v = zone.verify_rrset(&msg.answer, name, CNAME)?;
            (Cut::None, v.ttl)
        } else {
            let p = Proofs::collect(&msg.authority, zone)?;
            let unsigned = p.delegation(zone.name, name)?;
            (if unsigned { Cut::Unsigned } else { Cut::None }, p.ttl)
        };
        self.cache.put(name, cut.clone(), self.now, ttl);
        Ok(cut)
    }

    /// Desce da raiz até `target` e diz em que zona ele está.
    fn zone_of(&mut self, target: &[u8]) -> Result<Found, Stop> {
        let root: &[u8] = &[0];
        let anchors = self.anchors;
        let cut = match self.cache.get(root, self.now) {
            Some(c) => c,
            None => self.keys_of(root, anchors, MAX_TTL)?,
        };
        let Cut::Signed(mut keys) = cut else {
            return Err(Reason::NoKey.into());
        };
        let mut name = root.to_vec();
        for level in 1..=wire::count(target) {
            let next = wire::suffix(target, level);
            let zone = Zone {
                name: &name,
                keys: &keys,
                now: self.now,
            };
            match self.cut(&zone, next)? {
                Cut::Signed(k) => {
                    keys = k;
                    name = next.to_vec();
                }
                Cut::Unsigned => {
                    return Ok(Found {
                        name: next.to_vec(),
                        keys: None,
                    });
                }
                Cut::None => {}
            }
        }
        Ok(Found {
            name,
            keys: Some(keys),
        })
    }

    /// A zona que responde por `name`: a de quem assinou os registros de
    /// `records` que o interessam, ou a do próprio nome.
    fn zone_for(&mut self, records: &[Record], name: &[u8], rtype: u16) -> Result<Found, Stop> {
        let signer = records
            .iter()
            .filter(|r| r.rtype == RRSIG)
            // Positiva: a assinatura do conjunto. Negativa (`rtype` 0): as da
            // autoridade.
            .filter(|r| rtype == 0 || (r.owner == name && wire::be16(&r.rdata, 0) == Some(rtype)))
            .filter_map(|r| sig::signer(&r.rdata))
            .map(|s| s.0)
            .find(|s| wire::within(name, s));
        self.zone_of(signer.as_deref().unwrap_or(name))
    }

    /// Confere o conjunto (`owner`, `rtype`) da resposta. `false`: zona sem
    /// assinatura.
    fn positive(
        &mut self,
        msg: &Message,
        owner: &[u8],
        rtype: u16,
        ttl: &mut u32,
    ) -> Result<bool, Stop> {
        let found = self.zone_for(&msg.answer, owner, rtype)?;
        let Some(keys) = found.keys else {
            let set = msg
                .answer
                .iter()
                .filter(|r| r.owner == owner && r.rtype == rtype);
            *ttl = set.map(|r| r.ttl).fold(*ttl, u32::min);
            return Ok(false);
        };
        let zone = Zone {
            name: &found.name,
            keys: &keys,
            now: self.now,
        };
        let v = zone.verify_rrset(&msg.answer, owner, rtype)?;
        if let Some(level) = v.wildcard {
            let p = Proofs::collect(&msg.authority, &zone)?;
            if !p.no_closer_match(zone.name, owner, level) {
                return Err(Reason::BadDenial.into());
            }
        }
        *ttl = v.ttl.min(*ttl);
        Ok(true)
    }

    fn negative(&mut self, msg: &Message, owner: &[u8], secure: bool) -> Result<Done, Stop> {
        let nx = msg.rcode == 3;
        let claimed = if nx { Reply::NxDomain } else { Reply::NoData };
        let found = self.zone_for(&msg.authority, owner, 0)?;
        let Some(keys) = found.keys else {
            return Ok(Done {
                secure: false,
                reply: claimed,
            });
        };
        let zone = Zone {
            name: &found.name,
            keys: &keys,
            now: self.now,
        };
        let p = Proofs::collect(&msg.authority, &zone)?;
        let secure = p.negative(zone.name, owner, nx)? != Negative::Insecure && secure;
        Ok(Done {
            secure,
            reply: claimed,
        })
    }

    /// Segue a cadeia de `CNAME` a partir de `name`, conferindo cada salto.
    fn evaluate(&mut self, name: &[u8]) -> Result<Done, Stop> {
        let msg = self.need(name, A)?;
        let mut owner = name.to_vec();
        let (mut secure, mut ttl) = (true, MAX_TTL);
        for _ in 0..=MAX_HOPS {
            let at = |t: u16| msg.answer.iter().find(|r| r.owner == owner && r.rtype == t);
            if at(A).is_some() {
                secure &= self.positive(msg, &owner, A, &mut ttl)?;
                let mut addrs: [Ip4; MAX_ADDRS] = [[0; 4]; MAX_ADDRS];
                let mut n = 0;
                for r in msg
                    .answer
                    .iter()
                    .filter(|r| r.owner == owner && r.rtype == A)
                {
                    if n < MAX_ADDRS
                        && let Ok(a) = r.rdata.as_slice().try_into()
                    {
                        addrs[n] = a;
                        n += 1;
                    }
                }
                let reply = if n == 0 {
                    Reply::NoData
                } else {
                    Reply::Addrs { addrs, n, ttl }
                };
                return Ok(Done { secure, reply });
            }
            // Um `DNAME` acima do nome: o `CNAME` que o servidor deriva dele
            // não é assinado; vale o `DNAME`.
            let dname = msg
                .answer
                .iter()
                .find(|r| r.rtype == DNAME && r.owner != owner && wire::within(&owner, &r.owner));
            let next = if let Some(d) = dname {
                secure &= self.positive(msg, &d.owner, DNAME, &mut ttl)?;
                let keep = owner.len() - d.owner.len();
                let mut next = owner[..keep].to_vec();
                next.extend_from_slice(&d.rdata);
                if next.len() > 255 {
                    return Err(Reason::Limit.into());
                }
                next
            } else if let Some(c) = at(CNAME) {
                let next = c.rdata.clone();
                secure &= self.positive(msg, &owner, CNAME, &mut ttl)?;
                next
            } else {
                return self.negative(msg, &owner, secure);
            };
            owner = next;
        }
        Err(Reason::Limit.into())
    }
}

impl Validator {
    /// Começa pelo endereço (`A`) de `name`.
    #[must_use]
    pub fn new(name: &Name) -> Self {
        let name = wire::from_text(name.as_bytes());
        Self {
            pending: (name.clone(), A),
            name,
            got: Vec::new(),
        }
    }

    /// A consulta que falta responder.
    #[must_use]
    pub fn pending(&self) -> (&[u8], u16) {
        (&self.pending.0, self.pending.1)
    }

    /// `msg` é a resposta à consulta pendente e veio cortada (`TC`): o
    /// transporte a repete por outro caminho.
    #[must_use]
    pub fn truncated(&self, msg: &[u8], id: u16) -> bool {
        wire::answers(msg, id, &self.pending.0, self.pending.1)
            && wire::be16(msg, 2).is_some_and(|f| f & 0x0200 != 0)
    }

    /// Guarda a resposta à consulta pendente, feita com `id`. `false`: não é
    /// ela (falsa, atrasada ou fora do formato) e nada muda. Resposta
    /// truncada (`TC`) é com o transporte, antes daqui.
    pub fn accept(&mut self, msg: &[u8], id: u16) -> bool {
        let (name, qtype) = &self.pending;
        if !wire::answers(msg, id, name, *qtype) || self.got.len() >= MAX_QUERIES {
            return false;
        }
        let Some(parsed) = wire::parse(msg) else {
            return false;
        };
        self.got.push((name.clone(), *qtype, parsed));
        true
    }

    /// Avança com o que já chegou. `now` é a hora de parede em segundos Unix.
    pub fn step(&mut self, anchors: &[Anchor<'_>], cache: &mut Cache, now: u32) -> Progress {
        let mut run = Run {
            got: &self.got,
            anchors,
            cache,
            now,
        };
        match run.evaluate(&self.name) {
            Ok(d) if d.secure => Progress::Secure(d.reply),
            Ok(d) => Progress::Insecure(d.reply),
            Err(Stop::Need(name, qtype)) => {
                // Repetir uma pergunta já respondida não anda.
                if self.got.len() >= MAX_QUERIES {
                    return Progress::Bogus(Reason::Limit);
                }
                self.pending = (name.clone(), qtype);
                Progress::Query(name, qtype)
            }
            Err(Stop::Bogus(r)) => Progress::Bogus(r),
            Err(Stop::Failed(rc)) => Progress::Failed(rc),
        }
    }
}

#[cfg(test)]
mod tests;
