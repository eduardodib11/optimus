//! Os argumentos de um passo, lidos do corpo que a ferramenta vai receber
//! (ADR 0033) com os tipos do catálogo. É o mesmo leitor do código gerado: o
//! que o `policyd` mostra é o que o serviço decodifica.

use catalogo::{Ferramenta, Papel, Tipo};
use oidl_rt::{Error, Reader};
use opl::{Arg, Labels, Number, Value};

/// Parâmetros que o plano preenche, no máximo.
pub const MAX_PARAMS: usize = 8;
/// Bytes do parâmetro `auth`, o primeiro do corpo em R2 e R3.
const AUTH: usize = 8;

/// BLAKE3 do corpo de um pedido R2 ou R3 com `auth` zerado: o que o serviço da
/// ferramenta refaz do corpo que recebeu e entrega em `Redeem@1`. `None` se
/// nem `auth` cabe no corpo.
#[must_use]
pub fn args_hash(body: &[u8]) -> Option<[u8; 32]> {
    let rest = body.get(AUTH..)?;
    let mut h = optcrypt::blake3::Hasher::new();
    h.update(&[0; AUTH]);
    h.update(rest);
    Some(h.finalize())
}

/// O hash que vai para o registro: o do resgate se o corpo começa por `auth`;
/// senão, o do corpo inteiro.
pub fn record_hash(tool: Option<&Ferramenta>, body: &[u8]) -> [u8; 32] {
    let auth = tool
        .and_then(|t| t.params.first())
        .is_some_and(|p| p.papel == Papel::Auth);
    let hash = if auth { args_hash(body) } else { None };
    hash.unwrap_or_else(|| optcrypt::blake3::hash(body))
}

/// Os argumentos conferidos.
pub struct Args<'a> {
    items: [Arg<'a>; MAX_PARAMS],
    len: usize,
    /// O que vale para todo argumento: o contexto e a origem que o próprio
    /// pedido manda gravar.
    pub context: Labels,
    /// União das etiquetas dos argumentos e do contexto.
    pub taint: Labels,
}

impl<'a> Args<'a> {
    /// Os que o plano preenche, na ordem do contrato.
    pub fn plan(&self) -> &[Arg<'a>] {
        &self.items[..self.len]
    }

    /// O argumento `name`.
    pub fn get(&self, name: &str) -> Option<&Arg<'a>> {
        self.plan().iter().find(|a| a.name == name)
    }
}

/// Alinhamento e tamanho na cabeça; `None` no que não vai em parâmetro.
const fn measure(t: &Tipo) -> Option<(usize, usize)> {
    Some(match t {
        Tipo::Bool | Tipo::U8 | Tipo::I8 => (1, 1),
        Tipo::U16 | Tipo::I16 => (2, 2),
        Tipo::U32 | Tipo::I32 => (4, 4),
        Tipo::U64 | Tipo::I64 | Tipo::Data => (8, 8),
        Tipo::Texto(_) => (4, 8),
        Tipo::Enum { bytes, .. } | Tipo::Bits { bytes, .. } => (*bytes as usize, *bytes as usize),
        Tipo::Vazio | Tipo::Lista(..) | Tipo::Registro(_) => return None,
    })
}

/// Bytes da cabeça dos parâmetros.
fn head(tool: &Ferramenta) -> Option<usize> {
    tool.params.iter().try_fold(0usize, |at, p| {
        let (align, size) = measure(&p.tipo)?;
        Some(at.next_multiple_of(align) + size)
    })
}

/// O maior corpo de pedido de `tool`.
#[cfg(test)]
pub fn max_body(tool: &Ferramenta) -> usize {
    let tail = tool.params.iter().map(|p| match p.tipo {
        Tipo::Texto(n) => usize::try_from(n).unwrap().next_multiple_of(8),
        _ => 0,
    });
    head(tool).unwrap().next_multiple_of(8) + tail.sum::<usize>()
}

/// Um inteiro sem sinal de `bytes` bytes.
fn unsigned(r: &mut Reader<'_>, bytes: u8) -> Result<u64, Error> {
    match bytes {
        1 => r.u8().map(u64::from),
        2 => r.u16().map(u64::from),
        4 => r.u32().map(u64::from),
        _ => Err(Error::BadMessage),
    }
}

fn number(v: i64) -> Value<'static> {
    Value::Number(Number {
        mantissa: v,
        scale: 0,
    })
}

fn value<'a>(r: &mut Reader<'a>, t: &Tipo) -> Result<Value<'a>, Error> {
    Ok(match t {
        Tipo::Bool => Value::Bool(r.bool()?),
        Tipo::U8 => number(r.u8()?.into()),
        Tipo::U16 => number(r.u16()?.into()),
        Tipo::U32 => number(r.u32()?.into()),
        // Acima de `i64` a regra não tem como comparar: "talvez".
        Tipo::U64 => i64::try_from(r.u64()?).map_or(Value::Other, number),
        Tipo::I8 => number(r.u8()?.cast_signed().into()),
        Tipo::I16 => number(r.u16()?.cast_signed().into()),
        Tipo::I32 => number(r.u32()?.cast_signed().into()),
        Tipo::I64 => number(r.i64()?),
        // Nanossegundos no fio, segundos na OPL.
        Tipo::Data => number(r.i64()?.div_euclid(1_000_000_000)),
        Tipo::Texto(max) => {
            Value::Text(r.string(usize::try_from(*max).map_err(|_| Error::BadMessage)?)?)
        }
        Tipo::Enum {
            bytes,
            aberta,
            valores,
        } => {
            let v = unsigned(r, *bytes)?;
            if !aberta && valores.iter().all(|x| x.1 != v) {
                return Err(Error::BadMessage);
            }
            Value::Other
        }
        Tipo::Bits { .. } | Tipo::Vazio | Tipo::Lista(..) | Tipo::Registro(_) => {
            return Err(Error::BadMessage);
        }
    })
}

/// A etiqueta de um dado; a que falta (zero) vale `EXTERNAL`.
fn label(bits: u8) -> Option<Labels> {
    match bits {
        0 => Some(Labels::EXTERNAL),
        _ => Labels::from_bits(bits),
    }
}

/// Lê o corpo `body` de `tool`. `labels` tem um byte por parâmetro do plano.
/// `None` em qualquer desvio do formato.
pub fn decode<'a>(
    tool: &'static Ferramenta,
    body: &'a [u8],
    labels: &[u8],
    context: Labels,
) -> Option<Args<'a>> {
    let mut r = Reader::new(body, head(tool)?).ok()?;
    let mut labels = labels.iter();
    let none = Arg {
        name: "",
        value: Value::Other,
        labels: Labels::NONE,
    };
    let mut args = Args {
        items: [none; MAX_PARAMS],
        len: 0,
        context,
        taint: context,
    };
    for p in tool.params {
        match (p.papel, &p.tipo) {
            // O hash é o do corpo com `auth` em zero.
            (Papel::Auth, _) => {
                if r.u64().ok()? != 0 {
                    return None;
                }
            }
            // Num R2 o `ai-exec` já diz aqui de onde vem o dado que grava.
            (Papel::Rotulos, Tipo::Bits { bytes, .. }) => {
                let bits = u8::try_from(unsigned(&mut r, *bytes).ok()?).ok()?;
                let label = label(bits)?;
                args.context = args.context.union(label);
                args.taint = args.taint.union(label);
            }
            (Papel::Rotulos, _) => return None,
            (Papel::Plano, tipo) => {
                let label = label(*labels.next()?)?;
                args.taint = args.taint.union(label);
                *args.items.get_mut(args.len)? = Arg {
                    name: p.nome,
                    value: value(&mut r, tipo).ok()?,
                    labels: label,
                };
                args.len += 1;
            }
        }
    }
    r.finish().ok()?;
    labels.next().is_none().then_some(args)
}
