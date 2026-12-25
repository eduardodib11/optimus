//! Itens da memória gravados num `MemoryObject` (`Recall.lembrar` e as
//! ferramentas `memory.search` e `memory.list`): um depois do outro, cada um com 24 bytes
//! de cabeçalho (`id: u64`, `data: i64` em ns desde 1970, `etiquetas: u8`,
//! `tipo: u8`, `len: u16` e 4 zeros) e o texto, arredondado a 8.

/// Etiquetas de origem (ADR 0085, item 4).
pub mod etiqueta {
    /// Veio do usuário.
    pub const USER: u8 = 1;
    /// Veio do sistema.
    pub const SYSTEM: u8 = 2;
    /// Veio de arquivo local.
    pub const LOCAL: u8 = 4;
    /// Veio de fora.
    pub const EXTERNAL: u8 = 8;
    /// Passou por um modelo.
    pub const AI: u8 = 16;
}

/// Bytes do cabeçalho de um item.
pub const CABECA: usize = 24;

/// Tipo de memória (ADR 0087, item 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    /// Pedidos e respostas.
    Episodica,
    /// O que o usuário afirmou e confirmou.
    Perfil,
    /// Documentos indexados.
    Semantica,
}

/// Um item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item<'a> {
    /// Identificador.
    pub id: u64,
    /// Data, em ns desde 1970 UTC.
    pub data: i64,
    /// Bits de [`etiqueta`].
    pub etiquetas: u8,
    /// Tipo de memória.
    pub tipo: Tipo,
    /// Texto (até 4 KiB).
    pub texto: &'a str,
}

/// Grava `item` no começo de `buf` e devolve os bytes usados; `None` se não
/// cabe.
#[must_use]
pub fn grava(item: &Item<'_>, buf: &mut [u8]) -> Option<usize> {
    let len = u16::try_from(item.texto.len()).ok()?;
    let total = CABECA + item.texto.len().next_multiple_of(8);
    let b = buf.get_mut(..total)?;
    b.fill(0);
    b[..8].copy_from_slice(&item.id.to_le_bytes());
    b[8..16].copy_from_slice(&item.data.to_le_bytes());
    b[16] = item.etiquetas;
    b[17] = item.tipo as u8;
    b[18..20].copy_from_slice(&len.to_le_bytes());
    b[CABECA..CABECA + item.texto.len()].copy_from_slice(item.texto.as_bytes());
    Some(total)
}

/// Lê o item do começo de `buf` e devolve também os bytes que ele ocupa;
/// `None` se está malformado.
#[must_use]
pub fn le(buf: &[u8]) -> Option<(Item<'_>, usize)> {
    let cabeca = buf.get(..CABECA)?;
    let oito = |i: usize| <[u8; 8]>::try_from(&cabeca[i..i + 8]).ok();
    let tipo = match cabeca[17] {
        0 => Tipo::Episodica,
        1 => Tipo::Perfil,
        2 => Tipo::Semantica,
        _ => return None,
    };
    let len = usize::from(u16::from_le_bytes([cabeca[18], cabeca[19]]));
    let total = CABECA + len.next_multiple_of(8);
    let resto = buf.get(CABECA..total)?;
    let item = Item {
        id: u64::from_le_bytes(oito(0)?),
        data: i64::from_le_bytes(oito(8)?),
        etiquetas: cabeca[16],
        tipo,
        texto: core::str::from_utf8(&resto[..len]).ok()?,
    };
    Some((item, total))
}
