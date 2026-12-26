//! Valores dos metadados.

use crate::reader::Reader;
use crate::{Error, MAX_ARRAY_LEN, MAX_BYTE_ARRAY_LEN, MAX_STRING_LEN};

/// Um valor de metadado.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(missing_docs)]
pub enum Value<'a> {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    F32(f32),
    F64(f64),
    Bool(bool),
    Str(&'a str),
    Array(Array<'a>),
}

/// Um array de metadados, já conferido; os elementos são lidos ao percorrer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Array<'a> {
    kind: u32,
    len: usize,
    bytes: &'a [u8],
}

const UINT8: u32 = 0;
const STRING: u32 = 8;
const ARRAY: u32 = 9;

impl<'a> Value<'a> {
    pub(crate) fn read(r: &mut Reader<'a>) -> Result<Self, Error> {
        let kind = r.u32()?;
        if kind != ARRAY {
            return Self::scalar(r, kind);
        }
        let kind = r.u32()?;
        let max = if kind == UINT8 {
            MAX_BYTE_ARRAY_LEN
        } else {
            MAX_ARRAY_LEN
        };
        let len = r.count(max)?;
        let start = r.pos();
        if kind == UINT8 {
            // Todo byte é um `u8`: basta caberem no arquivo.
            r.take(len)?;
        } else {
            // Cada elemento é lido uma vez aqui: tipo, UTF-8 e booleanos
            // ficam conferidos e a iteração depois não falha.
            for _ in 0..len {
                Self::scalar(r, kind)?;
            }
        }
        if len == 0 && !matches!(kind, 0..=8 | 10..=12) {
            return Err(Error::BadValue);
        }
        let bytes = r.data().get(start..r.pos()).ok_or(Error::Truncated)?;
        Ok(Self::Array(Array { kind, len, bytes }))
    }

    fn scalar(r: &mut Reader<'a>, kind: u32) -> Result<Self, Error> {
        Ok(match kind {
            0 => Self::U8(u8::from_le_bytes(r.array()?)),
            1 => Self::I8(i8::from_le_bytes(r.array()?)),
            2 => Self::U16(u16::from_le_bytes(r.array()?)),
            3 => Self::I16(i16::from_le_bytes(r.array()?)),
            4 => Self::U32(r.u32()?),
            5 => Self::I32(i32::from_le_bytes(r.array()?)),
            6 => Self::F32(f32::from_le_bytes(r.array()?)),
            7 => match r.array::<1>()? {
                [0] => Self::Bool(false),
                [1] => Self::Bool(true),
                _ => return Err(Error::BadValue),
            },
            STRING => Self::Str(r.string(MAX_STRING_LEN)?),
            10 => Self::U64(r.u64()?),
            11 => Self::I64(i64::from_le_bytes(r.array()?)),
            12 => Self::F64(f64::from_le_bytes(r.array()?)),
            _ => return Err(Error::BadValue),
        })
    }

    /// Um inteiro de qualquer largura que caiba em `u32`. O `llama.cpp`
    /// grava o mesmo parâmetro com tipos diferentes conforme o modelo.
    #[must_use]
    pub fn as_u32(&self) -> Option<u32> {
        match *self {
            Self::U8(v) => Some(v.into()),
            Self::U16(v) => Some(v.into()),
            Self::U32(v) => Some(v),
            Self::U64(v) => v.try_into().ok(),
            Self::I8(v) => v.try_into().ok(),
            Self::I16(v) => v.try_into().ok(),
            Self::I32(v) => v.try_into().ok(),
            Self::I64(v) => v.try_into().ok(),
            _ => None,
        }
    }

    /// O `f32`, se o valor for um.
    #[must_use]
    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Self::F32(v) => Some(v),
            _ => None,
        }
    }

    /// O booleano, se o valor for um.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(v) => Some(v),
            _ => None,
        }
    }

    /// O texto, se o valor for um.
    #[must_use]
    pub fn as_str(&self) -> Option<&'a str> {
        match *self {
            Self::Str(v) => Some(v),
            _ => None,
        }
    }

    /// O array, se o valor for um.
    #[must_use]
    pub fn as_array(&self) -> Option<Array<'a>> {
        match *self {
            Self::Array(v) => Some(v),
            _ => None,
        }
    }
}

impl<'a> Array<'a> {
    /// Número de elementos.
    #[must_use]
    pub fn len(&self) -> usize {
        self.len
    }

    /// Sem elementos.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Os bytes de um array de `u8`, sem copiar.
    #[must_use]
    pub fn as_bytes(&self) -> Option<&'a [u8]> {
        (self.kind == UINT8).then_some(self.bytes)
    }

    /// Os elementos, na ordem do arquivo.
    pub fn iter(&self) -> impl Iterator<Item = Value<'a>> + use<'a> {
        let mut r = Reader::new(self.bytes);
        let kind = self.kind;
        (0..self.len).map_while(move |_| Value::scalar(&mut r, kind).ok())
    }
}
