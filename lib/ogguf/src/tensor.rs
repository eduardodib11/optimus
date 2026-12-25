//! Entradas de tensor e os dados de cada um.

use alloc::vec::Vec;

use crate::reader::Reader;
use crate::{Error, MAX_NAME_LEN};

/// Tipos aceitos (ADR 0084, item 4, com a ADR 0092).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TensorType {
    /// Precisão simples, só em tensores de uma dimensão (as normas).
    F32,
    /// Meia precisão.
    F16,
    /// `bfloat16`.
    Bf16,
    /// Blocos de 32 pesos em 8 bits.
    Q8_0,
    /// Superblocos de 256 pesos em 4 bits.
    Q4K,
    /// Superblocos de 256 pesos em 5 bits.
    Q5K,
    /// Superblocos de 256 pesos em 6 bits.
    Q6K,
}

impl TensorType {
    /// Do número `ggml_type` e do número de dimensões.
    fn from_gguf(id: u32, n_dims: usize) -> Result<Self, Error> {
        match id {
            0 if n_dims == 1 => Ok(Self::F32),
            1 => Ok(Self::F16),
            8 => Ok(Self::Q8_0),
            12 => Ok(Self::Q4K),
            13 => Ok(Self::Q5K),
            14 => Ok(Self::Q6K),
            30 => Ok(Self::Bf16),
            _ => Err(Error::UnsupportedType(id)),
        }
    }

    /// Pesos por bloco; a primeira dimensão é múltiplo disto.
    #[must_use]
    pub fn block_len(self) -> usize {
        match self {
            Self::F32 | Self::F16 | Self::Bf16 => 1,
            Self::Q8_0 => 32,
            Self::Q4K | Self::Q5K | Self::Q6K => 256,
        }
    }

    /// Bytes por bloco.
    #[must_use]
    pub fn block_bytes(self) -> usize {
        match self {
            Self::F32 => 4,
            Self::F16 | Self::Bf16 => 2,
            Self::Q8_0 => 34,
            Self::Q4K => 144,
            Self::Q5K => 176,
            Self::Q6K => 210,
        }
    }
}

/// Um tensor: nome, tipo, forma e os bytes dele no arquivo.
#[derive(Clone, Copy, Debug)]
pub struct Tensor<'a> {
    name: &'a str,
    kind: TensorType,
    dims: [usize; 4],
    n_dims: usize,
    data: &'a [u8],
}

impl<'a> Tensor<'a> {
    /// Nome no GGUF (`blk.0.attn_q.weight`).
    #[must_use]
    pub fn name(&self) -> &'a str {
        self.name
    }

    /// Tipo dos pesos.
    #[must_use]
    pub fn kind(&self) -> TensorType {
        self.kind
    }

    /// Dimensões, da mais interna (a linha) para fora, como no GGUF.
    #[must_use]
    pub fn dims(&self) -> &[usize] {
        self.dims.get(..self.n_dims).unwrap_or_default()
    }

    /// Os bytes dos pesos: exatamente o que o tipo e a forma pedem.
    #[must_use]
    pub fn data(&self) -> &'a [u8] {
        self.data
    }
}

/// Entrada lida, com o deslocamento relativo ao começo dos dados.
struct Info<'a> {
    name: &'a str,
    kind: TensorType,
    dims: [usize; 4],
    n_dims: usize,
    offset: usize,
    len: usize,
}

fn read_info<'a>(r: &mut Reader<'a>) -> Result<Info<'a>, Error> {
    let name = r.string(MAX_NAME_LEN)?;
    let n_dims = r.u32()? as usize;
    if name.is_empty() || !(1..=4).contains(&n_dims) {
        return Err(Error::BadShape);
    }
    let mut dims = [1usize; 4];
    let mut elements = 1usize;
    for d in dims.iter_mut().take(n_dims) {
        *d = usize::try_from(r.u64()?).map_err(|_| Error::TooLarge)?;
        elements = elements.checked_mul(*d).ok_or(Error::TooLarge)?;
    }
    let kind = TensorType::from_gguf(r.u32()?, n_dims)?;
    if elements == 0 || !dims[0].is_multiple_of(kind.block_len()) {
        return Err(Error::BadShape);
    }
    let len = (elements / kind.block_len())
        .checked_mul(kind.block_bytes())
        .ok_or(Error::TooLarge)?;
    let offset = usize::try_from(r.u64()?).map_err(|_| Error::BadOffset)?;
    Ok(Info {
        name,
        kind,
        dims,
        n_dims,
        offset,
        len,
    })
}

/// Lê as entradas, confere o lugar dos dados e devolve ordenado pelo nome.
pub(crate) fn read_all<'a>(
    r: &mut Reader<'a>,
    count: usize,
    alignment: usize,
) -> Result<Vec<Tensor<'a>>, Error> {
    let mut infos = Vec::new();
    for _ in 0..count {
        infos.push(read_info(r)?);
    }
    let file = r.data();
    let header_end = r.pos();
    let align = |n: usize| n.checked_next_multiple_of(alignment).ok_or(Error::TooLarge);
    let data_start = align(header_end)?;

    let mut tensors = Vec::new();
    // Fim dos dados lidos até aqui, relativo a `data_start`.
    let mut end = 0usize;
    for i in infos {
        if i.offset != align(end)? {
            return Err(Error::BadOffset);
        }
        end = i.offset.checked_add(i.len).ok_or(Error::TooLarge)?;
        let start = data_start.checked_add(i.offset).ok_or(Error::TooLarge)?;
        let stop = data_start.checked_add(end).ok_or(Error::TooLarge)?;
        tensors.push(Tensor {
            name: i.name,
            kind: i.kind,
            dims: i.dims,
            n_dims: i.n_dims,
            data: file.get(start..stop).ok_or(Error::Truncated)?,
        });
    }
    // Depois do último tensor só cabe o preenchimento.
    if file.len() > data_start.saturating_add(align(end)?) {
        return Err(Error::BadOffset);
    }

    tensors.sort_unstable_by_key(|t| t.name);
    if tensors.windows(2).any(|w| w[0].name == w[1].name) {
        return Err(Error::Duplicate);
    }
    Ok(tensors)
}
