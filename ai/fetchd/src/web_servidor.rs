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

/// Enumeração `WebError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebError(pub u8);

impl WebError {
    /// Variante `BadUrl`.
    pub const BadUrl: WebError = WebError(0);
    /// Variante `Denied`.
    pub const Denied: WebError = WebError(1);
    /// Variante `Resolve`.
    pub const Resolve: WebError = WebError(2);
    /// Variante `Connect`.
    pub const Connect: WebError = WebError(3);
    /// Variante `Tls`.
    pub const Tls: WebError = WebError(4);
    /// Variante `Status`.
    pub const Status: WebError = WebError(5);
    /// Variante `TooLarge`.
    pub const TooLarge: WebError = WebError(6);
    /// Variante `BadType`.
    pub const BadType: WebError = WebError(7);
    /// Variante `Timeout`.
    pub const Timeout: WebError = WebError(8);
    /// Variante `Storage`.
    pub const Storage: WebError = WebError(9);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<WebError> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 => Some(WebError(v)),
            _ => None,
        }
    }
}

/// Struct `WebResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebResult<'a> {
    /// Campo `file`.
    pub file: &'a str,
    /// Campo `redirect`.
    pub redirect: &'a str,
}

fn enc_web_result<'a>(w: &mut Writer<'_>, v: &WebResult<'a>, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.string(v.file, 255)?;
    w.seek(base + 8);
    w.string(v.redirect, 2048)?;
    Ok(())
}

/// Identificador da interface `Web` (ADR 0033, seção 2).
pub const ID_WEB: u32 = 0xA18B5F5C;

/// Interface `Web`: implemente para servir.
pub trait Web {
    /// Método `fetch` (ordinal 0).
    fn fetch(&mut self, ctx: &Contexto, auth: u64, url: &str) -> Result<WebResult<'_>, WebError>;
}

fn pedido_web_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, &'a str), Error> {
    let _ = caps;
    Ok((r.u64()?, r.string(2048)?))
}

fn resp_ok_web_0(saida: &mut [u8], v: &WebResult<'_>) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_web_result(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_web_0(saida: &mut [u8], v: &WebError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Web`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_web<S: Web>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_WEB {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if e.corpo.len() as u64 > 2064 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_auth, p_url) = match pedido_web_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.fetch(&ctx, p_auth, p_url) {
                Ok(x) => match resp_ok_web_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_web_0(saida, &x) {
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
pub fn despacha_web_palavras<S: Web>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_WEB {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
