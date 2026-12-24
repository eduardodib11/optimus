// Gerado pelo oidlc a partir do arquivo .oidl. Não edite à mão.
//
// Layout e formato de fio: ADR 0033. Usa só `oidl_rt` e `core`.

#![allow(
    unused_parens,
    unused_variables,
    dead_code,
    clippy::double_parens,
    clippy::unreadable_literal,
    clippy::many_single_char_names,
    clippy::doc_markdown,
    clippy::unnecessary_wraps,
    clippy::too_many_arguments,
    clippy::trivially_copy_pass_by_ref,
    clippy::manual_let_else,
    clippy::elidable_lifetime_names,
    clippy::needless_lifetimes,
    clippy::explicit_auto_deref,
    clippy::needless_pass_by_value,
    clippy::match_single_binding,
    clippy::manual_range_patterns,
    clippy::identity_op,
    non_upper_case_globals,
    unused_assignments,
    reason = "código gerado: estilo e campos que um serviço pode não usar"
)]

use oidl_rt::{Error, Reader, Writer};

/// Contexto de uma chamada: o badge do remetente (ADR 0027).
pub struct Contexto {
    /// Badge do endpoint que chamou.
    pub badge: u64,
}

/// Mensagem recebida.
pub struct Entrada<'a> {
    /// Rótulo de 64 bits (ADR 0033, seção 2).
    pub rotulo: u64,
    /// Badge do remetente.
    pub badge: u64,
    /// Corpo recebido.
    pub corpo: &'a [u8],
    /// Capabilities recebidas, na ordem dos `handle` dos parâmetros.
    pub caps: &'a [u64],
}

/// Resposta a ser enviada: rótulo, bytes do corpo e capabilities.
pub struct Despacho {
    /// Rótulo da resposta.
    pub rotulo: u64,
    /// Bytes escritos no buffer de saída.
    pub corpo: usize,
    /// Capabilities escritas em `caps_out`.
    pub caps: usize,
}

const fn rotulo_resposta(tipo: u8, codigo: u16) -> u64 {
    ((tipo as u64 & 0b11) << 62) | codigo as u64
}

/// Erro de protocolo (ADR 0033, seção 2): 1 UnknownInterface, 2 UnknownMethod,
/// 3 VersionTooOld, 4 BadMessage, 5 TooLarge.
fn protocolo(codigo: u16) -> Option<Despacho> {
    Some(Despacho {
        rotulo: rotulo_resposta(2, codigo),
        corpo: 0,
        caps: 0,
    })
}

/// Enumeração `RegionKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionKind(pub u8);

impl RegionKind {
    /// Variante `Heap`.
    pub const Heap: RegionKind = RegionKind(0);
    /// Variante `Stack`.
    pub const Stack: RegionKind = RegionKind(1);
    /// Variante `Anon`.
    pub const Anon: RegionKind = RegionKind(2);
    /// Variante `Cache`.
    pub const Cache: RegionKind = RegionKind(3);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<RegionKind> {
        match v {
            0 | 1 | 2 | 3 => Some(RegionKind(v)),
            _ => None,
        }
    }
}

/// Enumeração `MemError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemError(pub u8);

impl MemError {
    /// Variante `AccessDenied`.
    pub const AccessDenied: MemError = MemError(0);
    /// Variante `InvalidArgument`.
    pub const InvalidArgument: MemError = MemError(1);
    /// Variante `TooMany`.
    pub const TooMany: MemError = MemError(2);
    /// Variante `Busy`.
    pub const Busy: MemError = MemError(3);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<MemError> {
        match v {
            0 | 1 | 2 | 3 => Some(MemError(v)),
            _ => None,
        }
    }
}

/// Identificador da interface `Mem` (ADR 0033, seção 2).
pub const ID_MEM: u32 = 0xAA50A921;

/// Interface `Mem`: implemente para servir.
pub trait Mem {
    /// Método `manage` (ordinal 0).
    fn manage(
        &mut self,
        ctx: &Contexto,
        object: u64,
        base: u64,
        len: u64,
        kind: RegionKind,
        max_compressed: u64,
    ) -> Result<u32, MemError>;
    /// Método `unmanage` (ordinal 1).
    fn unmanage(&mut self, ctx: &Contexto, id: u32) -> Result<(), MemError>;
}

fn pedido_mem_0<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u64, u64, u64, RegionKind, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u64()?,
        r.u64()?,
        RegionKind::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        r.u64()?,
    ))
}

fn resp_ok_mem_0(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_mem_0(saida: &mut [u8], v: &MemError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_mem_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_mem_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_mem_1(saida: &mut [u8], v: &MemError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Mem`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_mem<S: Mem>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_MEM {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if e.corpo.len() as u64 > 32 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 32) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_object, p_base, p_len, p_kind, p_max_compressed) =
                match pedido_mem_0(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.manage(&ctx, p_object, p_base, p_len, p_kind, p_max_compressed) {
                Ok(x) => match resp_ok_mem_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_mem_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        1 => {
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_id,) = match pedido_mem_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.unmanage(&ctx, p_id) {
                Ok(()) => match resp_ok_mem_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_mem_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        _ => protocolo(2),
    }
}

/// Despacho pelo caminho de registradores (T-345 parte 3): atende os
/// métodos que cabem em seis palavras. Os outros devolvem `None` e vão pelo
/// despacho de bytes.
pub fn despacha_mem_palavras<S: Mem>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_MEM {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
