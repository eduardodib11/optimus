//! `ofont`: parser OpenType do `forge` (ADR 0075, item 7; T-712a).
//!
//! Só leitura de fontes TrueType estáticas (contornos `glyf`, quadráticas).
//! Recusa CFF/CFF2 (`OTTO`), fontes variáveis (`fvar`) e coleções (`ttcf`).
//! As tabelas lidas são `head`, `hhea`, `hmtx`, `maxp`, `cmap` (formatos 4
//! e 12), `loca`, `glyf`, `kern` (formato 0, reserva) e o subconjunto de
//! `GPOS` (pares e marca sobre base) e `GSUB` (simples, múltipla e
//! ligadura) que latim, grego e cirílico usam. O bytecode de hinting não é
//! executado.
//!
//! A fonte é dado não confiável para fins de teste: [`Font::parse`] valida
//! o diretório de tabelas, os comprimentos e a ordenação uma vez, e toda
//! leitura posterior é limitada (nenhum acesso entra em pânico). O trabalho
//! por consulta é limitado (veja [`layout`], [`glyf`] e [`MAX_FONT_LEN`]).
//! As coordenadas saem em unidades da fonte ([`Font::units_per_em`]); a
//! escala para pixels é do `forge`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod cmap;
pub mod glyf;
mod gpos;
mod gsub;
mod kern;
pub mod layout;
mod reader;
#[cfg(test)]
mod testfont;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_fontes;

pub use glyf::{Bounds, Sink};
pub use gsub::{MAX_OUT, Substitution};

use cmap::Cmap;
use layout::Layout;
use reader::{i16_at, sub, u16_at, u32_at, usz};

/// Maior arquivo de fonte aceito, em bytes.
pub const MAX_FONT_LEN: usize = 8 * 1024 * 1024;
/// Maior número de tabelas no diretório.
pub const MAX_TABLES: usize = 64;

/// Motivo de uma fonte ou glifo ser recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Estrutura inválida, truncada ou incoerente.
    Malformed,
    /// Passou de um limite (arquivo, tabelas, pontos, componentes).
    TooLarge,
    /// Falta uma tabela obrigatória.
    MissingTable,
    /// Contornos CFF (`OTTO`): só `glyf` na v1.
    UnsupportedCff,
    /// Fonte variável (`fvar`): só fontes estáticas na v1.
    UnsupportedVariable,
    /// Coleção, `cmap` sem formato 4 ou 12, ou composto por pontos.
    UnsupportedFormat,
}

/// Uma fonte TrueType lida de uma fatia. Não copia nada: todas as tabelas
/// são fatias da entrada.
#[derive(Clone, Debug)]
pub struct Font<'a> {
    units_per_em: u16,
    ascender: i16,
    descender: i16,
    line_gap: i16,
    pub(crate) num_glyphs: u16,
    pub(crate) loca_long: bool,
    pub(crate) loca: &'a [u8],
    pub(crate) glyf: &'a [u8],
    hmtx: &'a [u8],
    num_hmetrics: u16,
    cmap: Cmap<'a>,
    pub(crate) kern: Option<&'a [u8]>,
    pub(crate) gpos: Option<Layout<'a>>,
    pub(crate) gsub: Option<Layout<'a>>,
}

impl<'a> Font<'a> {
    /// Lê uma fonte.
    ///
    /// # Errors
    ///
    /// Veja [`Error`].
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        if data.len() > MAX_FONT_LEN {
            return Err(Error::TooLarge);
        }
        match u32_at(data, 0).ok_or(Error::Malformed)? {
            0x0001_0000 | 0x7472_7565 => {}
            0x4F54_544F => return Err(Error::UnsupportedCff),
            0x7474_6366 => return Err(Error::UnsupportedFormat),
            _ => return Err(Error::Malformed),
        }
        let n = usz(data, 4).ok_or(Error::Malformed)?;
        if n > MAX_TABLES {
            return Err(Error::TooLarge);
        }
        let table = |tag: &[u8; 4]| -> Result<Option<&'a [u8]>, Error> {
            for i in 0..n {
                let rec = 12 + 16 * i;
                let t = data.get(rec..rec + 4).ok_or(Error::Malformed)?;
                if t == tag {
                    let off = u32_at(data, rec + 8).ok_or(Error::Malformed)? as usize;
                    let len = u32_at(data, rec + 12).ok_or(Error::Malformed)? as usize;
                    return sub(data, off, len).map(Some).ok_or(Error::Malformed);
                }
            }
            Ok(None)
        };
        let need = |tag: &[u8; 4]| table(tag)?.ok_or(Error::MissingTable);
        // Todo registro do diretório tem de caber no arquivo.
        for i in 0..n {
            let rec = 12 + 16 * i;
            let (off, len) = (u32_at(data, rec + 8), u32_at(data, rec + 12));
            let (Some(off), Some(len)) = (off, len) else {
                return Err(Error::Malformed);
            };
            sub(data, off as usize, len as usize).ok_or(Error::Malformed)?;
        }
        if table(b"fvar")?.is_some() {
            return Err(Error::UnsupportedVariable);
        }

        let head = need(b"head")?;
        let units_per_em = u16_at(head, 18).ok_or(Error::Malformed)?;
        let loca_long = match i16_at(head, 50).ok_or(Error::Malformed)? {
            0 => false,
            1 => true,
            _ => return Err(Error::Malformed),
        };
        if u32_at(head, 12) != Some(0x5F0F_3CF5) || !(16..=16384).contains(&units_per_em) {
            return Err(Error::Malformed);
        }
        let hhea = need(b"hhea")?;
        let (ascender, descender, line_gap, num_hmetrics) = (
            i16_at(hhea, 4).ok_or(Error::Malformed)?,
            i16_at(hhea, 6).ok_or(Error::Malformed)?,
            i16_at(hhea, 8).ok_or(Error::Malformed)?,
            u16_at(hhea, 34).ok_or(Error::Malformed)?,
        );
        let num_glyphs = u16_at(need(b"maxp")?, 4).ok_or(Error::Malformed)?;
        if num_glyphs == 0 || num_hmetrics == 0 || num_hmetrics > num_glyphs {
            return Err(Error::Malformed);
        }
        let hmtx = need(b"hmtx")?;
        let nh = usize::from(num_hmetrics);
        if hmtx.len() < 4 * nh + 2 * (usize::from(num_glyphs) - nh) {
            return Err(Error::Malformed);
        }
        let loca = need(b"loca")?;
        if loca.len() < (usize::from(num_glyphs) + 1) * if loca_long { 4 } else { 2 } {
            return Err(Error::Malformed);
        }
        let layout = |tag: &[u8; 4]| match table(tag)? {
            Some(d) => Layout::parse(d).map(Some),
            None => Ok(None),
        };
        let kern = table(b"kern")?.filter(|k| kern::valid(k));
        Ok(Font {
            units_per_em,
            ascender,
            descender,
            line_gap,
            num_glyphs,
            loca_long,
            loca,
            glyf: need(b"glyf")?,
            hmtx,
            num_hmetrics,
            cmap: Cmap::parse(need(b"cmap")?)?,
            kern,
            gpos: layout(b"GPOS")?,
            gsub: layout(b"GSUB")?,
        })
    }

    /// Unidades da fonte por em (16 a 16384).
    #[must_use]
    pub fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    /// Ascendente da linha, em unidades da fonte (`hhea`).
    #[must_use]
    pub fn ascender(&self) -> i16 {
        self.ascender
    }

    /// Descendente da linha (negativo), em unidades da fonte (`hhea`).
    #[must_use]
    pub fn descender(&self) -> i16 {
        self.descender
    }

    /// Espaço extra entre linhas, em unidades da fonte (`hhea`).
    #[must_use]
    pub fn line_gap(&self) -> i16 {
        self.line_gap
    }

    /// Número de glifos da fonte.
    #[must_use]
    pub fn num_glyphs(&self) -> u16 {
        self.num_glyphs
    }

    /// Glifo do caractere, ou 0 (`.notdef`) se a fonte não o tem.
    #[must_use]
    pub fn glyph_id(&self, c: char) -> u16 {
        let g = self.cmap.glyph(u32::from(c));
        if g < self.num_glyphs { g } else { 0 }
    }

    /// Avanço horizontal do glifo, em unidades da fonte; 0 fora da fonte.
    #[must_use]
    pub fn advance(&self, gid: u16) -> u16 {
        if gid >= self.num_glyphs {
            return 0;
        }
        let i = usize::from(gid.min(self.num_hmetrics - 1));
        u16_at(self.hmtx, 4 * i).unwrap_or(0)
    }

    /// Avanço lateral esquerdo do glifo, em unidades da fonte.
    #[must_use]
    pub fn left_side_bearing(&self, gid: u16) -> i16 {
        if gid >= self.num_glyphs {
            return 0;
        }
        let nh = usize::from(self.num_hmetrics);
        let g = usize::from(gid);
        let at = if g < nh {
            4 * g + 2
        } else {
            4 * nh + 2 * (g - nh)
        };
        i16_at(self.hmtx, at).unwrap_or(0)
    }
}
