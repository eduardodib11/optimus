//! O formato binário do token `instantaneo` (ADR 0077, item 6; T-746), que é
//! também o dos dados de `optimus.hud.Feed@1`. É entrada hostil como a spec:
//! [`decode`] confere tudo e recusa o bloco inteiro.
//!
//! Tudo em little-endian. Cabeçalho de 16 bytes: `HUDT`, versão `1`, tipo,
//! dois bytes zero e dois `u32`. Tabela (tipo 1): colunas e linhas; cada
//! coluna é `u16` de tamanho e o nome; cada célula é um byte de tipo (0
//! vazia; 1 texto, `u16` e bytes; 2 número, `i64` de mantissa e `u8` de
//! escala). Imagem (tipo 3): largura, altura e `largura × altura` pixels
//! `ARGB8888`.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::reader::forbidden;
use crate::{Cell, Error, MAX_COLUMNS, MAX_POINTS, MAX_TEXT, MAX_TITLE, Number, Rows};

const MAGIC: &[u8; 4] = b"HUDT";
const CABECALHO: usize = 16;
const TABELA: u8 = 1;
const IMAGEM: u8 = 3;
/// Bytes de uma tabela codificada.
pub const MAX_TABLE_BYTES: usize = 64 * 1024;
/// Largura e altura de uma imagem.
pub const MAX_IMAGE_SIDE: u32 = 512;
/// Bytes do maior bloco.
pub const MAX_SNAPSHOT: usize = CABECALHO + (MAX_IMAGE_SIDE * MAX_IMAGE_SIDE * 4) as usize;

/// O conteúdo de um `instantaneo`.
#[derive(Clone, Debug, PartialEq)]
pub enum Snapshot {
    /// Tabela; uma série de gráfico é uma coluna de números.
    Table(Rows),
    /// Imagem já decodificada.
    Image {
        /// Largura em pixels.
        width: u16,
        /// Altura em pixels.
        height: u16,
        /// `ARGB8888`, linha a linha.
        pixels: Arc<[u32]>,
    },
}

impl Snapshot {
    /// Memória que o conteúdo ocupa, para a cota de quem o guarda.
    #[must_use]
    pub fn memory(&self) -> usize {
        match self {
            Self::Image { pixels, .. } => pixels.len() * 4,
            Self::Table(t) => {
                let texto = |c: &Cell| match c {
                    Cell::Text(s) => s.len(),
                    _ => 0,
                };
                let celulas: usize = t
                    .rows
                    .iter()
                    .flatten()
                    .map(|c| size_of::<Cell>() + texto(c))
                    .sum();
                t.columns.iter().map(String::len).sum::<usize>() + celulas
            }
        }
    }
}

/// Escreve um bloco (o lado do provedor) num buffer dele, sem alocar. Quem
/// passa dos limites é recusado por [`decode`].
pub struct Writer<'a> {
    buf: &'a mut [u8],
    len: usize,
    coube: bool,
}

impl<'a> Writer<'a> {
    fn new(buf: &'a mut [u8], tipo: u8, a: u32, b: u32) -> Self {
        let mut w = Self {
            buf,
            len: 0,
            coube: true,
        };
        w.put(MAGIC);
        w.put(&[1, tipo, 0, 0]);
        w.put(&a.to_le_bytes());
        w.put(&b.to_le_bytes());
        w
    }

    /// Uma tabela: em seguida vão os `columns` nomes ([`Writer::name`]) e as
    /// `columns × rows` células, linha a linha.
    pub fn table(buf: &'a mut [u8], columns: u32, rows: u32) -> Self {
        Self::new(buf, TABELA, columns, rows)
    }

    /// Uma imagem: em seguida vão os `width × height` pixels.
    pub fn image(buf: &'a mut [u8], width: u16, height: u16) -> Self {
        Self::new(buf, IMAGEM, u32::from(width), u32::from(height))
    }

    fn put(&mut self, bytes: &[u8]) {
        match self.buf.get_mut(self.len..self.len + bytes.len()) {
            Some(d) => {
                d.copy_from_slice(bytes);
                self.len += bytes.len();
            }
            None => self.coube = false,
        }
    }

    /// O nome de uma coluna.
    pub fn name(&mut self, s: &str) {
        let len = u16::try_from(s.len()).unwrap_or(u16::MAX);
        self.put(&len.to_le_bytes());
        self.put(s.as_bytes());
    }

    /// Célula vazia.
    pub fn empty(&mut self) {
        self.put(&[0]);
    }

    /// Célula de texto.
    pub fn text(&mut self, s: &str) {
        self.put(&[1]);
        self.name(s);
    }

    /// Célula de número.
    pub fn number(&mut self, n: Number) {
        self.put(&[2]);
        self.put(&n.mantissa.to_le_bytes());
        self.put(&[n.scale]);
    }

    /// Um pixel `ARGB8888`.
    pub fn pixel(&mut self, p: u32) {
        self.put(&p.to_le_bytes());
    }

    /// Bytes escritos; `None` se não couberam.
    #[must_use]
    pub fn finish(self) -> Option<usize> {
        self.coube.then_some(self.len)
    }
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (a, b) = self.0.split_at_checked(n).ok_or(Error::Invalid("token"))?;
        self.0 = b;
        Ok(a)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut a = [0; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    fn text(&mut self, max: usize) -> Result<String, Error> {
        let n = usize::from(u16::from_le_bytes(self.array()?));
        if n > max {
            return Err(Error::Limit("token"));
        }
        let s = core::str::from_utf8(self.take(n)?).map_err(|_| Error::Invalid("token"))?;
        if s.chars().any(|c| forbidden(c, false)) {
            return Err(Error::Invalid("token"));
        }
        Ok(String::from(s))
    }

    fn cell(&mut self) -> Result<Cell, Error> {
        Ok(match self.array::<1>()?[0] {
            0 => Cell::Empty,
            1 => Cell::Text(self.text(MAX_TEXT)?),
            2 => {
                let mantissa = i64::from_le_bytes(self.array()?);
                let scale = self.array::<1>()?[0];
                if scale > ojson::MAX_SCALE {
                    return Err(Error::Limit("token"));
                }
                Cell::Number(Number { mantissa, scale })
            }
            _ => return Err(Error::Invalid("token")),
        })
    }
}

/// Confere e lê um bloco.
///
/// # Errors
/// [`Error::Invalid`] ou [`Error::Limit`] na primeira violação, inclusive
/// bytes sobrando.
pub fn decode(input: &[u8]) -> Result<Snapshot, Error> {
    let mut r = Bytes(input);
    if r.take(4)? != MAGIC || r.array::<1>()? != [1] {
        return Err(Error::Invalid("token"));
    }
    let tipo = r.array::<1>()?[0];
    if r.array::<2>()? != [0, 0] {
        return Err(Error::Invalid("token"));
    }
    let a = u32::from_le_bytes(r.array()?);
    let b = u32::from_le_bytes(r.array()?);
    let snapshot = match tipo {
        TABELA => {
            let (cols, rows) = (a as usize, b as usize);
            if input.len() > MAX_TABLE_BYTES || cols > MAX_COLUMNS || rows > MAX_POINTS {
                return Err(Error::Limit("token"));
            }
            if cols == 0 {
                return Err(Error::Invalid("token"));
            }
            let mut columns = Vec::with_capacity(cols);
            for _ in 0..cols {
                columns.push(r.text(MAX_TITLE)?);
            }
            // Sem `with_capacity` pelo cabeçalho: só cresce com o que veio.
            let mut table = Vec::new();
            for _ in 0..rows {
                let mut row = Vec::new();
                for _ in 0..cols {
                    row.push(r.cell()?);
                }
                table.push(row);
            }
            Snapshot::Table(Rows {
                columns,
                rows: table,
            })
        }
        IMAGEM => {
            if a > MAX_IMAGE_SIDE || b > MAX_IMAGE_SIDE {
                return Err(Error::Limit("token"));
            }
            if a == 0 || b == 0 {
                return Err(Error::Invalid("token"));
            }
            let bytes = r.take(a as usize * b as usize * 4)?;
            let pixels = bytes
                .chunks_exact(4)
                .map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]))
                .collect();
            Snapshot::Image {
                width: u16::try_from(a).map_err(|_| Error::Limit("token"))?,
                height: u16::try_from(b).map_err(|_| Error::Limit("token"))?,
                pixels,
            }
        }
        _ => return Err(Error::Invalid("token")),
    };
    if !r.0.is_empty() {
        return Err(Error::Invalid("token"));
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// Uma tabela de duas colunas por duas linhas.
    fn tabela(buf: &mut [u8], nome: &str) -> usize {
        let mut w = Writer::table(buf, 2, 2);
        w.name(nome);
        w.name("bytes");
        w.text("a");
        w.number(Number::int(7));
        w.empty();
        w.number(Number {
            mantissa: -15,
            scale: 1,
        });
        w.finish().unwrap()
    }

    #[test]
    fn tabela_e_imagem_vao_e_voltam() {
        let mut buf = [0; 128];
        let n = tabela(&mut buf, "nome");
        let esperada = Rows {
            columns: vec![String::from("nome"), String::from("bytes")],
            rows: vec![
                vec![Cell::Text(String::from("a")), Cell::Number(Number::int(7))],
                vec![
                    Cell::Empty,
                    Cell::Number(Number {
                        mantissa: -15,
                        scale: 1,
                    }),
                ],
            ],
        };
        assert_eq!(decode(&buf[..n]), Ok(Snapshot::Table(esperada)));
        let mut w = Writer::image(&mut buf, 2, 1);
        w.pixel(0xff00_0000);
        w.pixel(0xffff_ffff);
        let n = w.finish().unwrap();
        assert!(
            matches!(decode(&buf[..n]), Ok(Snapshot::Image { width: 2, height: 1, ref pixels })
            if **pixels == [0xff00_0000, 0xffff_ffff])
        );
    }

    #[test]
    fn bloco_cortado_sobrando_ou_hostil_e_recusado() {
        let mut buf = [0; 128];
        let n = tabela(&mut buf, "nome");
        for i in 0..n {
            assert!(decode(&buf[..i]).is_err(), "cortado em {i}");
        }
        assert!(decode(&buf[..=n]).is_err(), "byte sobrando");
        let cabecalho = |buf: &mut [u8], tipo, a, b| {
            let n = Writer::new(buf, tipo, a, b).finish().unwrap();
            decode(&buf[..n])
        };
        // Linhas demais anunciadas no cabeçalho, sem dados.
        assert!(cabecalho(&mut buf, TABELA, 1, u32::MAX).is_err());
        assert!(cabecalho(&mut buf, IMAGEM, MAX_IMAGE_SIDE + 1, 1).is_err());
        assert!(cabecalho(&mut buf, IMAGEM, 0, 1).is_err());
        assert!(cabecalho(&mut buf, 2, 1, 1).is_err());
        let n = tabela(&mut buf, "a\u{202e}b");
        assert!(decode(&buf[..n]).is_err());
        assert_eq!(Writer::image(&mut [0; 8], 1, 1).finish(), None);
    }
}
