//! Os segmentos somente-anexo de `/data/ai` (ADR 0087, item 9).
//!
//! Um segmento é um cabeçalho de [`CABECA`] bytes (`OMEM`, versão 1, o próximo
//! identificador e o número do segmento que ele substitui, 0 se nenhum) e os
//! registros, um depois do outro. Cada registro: tamanho total (`u32`, múltiplo
//! de 8), tipo, etiquetas, tamanho da fonte, zero, `id` (`u64`), data (`i64`,
//! ns), tamanho do texto (`u32`), zeros, fonte, texto e o preenchimento.
//!
//! Apagar é regravar: nasce um segmento novo sem o item, que diz qual
//! substitui, e o velho é removido. Uma queda no meio deixa os dois, e a
//! abertura remove o velho.

use alloc::string::{String, ToString};
use alloc::vec::Vec;

use oai::itens::{Tipo, etiqueta};

/// Bytes do cabeçalho de um segmento.
pub const CABECA: usize = 24;
/// Bytes fixos de um registro.
const FIXO: usize = 32;
const MAGIC: &[u8; 4] = b"OMEM";
const VERSAO: u16 = 1;
/// Maior texto de um item (ADR 0087, item 2).
pub const MAX_TEXTO: usize = 4096;
/// Maior fonte (de onde o item veio).
pub const MAX_FONTE: usize = 255;

/// Um item guardado.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Identificador, que nunca é reaproveitado.
    pub id: u64,
    /// Tipo de memória.
    pub tipo: Tipo,
    /// Data, em ns desde 1970 UTC; 0 se o relógio não respondeu.
    pub data: i64,
    /// Etiquetas de origem (`oai::itens::etiqueta`); nunca vazias.
    pub etiquetas: u8,
    /// De onde veio: pedido, conversa, arquivo ou página.
    pub fonte: String,
    /// O texto, até [`MAX_TEXTO`] bytes.
    pub texto: String,
}

impl Item {
    /// Bytes do registro deste item.
    #[must_use]
    pub fn tamanho(&self) -> usize {
        (FIXO + self.fonte.len() + self.texto.len()).next_multiple_of(8)
    }

    /// Acrescenta o registro a `out`.
    pub fn grava(&self, out: &mut Vec<u8>) {
        let total = self.tamanho();
        let inicio = out.len();
        out.extend_from_slice(&u32::try_from(total).unwrap_or(0).to_le_bytes());
        out.push(self.tipo as u8);
        out.push(self.etiquetas);
        out.push(u8::try_from(self.fonte.len()).unwrap_or(0));
        out.push(0);
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&self.data.to_le_bytes());
        out.extend_from_slice(&u32::try_from(self.texto.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(self.fonte.as_bytes());
        out.extend_from_slice(self.texto.as_bytes());
        out.resize(inicio + total, 0);
    }
}

/// O cabeçalho de um segmento novo.
#[must_use]
pub fn cabeca(proximo: u64, substitui: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(CABECA);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSAO.to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    out.extend_from_slice(&proximo.to_le_bytes());
    out.extend_from_slice(&substitui.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out
}

/// Um segmento lido.
#[derive(Debug, PartialEq, Eq)]
pub struct Segmento {
    /// O próximo identificador quando ele nasceu.
    pub proximo: u64,
    /// O segmento que ele substitui, 0 se nenhum.
    pub substitui: u32,
    /// Os itens até o primeiro registro ruim.
    pub itens: Vec<Item>,
    /// Bytes bons; menor que o arquivo se há lixo no fim.
    pub bons: usize,
}

fn u32_em(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}

fn u64_em(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

fn registro(b: &[u8]) -> Option<(Item, usize)> {
    let total = usize::try_from(u32_em(b, 0)?).ok()?;
    let r = b.get(..total)?;
    let tipo = match *r.get(4)? {
        0 => Tipo::Episodica,
        1 => Tipo::Perfil,
        2 => Tipo::Semantica,
        _ => return None,
    };
    let fonte = usize::from(*r.get(6)?);
    let texto = usize::try_from(u32_em(r, 24)?).ok()?;
    if texto > MAX_TEXTO || total != (FIXO + fonte + texto).next_multiple_of(8) {
        return None;
    }
    let s = |de: usize, n: usize| core::str::from_utf8(r.get(de..de + n)?).ok();
    // Etiqueta desconhecida ou nenhuma: não se sabe de onde veio.
    let bits = *r.get(5)?;
    let conhecidas =
        etiqueta::USER | etiqueta::SYSTEM | etiqueta::LOCAL | etiqueta::EXTERNAL | etiqueta::AI;
    let etiquetas = match bits & conhecidas {
        0 => etiqueta::EXTERNAL,
        e if e != bits => e | etiqueta::EXTERNAL,
        e => e,
    };
    let item = Item {
        id: u64_em(r, 8)?,
        tipo,
        data: u64_em(r, 16)?.cast_signed(),
        etiquetas,
        fonte: s(FIXO, fonte)?.to_string(),
        texto: s(FIXO + fonte, texto)?.to_string(),
    };
    Some((item, total))
}

/// Lê um segmento; `None` se o cabeçalho não é de um segmento desta versão.
#[must_use]
pub fn le(b: &[u8]) -> Option<Segmento> {
    let cabeca = b.get(..CABECA)?;
    if &cabeca[..4] != MAGIC || cabeca[4..6] != VERSAO.to_le_bytes() {
        return None;
    }
    let mut seg = Segmento {
        proximo: u64_em(cabeca, 8)?,
        substitui: u32_em(cabeca, 16)?,
        itens: Vec::new(),
        bons: CABECA,
    };
    while let Some((item, n)) = b.get(seg.bons..).and_then(registro) {
        seg.itens.push(item);
        seg.bons += n;
    }
    Some(seg)
}
