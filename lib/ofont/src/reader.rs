//! Leitura big-endian com limites. Toda função devolve `None` fora da fatia:
//! nenhum acesso do parser entra em pânico por causa de dado externo.

pub(crate) fn u8_at(d: &[u8], o: usize) -> Option<u8> {
    d.get(o).copied()
}

pub(crate) fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    let b = d.get(o..o.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

pub(crate) fn i16_at(d: &[u8], o: usize) -> Option<i16> {
    u16_at(d, o).map(u16::cast_signed)
}

pub(crate) fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    let b = d.get(o..o.checked_add(4)?)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// `len` bytes a partir de `o`.
pub(crate) fn sub(d: &[u8], o: usize, len: usize) -> Option<&[u8]> {
    d.get(o..o.checked_add(len)?)
}

/// Tudo a partir de `o`.
pub(crate) fn tail(d: &[u8], o: usize) -> Option<&[u8]> {
    d.get(o..)
}

/// `u16` em `o` como `usize` (deslocamento ou contagem).
pub(crate) fn usz(d: &[u8], o: usize) -> Option<usize> {
    u16_at(d, o).map(usize::from)
}
