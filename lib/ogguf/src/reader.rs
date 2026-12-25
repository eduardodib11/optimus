//! Cursor com toda leitura conferida.

use crate::Error;

#[derive(Clone, Debug)]
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    pub(crate) fn data(&self) -> &'a [u8] {
        self.data
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        let s = self.data.get(self.pos..end).ok_or(Error::Truncated)?;
        self.pos = end;
        Ok(s)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| Error::Truncated)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        self.array().map(u64::from_le_bytes)
    }

    /// Um `u64` que conta coisas, limitado a `max`.
    pub(crate) fn count(&mut self, max: u64) -> Result<usize, Error> {
        let n = self.u64()?;
        if n > max {
            return Err(Error::TooLarge);
        }
        usize::try_from(n).map_err(|_| Error::TooLarge)
    }

    /// Texto do GGUF: `u64` com o tamanho e os bytes em UTF-8.
    pub(crate) fn string(&mut self, max: u64) -> Result<&'a str, Error> {
        let n = self.count(max)?;
        core::str::from_utf8(self.take(n)?).map_err(|_| Error::BadValue)
    }
}
