//! Base comum de `GSUB` e `GPOS`: lista de características, lookups,
//! cobertura e classes.
//!
//! Escolha de projeto: o script e o idioma não são selecionados. Para uma
//! característica (`kern`, `liga`, `ccmp`, `mark`), valem os lookups de
//! todos os registros daquela etiqueta, na ordem do arquivo, cada lookup
//! uma vez só, mesmo que vários registros o referenciem. Para latim,
//! grego e cirílico (ADR 0075, item 7) as fontes da imagem usam os mesmos
//! lookups nos três. As flags do lookup (ignorar marcas) também não são
//! lidas. Lookups contextuais (tipos 5, 6 e 8) são pulados.
//!
//! Limites contra fontes hostis, cujos registros podem apontar para as
//! mesmas tabelas muitas vezes: no máximo [`MAX_FEATURES`] registros e
//! [`MAX_LOOKUP_REFS`] referências de lookup por consulta e
//! [`MAX_SUBTABLES`] subtabelas por lookup.

use crate::Error;
use crate::reader::{i16_at, tail, u16_at, u32_at, usz};

/// Registros de característica examinados por consulta.
pub const MAX_FEATURES: usize = 1024;
/// Referências a lookup seguidas por consulta.
pub const MAX_LOOKUP_REFS: usize = 256;
/// Subtabelas lidas por lookup.
pub const MAX_SUBTABLES: usize = 64;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout<'a> {
    features: &'a [u8],
    lookups: &'a [u8],
}

impl<'a> Layout<'a> {
    pub(crate) fn parse(d: &'a [u8]) -> Result<Self, Error> {
        if u16_at(d, 0) != Some(1) {
            return Err(Error::Malformed);
        }
        let off = |at| usz(d, at).and_then(|o| tail(d, o)).ok_or(Error::Malformed);
        let features = off(6)?;
        let lookups = off(8)?;
        if u16_at(features, 0).is_none() || u16_at(lookups, 0).is_none() {
            return Err(Error::Malformed);
        }
        Ok(Layout { features, lookups })
    }

    /// Chama `visit` com cada lookup distinto da característica `tag` até que
    /// ele devolva `Some`. `None` do `visit` segue para o próximo lookup.
    pub(crate) fn find<T>(
        &self,
        tag: [u8; 4],
        mut visit: impl FnMut(Lookup<'a>) -> Option<T>,
    ) -> Option<T> {
        let fl = self.features;
        let mut refs = 0;
        let mut seen = [0usize; MAX_LOOKUP_REFS];
        let mut distinct = 0;
        for i in 0..usz(fl, 0)?.min(MAX_FEATURES) {
            let rec = 2 + 6 * i;
            if fl.get(rec..rec + 4)? != tag {
                continue;
            }
            let ft = tail(fl, usz(fl, rec + 4)?)?;
            for j in 0..usz(ft, 2)? {
                refs += 1;
                if refs > MAX_LOOKUP_REFS {
                    return None;
                }
                let index = usz(ft, 4 + 2 * j)?;
                if seen[..distinct].contains(&index) {
                    continue;
                }
                seen[distinct] = index;
                distinct += 1;
                let Some(lk) = self.lookup(index) else {
                    continue;
                };
                if let Some(r) = visit(lk) {
                    return Some(r);
                }
            }
        }
        None
    }

    fn lookup(&self, index: usize) -> Option<Lookup<'a>> {
        let ll = self.lookups;
        if index >= usz(ll, 0)? {
            return None;
        }
        let d = tail(ll, usz(ll, 2 + 2 * index)?)?;
        u16_at(d, 4)?;
        Some(Lookup { d })
    }
}

/// Um lookup, com as subtabelas já resolvidas (extensão incluída).
#[derive(Clone, Copy)]
pub(crate) struct Lookup<'a> {
    d: &'a [u8],
}

impl<'a> Lookup<'a> {
    /// Subtabelas como `(tipo, dados)`. `ext` é o tipo de extensão da
    /// tabela (7 na `GSUB`, 9 na `GPOS`); o tipo devolvido já é o real.
    pub(crate) fn subtables(&self, ext: u16) -> impl Iterator<Item = (u16, &'a [u8])> + use<'a> {
        let d = self.d;
        let count = usz(d, 4).unwrap_or(0).min(MAX_SUBTABLES);
        (0..count).filter_map(move |i| {
            let ty = u16_at(d, 0)?;
            let sub = tail(d, usz(d, 6 + 2 * i)?)?;
            if ty != ext {
                return Some((ty, sub));
            }
            let real = u16_at(sub, 2)?;
            if u16_at(sub, 0)? != 1 || real == ext {
                return None;
            }
            Some((real, tail(sub, u32_at(sub, 4)? as usize)?))
        })
    }
}

/// Índice do glifo na cobertura `cov` (formatos 1 e 2).
pub(crate) fn coverage_index(cov: &[u8], gid: u16) -> Option<usize> {
    let n = usz(cov, 2)?;
    let (mut lo, mut hi) = (0, n);
    match u16_at(cov, 0)? {
        1 => {
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let g = u16_at(cov, 4 + 2 * mid)?;
                match g.cmp(&gid) {
                    core::cmp::Ordering::Equal => return Some(mid),
                    core::cmp::Ordering::Less => lo = mid + 1,
                    core::cmp::Ordering::Greater => hi = mid,
                }
            }
            None
        }
        2 => {
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let r = 4 + 6 * mid;
                if gid < u16_at(cov, r)? {
                    hi = mid;
                } else if gid > u16_at(cov, r + 2)? {
                    lo = mid + 1;
                } else {
                    return Some(
                        usize::from(u16_at(cov, r + 4)?) + usize::from(gid - u16_at(cov, r)?),
                    );
                }
            }
            None
        }
        _ => None,
    }
}

/// Classe do glifo em `cd` (formatos 1 e 2); 0 se não listado.
pub(crate) fn class_of(cd: &[u8], gid: u16) -> u16 {
    class_of_opt(cd, gid).unwrap_or(0)
}

fn class_of_opt(cd: &[u8], gid: u16) -> Option<u16> {
    match u16_at(cd, 0)? {
        1 => {
            let start = u16_at(cd, 2)?;
            let idx = usize::from(gid.checked_sub(start)?);
            if idx >= usz(cd, 4)? {
                return None;
            }
            u16_at(cd, 6 + 2 * idx)
        }
        2 => {
            let (mut lo, mut hi) = (0, usz(cd, 2)?);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let r = 4 + 6 * mid;
                if gid < u16_at(cd, r)? {
                    hi = mid;
                } else if gid > u16_at(cd, r + 2)? {
                    lo = mid + 1;
                } else {
                    return u16_at(cd, r + 4);
                }
            }
            None
        }
        _ => None,
    }
}

/// `(x, y)` de uma âncora (formatos 1, 2 e 3; só as coordenadas).
pub(crate) fn anchor(d: &[u8]) -> Option<(i32, i32)> {
    if !(1..=3).contains(&u16_at(d, 0)?) {
        return None;
    }
    Some((i32::from(i16_at(d, 2)?), i32::from(i16_at(d, 4)?)))
}
