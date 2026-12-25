//! Leitura da resposta, por máquina de estados.

use crate::Error;

/// Maior número de campos de cabeçalho.
pub const MAX_HEADERS: usize = 100;
/// Maior linha de tamanho de *chunk* ou de *trailer*, com o CRLF.
const MAX_LINE: usize = 256;
/// Maior número de linhas de *trailer*.
const MAX_TRAILERS: usize = 32;
/// Maior número de respostas `1xx` antes da final.
const MAX_INTERIM: usize = 4;

#[derive(Clone, Copy)]
enum State {
    Head,
    /// Corpo por `Content-Length`: bytes que faltam.
    Length(usize),
    ChunkSize,
    /// Bytes que faltam do *chunk*.
    ChunkData(usize),
    /// Bytes já lidos do CRLF que fecha o *chunk*.
    ChunkEnd(usize),
    Trailer(usize),
    UntilClose,
    Done,
    Failed(Error),
}

/// Uma linha em montagem, com CRLF obrigatório.
struct Line {
    buf: [u8; MAX_LINE],
    len: usize,
}

/// Acrescenta `b` a `buf`. `Ok(true)` quando `b` fecha a linha; CR ou LF
/// soltos e falta de espaço são erro.
fn push_line(buf: &mut [u8], len: &mut usize, b: u8) -> Result<bool, bool> {
    let after_cr = *len > 0 && buf[*len - 1] == b'\r';
    if after_cr != (b == b'\n') {
        return Err(false);
    }
    *buf.get_mut(*len).ok_or(true)? = b;
    *len += 1;
    Ok(b == b'\n')
}

/// Resposta em leitura. A cabeça fica em `head` e o corpo, já sem o
/// enquadramento, em `body`; o tamanho dos dois buffers é o limite. Os
/// buffers podem ser emprestados (`&mut [u8]`) ou próprios (arrays), para
/// quem guarda a resposta entre uma leitura e outra.
pub struct Response<H, B> {
    head: H,
    head_len: usize,
    /// Começo da linha em montagem dentro de `head`.
    line_start: usize,
    body: B,
    body_len: usize,
    line: Line,
    state: State,
    status: Option<u16>,
    interim: usize,
}

impl<H, B> Response<H, B>
where
    H: AsRef<[u8]> + AsMut<[u8]>,
    B: AsRef<[u8]> + AsMut<[u8]>,
{
    /// Começa uma resposta.
    pub fn new(head: H, body: B) -> Self {
        Self {
            head,
            head_len: 0,
            line_start: 0,
            body,
            body_len: 0,
            line: Line {
                buf: [0; MAX_LINE],
                len: 0,
            },
            state: State::Head,
            status: None,
            interim: 0,
        }
    }

    /// Volta ao começo, para a resposta seguinte na mesma conexão.
    pub fn reset(&mut self) {
        self.head_len = 0;
        self.line_start = 0;
        self.body_len = 0;
        self.line.len = 0;
        self.state = State::Head;
        self.status = None;
        self.interim = 0;
    }

    /// Entrega bytes recebidos. Devolve `true` quando a resposta terminou.
    /// Quem chama entrega também o que sobrar do último pacote lido, para a
    /// sobra ser notada.
    ///
    /// # Errors
    ///
    /// O motivo da recusa. Depois do primeiro erro, todas as chamadas o
    /// repetem.
    pub fn push(&mut self, mut data: &[u8]) -> Result<bool, Error> {
        if let State::Failed(e) = self.state {
            return Err(e);
        }
        while !data.is_empty() {
            match self.step(data) {
                Ok(used) => data = &data[used..],
                Err(e) => return Err(self.fail(e)),
            }
        }
        Ok(matches!(self.state, State::Done))
    }

    /// Avisa que a conexão fechou de forma limpa (`close_notify`). Em queda
    /// ou erro do TLS, descarte a resposta em vez de chamar: corpo sem
    /// tamanho declarado só termina aqui.
    ///
    /// # Errors
    ///
    /// [`Error::Truncated`] se a resposta não tinha terminado.
    pub fn eof(&mut self) -> Result<(), Error> {
        match self.state {
            State::Done | State::UntilClose => {
                self.state = State::Done;
                Ok(())
            }
            State::Failed(e) => Err(e),
            _ => Err(self.fail(Error::Truncated)),
        }
    }

    /// Código de estado da resposta final, depois de lida a cabeça.
    #[must_use]
    pub fn status(&self) -> Option<u16> {
        self.status
    }

    /// Valor do primeiro campo `name`, sem diferenciar caixa, depois de lida
    /// a cabeça. `Content-Type` e `Location` nunca se repetem.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&[u8]> {
        self.status?;
        fields(&self.head.as_ref()[..self.head_len])
            .flatten()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.as_bytes()))
            .map(|(_, v)| v)
    }

    /// O corpo inteiro. Vazio enquanto a resposta não terminou.
    #[must_use]
    pub fn body(&self) -> &[u8] {
        match self.state {
            State::Done => &self.body.as_ref()[..self.body_len],
            _ => &[],
        }
    }

    fn fail(&mut self, e: Error) -> Error {
        self.state = State::Failed(e);
        e
    }

    /// Consome o começo de `data` (não vazio) e devolve quanto usou.
    fn step(&mut self, data: &[u8]) -> Result<usize, Error> {
        match self.state {
            State::Head => self.head_byte(data[0]).map(|()| 1),
            State::Length(left) => {
                let n = left.min(data.len());
                self.append(&data[..n])?;
                self.state = if left == n {
                    State::Done
                } else {
                    State::Length(left - n)
                };
                Ok(n)
            }
            State::ChunkData(left) => {
                let n = left.min(data.len());
                self.append(&data[..n])?;
                self.state = if left == n {
                    State::ChunkEnd(0)
                } else {
                    State::ChunkData(left - n)
                };
                Ok(n)
            }
            State::ChunkEnd(seen) => {
                if data[0] != b"\r\n"[seen] {
                    return Err(Error::Chunk);
                }
                self.state = if seen == 0 {
                    State::ChunkEnd(1)
                } else {
                    State::ChunkSize
                };
                Ok(1)
            }
            State::ChunkSize => {
                if self.line_byte(data[0])? {
                    let size = chunk_size(&self.line.buf[..self.line.len - 2])?;
                    self.line.len = 0;
                    self.state = match size {
                        0 => State::Trailer(0),
                        n if n > self.body.as_ref().len() - self.body_len => {
                            return Err(Error::BodyTooLarge);
                        }
                        n => State::ChunkData(n),
                    };
                }
                Ok(1)
            }
            State::Trailer(count) => {
                if self.line_byte(data[0])? {
                    let line = &self.line.buf[..self.line.len - 2];
                    self.state = if line.is_empty() {
                        State::Done
                    } else if count < MAX_TRAILERS && field(line).is_some() {
                        State::Trailer(count + 1)
                    } else {
                        return Err(Error::Chunk);
                    };
                    self.line.len = 0;
                }
                Ok(1)
            }
            State::UntilClose => {
                self.append(data)?;
                Ok(data.len())
            }
            State::Done => Err(Error::Trailing),
            State::Failed(e) => Err(e),
        }
    }

    fn line_byte(&mut self, b: u8) -> Result<bool, Error> {
        push_line(&mut self.line.buf, &mut self.line.len, b).map_err(|_| Error::Chunk)
    }

    fn append(&mut self, data: &[u8]) -> Result<(), Error> {
        let end = self.body_len.saturating_add(data.len());
        let dst = self.body.as_mut().get_mut(self.body_len..end);
        dst.ok_or(Error::BodyTooLarge)?.copy_from_slice(data);
        self.body_len = end;
        Ok(())
    }

    fn head_byte(&mut self, b: u8) -> Result<(), Error> {
        let done = push_line(self.head.as_mut(), &mut self.head_len, b).map_err(|full| {
            if full {
                Error::HeadTooLarge
            } else {
                Error::Header
            }
        })?;
        if done {
            let empty = self.head_len - self.line_start == 2;
            self.line_start = self.head_len;
            if empty {
                self.end_of_head()?;
            }
        }
        Ok(())
    }

    fn end_of_head(&mut self) -> Result<(), Error> {
        let head = &self.head.as_ref()[..self.head_len];
        let (minor, status) = status_line(head)?;
        // Campos que decidem o enquadramento ou o destino: um de cada.
        let mut length = None;
        let mut transfer = None;
        let mut encoding = None;
        let mut content_type = None;
        let mut location = None;
        for (i, f) in fields(head).enumerate() {
            if i >= MAX_HEADERS {
                return Err(Error::HeadTooLarge);
            }
            let (name, value) = f.ok_or(Error::Header)?;
            let slot = [
                ("content-length", &mut length),
                ("transfer-encoding", &mut transfer),
                ("content-encoding", &mut encoding),
                ("content-type", &mut content_type),
                ("location", &mut location),
            ]
            .into_iter()
            .find(|(n, _)| name.eq_ignore_ascii_case(n.as_bytes()));
            if let Some((_, slot)) = slot
                && slot.replace(value).is_some()
            {
                return Err(Error::Header);
            }
        }
        if status < 200 {
            self.interim += 1;
            if status == 101 || self.interim > MAX_INTERIM {
                return Err(Error::StatusLine);
            }
            self.head_len = 0;
            self.line_start = 0;
            return Ok(());
        }
        self.state = if status == 204 || status == 304 {
            State::Done
        } else if encoding.is_some_and(|v| !v.eq_ignore_ascii_case(b"identity")) {
            return Err(Error::Encoding);
        } else if let Some(t) = transfer {
            if length.is_some() || minor == 0 || !t.eq_ignore_ascii_case(b"chunked") {
                return Err(Error::Framing);
            }
            State::ChunkSize
        } else if let Some(v) = length {
            match decimal(v).ok_or(Error::Length)? {
                0 => State::Done,
                n if n > self.body.as_ref().len() => return Err(Error::BodyTooLarge),
                n => State::Length(n),
            }
        } else {
            State::UntilClose
        };
        self.status = Some(status);
        Ok(())
    }
}

/// Versão menor e código da linha de estado.
fn status_line(head: &[u8]) -> Result<(u8, u16), Error> {
    let line = lines(head).next().ok_or(Error::StatusLine)?;
    let parse = || {
        let rest = line.strip_prefix(b"HTTP/1.")?;
        let [
            minor @ (b'0' | b'1'),
            b' ',
            a @ b'1'..=b'5',
            b,
            c,
            reason @ ..,
        ] = rest
        else {
            return None;
        };
        let code = decimal(&[*a, *b, *c])?;
        let reason_ok = match reason {
            [] => true,
            [b' ', text @ ..] => text.iter().all(|&b| is_text(b)),
            _ => false,
        };
        reason_ok.then_some((*minor - b'0', u16::try_from(code).ok()?))
    };
    parse().ok_or(Error::StatusLine)
}

/// Linhas da cabeça, sem o CRLF e sem a linha vazia final.
fn lines(head: &[u8]) -> impl Iterator<Item = &[u8]> {
    head.split_inclusive(|&b| b == b'\n')
        .map(|l| l.strip_suffix(b"\r\n").unwrap_or(l))
        .take_while(|l| !l.is_empty())
}

/// Os campos da cabeça; `None` para linha fora da gramática.
fn fields(head: &[u8]) -> impl Iterator<Item = Option<(&[u8], &[u8])>> {
    lines(head).skip(1).map(field)
}

fn field(line: &[u8]) -> Option<(&[u8], &[u8])> {
    let colon = line.iter().position(|&b| b == b':')?;
    let (name, value) = (&line[..colon], &line[colon + 1..]);
    let token = |&b: &u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    let ok = !name.is_empty() && name.iter().all(token) && value.iter().all(|&b| is_text(b));
    ok.then(|| (name, value.trim_ascii()))
}

/// Byte permitido em valor de cabeçalho e no texto da linha de estado.
fn is_text(b: u8) -> bool {
    b == b'\t' || (b >= b' ' && b != 0x7f)
}

/// Número decimal sem sinal nem espaço.
fn decimal(v: &[u8]) -> Option<usize> {
    if v.is_empty() {
        return None;
    }
    v.iter().try_fold(0usize, |n, &b| {
        let d = char::from(b).to_digit(10)?;
        n.checked_mul(10)?.checked_add(usize::try_from(d).ok()?)
    })
}

/// Tamanho de um *chunk*: até 16 dígitos hexadecimais, com extensão
/// opcional depois de `;`, que é ignorada.
fn chunk_size(line: &[u8]) -> Result<usize, Error> {
    let digits = line.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    let rest = &line[digits..];
    // A RFC 9112 manda aceitar espaço antes do `;`.
    let ext = rest.iter().position(|&b| b != b' ' && b != b'\t');
    let rest_ok = rest.is_empty()
        || (ext.is_some_and(|i| rest[i] == b';') && rest.iter().all(|&b| is_text(b)));
    if digits == 0 || digits > 16 || !rest_ok {
        return Err(Error::Chunk);
    }
    let size = line[..digits].iter().try_fold(0u64, |n, &b| {
        Some(n * 16 + u64::from(char::from(b).to_digit(16)?))
    });
    usize::try_from(size.ok_or(Error::Chunk)?).map_err(|_| Error::BodyTooLarge)
}
