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

/// Enumeração `StatusError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusError(pub u8);

impl StatusError {
    /// Variante `Unavailable`.
    pub const Unavailable: StatusError = StatusError(0);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<StatusError> {
        match v {
            0 => Some(StatusError(v)),
            _ => None,
        }
    }
}

/// Struct `SystemStatus`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemStatus {
    /// Campo `cpu_percent`.
    pub cpu_percent: u8,
    /// Campo `memory_used`.
    pub memory_used: u64,
    /// Campo `memory_total`.
    pub memory_total: u64,
    /// Campo `disk_free`.
    pub disk_free: u64,
    /// Campo `disk_total`.
    pub disk_total: u64,
    /// Campo `network_up`.
    pub network_up: bool,
    /// Campo `dma_isolated`.
    pub dma_isolated: bool,
    /// Campo `dma_faults`.
    pub dma_faults: u32,
    /// Campo `dns_in_clear`.
    pub dns_in_clear: bool,
    /// Campo `restarted_services`.
    pub restarted_services: u32,
}

fn enc_system_status(w: &mut Writer<'_>, v: &SystemStatus, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u8(v.cpu_percent)?;
    w.seek(base + 8);
    w.u64(v.memory_used)?;
    w.seek(base + 16);
    w.u64(v.memory_total)?;
    w.seek(base + 24);
    w.u64(v.disk_free)?;
    w.seek(base + 32);
    w.u64(v.disk_total)?;
    w.seek(base + 40);
    w.bool(v.network_up)?;
    w.seek(base + 41);
    w.bool(v.dma_isolated)?;
    w.seek(base + 44);
    w.u32(v.dma_faults)?;
    w.seek(base + 48);
    w.bool(v.dns_in_clear)?;
    w.seek(base + 52);
    w.u32(v.restarted_services)?;
    Ok(())
}

/// Identificador da interface `Status` (ADR 0033, seção 2).
pub const ID_STATUS: u32 = 0x1FF40F4B;

/// Interface `Status`: implemente para servir.
pub trait Status {
    /// Método `get` (ordinal 0).
    fn get(&mut self, ctx: &Contexto) -> Result<SystemStatus, StatusError>;
}

fn resp_ok_status_0(saida: &mut [u8], v: &SystemStatus) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 56)?;
    {
        let w = &mut escritor;
        enc_system_status(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_status_0(saida: &mut [u8], v: &StatusError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Status`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_status<S: Status>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_STATUS {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.get(&ctx) {
                Ok(x) => match resp_ok_status_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_status_0(saida, &x) {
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
pub fn despacha_status_palavras<S: Status>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_STATUS {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
