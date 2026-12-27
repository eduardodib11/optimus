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

/// Enumeração `Verdict`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict(pub u8);

impl Verdict {
    /// Variante `Free`.
    pub const Free: Verdict = Verdict(0);
    /// Variante `Asked`.
    pub const Asked: Verdict = Verdict(1);
    /// Variante `Granted`.
    pub const Granted: Verdict = Verdict(2);
    /// Variante `Denied`.
    pub const Denied: Verdict = Verdict(3);
    /// Variante `Misused`.
    pub const Misused: Verdict = Verdict(4);
    /// Variante `Done`.
    pub const Done: Verdict = Verdict(5);
    /// Variante `Failed`.
    pub const Failed: Verdict = Verdict(6);
    /// Variante `Unknown`.
    pub const Unknown: Verdict = Verdict(7);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Verdict> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 => Some(Verdict(v)),
            _ => None,
        }
    }
}

/// Enumeração `AuditError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditError(pub u8);

impl AuditError {
    /// Variante `Unavailable`.
    pub const Unavailable: AuditError = AuditError(0);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<AuditError> {
        match v {
            0 => Some(AuditError(v)),
            _ => None,
        }
    }
}

/// Identificador da interface `Audit` (ADR 0033, seção 2).
pub const ID_AUDIT: u32 = 0x55FE8EC1;

/// Interface `Audit`: implemente para servir.
pub trait Audit {
    /// Método `append` (ordinal 0).
    fn append(
        &mut self,
        ctx: &Contexto,
        at: u64,
        caller: u64,
        request: u64,
        tool: &str,
        verdict: Verdict,
        reason: u8,
        labels: u8,
        hash: &[u8],
        summary: &str,
    ) -> Result<u64, AuditError>;
}

fn pedido_audit_0<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u64, u64, u64, &'a str, Verdict, u8, u8, &'a [u8], &'a str), Error> {
    let _ = caps;
    Ok((
        r.u64()?,
        r.u64()?,
        r.u64()?,
        r.string(63)?,
        Verdict::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        r.u8()?,
        r.u8()?,
        r.bytes(32)?,
        r.string(640)?,
    ))
}

fn resp_ok_audit_0(saida: &mut [u8], v: &u64) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 8)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u64((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_audit_0(saida: &mut [u8], v: &AuditError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Audit`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_audit<S: Audit>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_AUDIT {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 1 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 792 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 56) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (
                p_at,
                p_caller,
                p_request,
                p_tool,
                p_verdict,
                p_reason,
                p_labels,
                p_hash,
                p_summary,
            ) = match pedido_audit_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.append(
                &ctx, p_at, p_caller, p_request, p_tool, p_verdict, p_reason, p_labels, p_hash,
                p_summary,
            ) {
                Ok(x) => match resp_ok_audit_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_audit_0(saida, &x) {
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
pub fn despacha_audit_palavras<S: Audit>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_AUDIT {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
