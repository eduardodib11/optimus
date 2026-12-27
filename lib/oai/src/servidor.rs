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

/// Enumeração `AiError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiError(pub u8);

impl AiError {
    /// Variante `Unavailable`.
    pub const Unavailable: AiError = AiError(0);
    /// Variante `NoSession`.
    pub const NoSession: AiError = AiError(1);
    /// Variante `Busy`.
    pub const Busy: AiError = AiError(2);
    /// Variante `Limit`.
    pub const Limit: AiError = AiError(3);
    /// Variante `ContextFull`.
    pub const ContextFull: AiError = AiError(4);
    /// Variante `BadGrammar`.
    pub const BadGrammar: AiError = AiError(5);
    /// Variante `BadRequest`.
    pub const BadRequest: AiError = AiError(6);
    /// Variante `Denied`.
    pub const Denied: AiError = AiError(7);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<AiError> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 => Some(AiError(v)),
            _ => None,
        }
    }
}

/// Enumeração `Papel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Papel(pub u8);

impl Papel {
    /// Variante `Sistema`.
    pub const Sistema: Papel = Papel(0);
    /// Variante `Usuario`.
    pub const Usuario: Papel = Papel(1);
    /// Variante `Assistente`.
    pub const Assistente: Papel = Papel(2);
    /// Variante `Dado`.
    pub const Dado: Papel = Papel(3);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Papel> {
        match v {
            0 | 1 | 2 | 3 => Some(Papel(v)),
            _ => None,
        }
    }
}

/// Struct `ModelInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    /// Campo `gguf`.
    pub gguf: u64,
    /// Campo `objeto`.
    pub objeto: u64,
}

fn enc_model_info(w: &mut Writer<'_>, v: &ModelInfo, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u64(v.gguf)?;
    w.seek(base + 8);
    w.u64(v.objeto)?;
    Ok(())
}

/// Enumeração `Rota`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rota(pub u8);

impl Rota {
    /// Variante `Conversa`.
    pub const Conversa: Rota = Rota(0);
    /// Variante `Planejar`.
    pub const Planejar: Rota = Rota(1);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Rota> {
        match v {
            0 | 1 => Some(Rota(v)),
            _ => None,
        }
    }
}

/// Enumeração `Esquema`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Esquema(pub u8);

impl Esquema {
    /// Variante `Resumo`.
    pub const Resumo: Esquema = Esquema(0);
    /// Variante `Fatos`.
    pub const Fatos: Esquema = Esquema(1);
    /// Variante `Pessoas`.
    pub const Pessoas: Esquema = Esquema(2);
    /// Variante `Datas`.
    pub const Datas: Esquema = Esquema(3);
    /// Variante `Tabela`.
    pub const Tabela: Esquema = Esquema(4);
    /// Variante `Resposta`.
    pub const Resposta: Esquema = Esquema(5);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Esquema> {
        match v {
            0 | 1 | 2 | 3 | 4 | 5 => Some(Esquema(v)),
            _ => None,
        }
    }
}

/// Struct `Achados`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Achados {
    /// Campo `itens`.
    pub itens: u32,
    /// Campo `externos`.
    pub externos: u32,
    /// Campo `bytes`.
    pub bytes: u32,
}

fn enc_achados(w: &mut Writer<'_>, v: &Achados, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u32(v.itens)?;
    w.seek(base + 4);
    w.u32(v.externos)?;
    w.seek(base + 8);
    w.u32(v.bytes)?;
    Ok(())
}

/// Identificador da interface `Infer` (ADR 0033, seção 2).
pub const ID_INFER: u32 = 0x282966BE;

/// Interface `Infer`: implemente para servir.
pub trait Infer {
    /// Método `abrir` (ordinal 0).
    fn abrir(&mut self, ctx: &Contexto, modelo: &str, contexto: u32) -> Result<u32, AiError>;
    /// Método `anexar` (ordinal 1).
    fn anexar(&mut self, ctx: &Contexto, sessao: u32, anel: u64, sinal: u64)
    -> Result<(), AiError>;
    /// Método `acrescentar` (ordinal 2).
    fn acrescentar(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError>;
    /// Método `gramatica` (ordinal 3).
    fn gramatica(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        texto: u64,
        len: u32,
    ) -> Result<(), AiError>;
    /// Método `gerar` (ordinal 4).
    fn gerar(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError>;
    /// Método `cancelar` (ordinal 5).
    fn cancelar(&mut self, ctx: &Contexto, sessao: u32) -> Result<(), AiError>;
    /// Método `fechar` (ordinal 6).
    fn fechar(&mut self, ctx: &Contexto, sessao: u32) -> Result<(), AiError>;
}

fn pedido_infer_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u32), Error> {
    let _ = caps;
    Ok((r.string(64)?, r.u32()?))
}

fn resp_ok_infer_0(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_infer_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_infer_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, u64, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.u32()?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
    ))
}

fn resp_ok_infer_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_infer_1(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_infer_2<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u32, Papel, bool, &'a str), Error> {
    let _ = caps;
    Ok((
        r.u32()?,
        Papel::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        r.bool()?,
        r.string(3968)?,
    ))
}

fn resp_ok_infer_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_infer_2(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_infer_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.u32()?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_infer_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_infer_3(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_infer_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, u32, u16, u64), Error> {
    let _ = caps;
    Ok((r.u32()?, r.u32()?, r.u16()?, r.u64()?))
}

fn resp_ok_infer_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_infer_4(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_infer_5<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_infer_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_infer_5(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_infer_6<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_infer_6(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_infer_6(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Infer`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_infer<S: Infer>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_INFER {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 80 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_modelo, p_contexto) = match pedido_infer_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.abrir(&ctx, p_modelo, p_contexto) {
                Ok(x) => match resp_ok_infer_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_sessao, p_anel, p_sinal) = match pedido_infer_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.anexar(&ctx, p_sessao, p_anel, p_sinal) {
                Ok(()) => match resp_ok_infer_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 3984 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_sessao, p_papel, p_fim, p_texto) = match pedido_infer_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.acrescentar(&ctx, p_sessao, p_papel, p_fim, p_texto) {
                Ok(()) => match resp_ok_infer_2(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        3 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_sessao, p_texto, p_len) = match pedido_infer_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.gramatica(&ctx, p_sessao, p_texto, p_len) {
                Ok(()) => match resp_ok_infer_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        4 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 24 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 24) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_sessao, p_limite, p_temperatura, p_semente) =
                match pedido_infer_4(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.gerar(&ctx, p_sessao, p_limite, p_temperatura, p_semente) {
                Ok(()) => match resp_ok_infer_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_4(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        5 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_sessao,) = match pedido_infer_5(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.cancelar(&ctx, p_sessao) {
                Ok(()) => match resp_ok_infer_5(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_5(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        6 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_sessao,) = match pedido_infer_6(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.fechar(&ctx, p_sessao) {
                Ok(()) => match resp_ok_infer_6(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_infer_6(saida, &x) {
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
pub fn despacha_infer_palavras<S: Infer>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_INFER {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Model` (ADR 0033, seção 2).
pub const ID_MODEL: u32 = 0x9CF5575B;

/// Interface `Model`: implemente para servir.
pub trait Model {
    /// Método `info` (ordinal 0).
    fn info(&mut self, ctx: &Contexto) -> Result<ModelInfo, AiError>;
    /// Método `nome` (ordinal 1).
    fn nome(&mut self, ctx: &Contexto) -> Result<&[u8], AiError>;
    /// Método `obter` (ordinal 2).
    fn obter(&mut self, ctx: &Contexto) -> Result<u64, AiError>;
    /// Método `info_embed` (ordinal 3).
    fn info_embed(&mut self, ctx: &Contexto) -> Result<ModelInfo, AiError>;
    /// Método `obter_embed` (ordinal 4).
    fn obter_embed(&mut self, ctx: &Contexto) -> Result<u64, AiError>;
}

fn resp_ok_model_0(saida: &mut [u8], v: &ModelInfo) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_model_info(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_model_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_model_1(saida: &mut [u8], v: &&[u8]) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 8)?;
    {
        let w = &mut escritor;
        let off1 = {
            w.seek(0);
            w.vec((*v).len(), 1, 64)?
        };
        for (i1, el) in (*v).iter().enumerate() {
            let at2 = off1 + i1 * 1;
            w.seek(at2);
            w.u8((*el))?;
        }
    }
    Ok(escritor.finish())
}

fn resp_err_model_1(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_model_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_model_2(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_model_3(saida: &mut [u8], v: &ModelInfo) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 16)?;
    {
        let w = &mut escritor;
        enc_model_info(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_model_3(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn resp_ok_model_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_model_4(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Model`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_model<S: Model>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_MODEL {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.info(&ctx) {
                Ok(x) => match resp_ok_model_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_model_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.nome(&ctx) {
                Ok(x) => match resp_ok_model_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_model_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.obter(&ctx) {
                Ok(x) => {
                    if caps_out.is_empty() {
                        return protocolo(5);
                    }
                    caps_out[0] = x;
                    match resp_ok_model_2(saida) {
                        Ok(n) => Some(Despacho {
                            rotulo: rotulo_resposta(0, 0),
                            corpo: n,
                            caps: 1,
                        }),
                        Err(_) => protocolo(5),
                    }
                }
                Err(x) => match resp_err_model_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        3 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.info_embed(&ctx) {
                Ok(x) => match resp_ok_model_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_model_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        4 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if !e.corpo.is_empty() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.obter_embed(&ctx) {
                Ok(x) => {
                    if caps_out.is_empty() {
                        return protocolo(5);
                    }
                    caps_out[0] = x;
                    match resp_ok_model_4(saida) {
                        Ok(n) => Some(Despacho {
                            rotulo: rotulo_resposta(0, 0),
                            corpo: n,
                            caps: 1,
                        }),
                        Err(_) => protocolo(5),
                    }
                }
                Err(x) => match resp_err_model_4(saida, &x) {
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
pub fn despacha_model_palavras<S: Model>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_MODEL {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Embed` (ADR 0033, seção 2).
pub const ID_EMBED: u32 = 0x30109A6A;

/// Interface `Embed`: implemente para servir.
pub trait Embed {
    /// Método `embed` (ordinal 0).
    fn embed(&mut self, ctx: &Contexto, texto: u64, len: u32) -> Result<&[u8], AiError>;
}

fn pedido_embed_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_embed_0(saida: &mut [u8], v: &&[u8]) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 8)?;
    {
        let w = &mut escritor;
        let off2 = {
            w.seek(0);
            w.vec((*v).len(), 1, 384)?
        };
        for (i2, el) in (*v).iter().enumerate() {
            let at2 = off2 + i2 * 1;
            w.seek(at2);
            w.u8((*el))?;
        }
    }
    Ok(escritor.finish())
}

fn resp_err_embed_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Embed`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_embed<S: Embed>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_EMBED {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_texto, p_len) = match pedido_embed_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.embed(&ctx, p_texto, p_len) {
                Ok(x) => match resp_ok_embed_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_embed_0(saida, &x) {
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
pub fn despacha_embed_palavras<S: Embed>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_EMBED {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Chat` (ADR 0033, seção 2).
pub const ID_CHAT: u32 = 0x297E328B;

/// Interface `Chat`: implemente para servir.
pub trait Chat {
    /// Método `anexar` (ordinal 0).
    fn anexar(&mut self, ctx: &Contexto, anel: u64, sinal: u64) -> Result<(), AiError>;
    /// Método `perguntar` (ordinal 1).
    fn perguntar(&mut self, ctx: &Contexto, texto: &str) -> Result<u32, AiError>;
    /// Método `formulario` (ordinal 2).
    fn formulario(
        &mut self,
        ctx: &Contexto,
        id: &str,
        valores: u64,
        len: u32,
    ) -> Result<u32, AiError>;
    /// Método `cancelar` (ordinal 3).
    fn cancelar(&mut self, ctx: &Contexto, numero: u32) -> Result<(), AiError>;
}

fn pedido_chat_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
    ))
}

fn resp_ok_chat_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_chat_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_chat_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str,), Error> {
    let _ = caps;
    Ok((r.string(3968)?,))
}

fn resp_ok_chat_1(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_chat_1(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_chat_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.string(256)?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_chat_2(saida: &mut [u8], v: &u32) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 4)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u32((*v))?;
    }
    Ok(escritor.finish())
}

fn resp_err_chat_2(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_chat_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_chat_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_chat_3(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Chat`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_chat<S: Chat>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_CHAT {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 0 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 0) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_anel, p_sinal) = match pedido_chat_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.anexar(&ctx, p_anel, p_sinal) {
                Ok(()) => match resp_ok_chat_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_chat_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 3976 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_texto,) = match pedido_chat_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.perguntar(&ctx, p_texto) {
                Ok(x) => match resp_ok_chat_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_chat_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 272 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_id, p_valores, p_len) = match pedido_chat_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.formulario(&ctx, p_id, p_valores, p_len) {
                Ok(x) => match resp_ok_chat_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_chat_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        3 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero,) = match pedido_chat_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.cancelar(&ctx, p_numero) {
                Ok(()) => match resp_ok_chat_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_chat_3(saida, &x) {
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
pub fn despacha_chat_palavras<S: Chat>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_CHAT {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Exec` (ADR 0033, seção 2).
pub const ID_EXEC: u32 = 0x155743CD;

/// Interface `Exec`: implemente para servir.
pub trait Exec {
    /// Método `anexar` (ordinal 0).
    fn anexar(&mut self, ctx: &Contexto, anel: u64, sinal: u64) -> Result<(), AiError>;
    /// Método `pedir` (ordinal 1).
    fn pedir(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        rota: Rota,
        texto: &str,
    ) -> Result<(), AiError>;
    /// Método `executar` (ordinal 2).
    fn executar(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        texto: &str,
        plano: &str,
    ) -> Result<(), AiError>;
    /// Método `formulario` (ordinal 3).
    fn formulario(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        id: &str,
        valores: u64,
        len: u32,
    ) -> Result<(), AiError>;
    /// Método `cancelar` (ordinal 4).
    fn cancelar(&mut self, ctx: &Contexto, numero: u32) -> Result<(), AiError>;
    /// Método `desfazer` (ordinal 5).
    fn desfazer(&mut self, ctx: &Contexto, numero: u32, texto: &str) -> Result<(), AiError>;
}

fn pedido_exec_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
    ))
}

fn resp_ok_exec_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_exec_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_exec_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, Rota, &'a str), Error> {
    let _ = caps;
    Ok((
        r.u32()?,
        Rota::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        r.string(3968)?,
    ))
}

fn resp_ok_exec_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_exec_1(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_exec_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, &'a str, &'a str), Error> {
    let _ = caps;
    Ok((r.u32()?, r.string(1024)?, r.string(2900)?))
}

fn resp_ok_exec_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_exec_2(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_exec_3<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, &'a str, u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.u32()?,
        r.string(256)?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_exec_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_exec_3(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_exec_4<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_exec_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_exec_4(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_exec_5<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, &'a str), Error> {
    let _ = caps;
    Ok((r.u32()?, r.string(1024)?))
}

fn resp_ok_exec_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_exec_5(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Exec`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_exec<S: Exec>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_EXEC {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 0 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 0) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_anel, p_sinal) = match pedido_exec_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.anexar(&ctx, p_anel, p_sinal) {
                Ok(()) => match resp_ok_exec_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_exec_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 3984 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero, p_rota, p_texto) = match pedido_exec_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.pedir(&ctx, p_numero, p_rota, p_texto) {
                Ok(()) => match resp_ok_exec_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_exec_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 3952 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 20) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero, p_texto, p_plano) = match pedido_exec_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.executar(&ctx, p_numero, p_texto, p_plano) {
                Ok(()) => match resp_ok_exec_2(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_exec_2(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        3 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 272 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero, p_id, p_valores, p_len) = match pedido_exec_3(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.formulario(&ctx, p_numero, p_id, p_valores, p_len) {
                Ok(()) => match resp_ok_exec_3(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_exec_3(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        4 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero,) = match pedido_exec_4(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.cancelar(&ctx, p_numero) {
                Ok(()) => match resp_ok_exec_4(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_exec_4(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        5 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1040 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 12) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero, p_texto) = match pedido_exec_5(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.desfazer(&ctx, p_numero, p_texto) {
                Ok(()) => match resp_ok_exec_5(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_exec_5(saida, &x) {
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
pub fn despacha_exec_palavras<S: Exec>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_EXEC {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Planner` (ADR 0033, seção 2).
pub const ID_PLANNER: u32 = 0x1CFCFF55;

/// Interface `Planner`: implemente para servir.
pub trait Planner {
    /// Método `anexar` (ordinal 0).
    fn anexar(&mut self, ctx: &Contexto, anel: u64, sinal: u64) -> Result<(), AiError>;
    /// Método `planejar` (ordinal 1).
    fn planejar(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        contexto: u64,
        len: u32,
    ) -> Result<(), AiError>;
    /// Método `cancelar` (ordinal 2).
    fn cancelar(&mut self, ctx: &Contexto, numero: u32) -> Result<(), AiError>;
}

fn pedido_planner_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
    ))
}

fn resp_ok_planner_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_planner_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_planner_1<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32, u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.u32()?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_planner_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_planner_1(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_planner_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_planner_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_planner_2(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Planner`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_planner<S: Planner>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_PLANNER {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 0 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 0) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_anel, p_sinal) = match pedido_planner_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.anexar(&ctx, p_anel, p_sinal) {
                Ok(()) => match resp_ok_planner_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_planner_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 8) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero, p_contexto, p_len) = match pedido_planner_1(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.planejar(&ctx, p_numero, p_contexto, p_len) {
                Ok(()) => match resp_ok_planner_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_planner_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero,) = match pedido_planner_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.cancelar(&ctx, p_numero) {
                Ok(()) => match resp_ok_planner_2(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_planner_2(saida, &x) {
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
pub fn despacha_planner_palavras<S: Planner>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_PLANNER {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Leitor` (ADR 0033, seção 2).
pub const ID_LEITOR: u32 = 0x88F0F41A;

/// Interface `Leitor`: implemente para servir.
pub trait Leitor {
    /// Método `anexar` (ordinal 0).
    fn anexar(&mut self, ctx: &Contexto, anel: u64, sinal: u64) -> Result<(), AiError>;
    /// Método `extrair` (ordinal 1).
    fn extrair(
        &mut self,
        ctx: &Contexto,
        numero: u32,
        esquema: Esquema,
        fonte: u64,
        len: u32,
        pergunta: &str,
    ) -> Result<(), AiError>;
    /// Método `cancelar` (ordinal 2).
    fn cancelar(&mut self, ctx: &Contexto, numero: u32) -> Result<(), AiError>;
}

fn pedido_leitor_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u64, u64), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
    ))
}

fn resp_ok_leitor_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_leitor_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_leitor_1<'a>(
    r: &mut Reader<'a>,
    caps: &[u64],
) -> Result<(u32, Esquema, u64, u32, &'a str), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.u32()?,
        Esquema::from_raw(r.u8()?).ok_or(Error::BadMessage)?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
        r.string(512)?,
    ))
}

fn resp_ok_leitor_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_leitor_1(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

fn pedido_leitor_2<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(u32,), Error> {
    let _ = caps;
    Ok((r.u32()?,))
}

fn resp_ok_leitor_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn resp_err_leitor_2(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Leitor`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_leitor<S: Leitor>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_LEITOR {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 0 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 0) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_anel, p_sinal) = match pedido_leitor_0(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.anexar(&ctx, p_anel, p_sinal) {
                Ok(()) => match resp_ok_leitor_0(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_leitor_0(saida, &x) {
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
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 536 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 20) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero, p_esquema, p_fonte, p_len, p_pergunta) =
                match pedido_leitor_1(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.extrair(&ctx, p_numero, p_esquema, p_fonte, p_len, p_pergunta) {
                Ok(()) => match resp_ok_leitor_1(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_leitor_1(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(1, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
            }
        }
        2 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 8 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 4) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_numero,) = match pedido_leitor_2(&mut r, e.caps) {
                Ok(x) => x,
                Err(_) => return protocolo(4),
            };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.cancelar(&ctx, p_numero) {
                Ok(()) => match resp_ok_leitor_2(saida) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_leitor_2(saida, &x) {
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
pub fn despacha_leitor_palavras<S: Leitor>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_LEITOR {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}

/// Identificador da interface `Recall` (ADR 0033, seção 2).
pub const ID_RECALL: u32 = 0xF7BA8FDA;

/// Interface `Recall`: implemente para servir.
pub trait Recall {
    /// Método `lembrar` (ordinal 0).
    fn lembrar(
        &mut self,
        ctx: &Contexto,
        consulta: &str,
        maximo: u8,
        destino: u64,
        capacidade: u32,
    ) -> Result<Achados, AiError>;
}

fn pedido_recall_0<'a>(r: &mut Reader<'a>, caps: &[u64]) -> Result<(&'a str, u8, u64, u32), Error> {
    let mut ci = 0usize;
    let _ = caps;
    Ok((
        r.string(1024)?,
        r.u8()?,
        {
            let h = caps.get(ci).copied().ok_or(Error::BadMessage)?;
            ci += 1;
            h
        },
        r.u32()?,
    ))
}

fn resp_ok_recall_0(saida: &mut [u8], v: &Achados) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 12)?;
    {
        let w = &mut escritor;
        enc_achados(w, v, 0)?;
    }
    Ok(escritor.finish())
}

fn resp_err_recall_0(saida: &mut [u8], v: &AiError) -> Result<usize, Error> {
    let mut escritor = Writer::new(saida, 1)?;
    {
        let w = &mut escritor;
        w.seek(0);
        w.u8((v).0)?;
    }
    Ok(escritor.finish())
}

/// Despacha uma mensagem para `Recall`; `None` quando não há resposta (oneway).
#[allow(clippy::too_many_lines)]
pub fn despacha_recall<S: Recall>(
    s: &mut S,
    versao_menor: u16,
    e: &Entrada<'_>,
    saida: &mut [u8],
    caps_out: &mut [u64],
) -> Option<Despacho> {
    if (e.rotulo >> 32) as u32 != ID_RECALL {
        return protocolo(1);
    }
    let _ = (&saida, &caps_out);
    match (e.rotulo & 0xFFFF) as u16 {
        0 => {
            if versao_menor < 2 {
                return protocolo(3);
            }
            if e.corpo.len() as u64 > 1040 {
                return protocolo(5);
            }
            let mut r = match Reader::new(e.corpo, 16) {
                Ok(r) => r,
                Err(_) => return protocolo(4),
            };
            let (p_consulta, p_maximo, p_destino, p_capacidade) =
                match pedido_recall_0(&mut r, e.caps) {
                    Ok(x) => x,
                    Err(_) => return protocolo(4),
                };
            if r.finish().is_err() {
                return protocolo(4);
            }
            let ctx = Contexto { badge: e.badge };
            match s.lembrar(&ctx, p_consulta, p_maximo, p_destino, p_capacidade) {
                Ok(x) => match resp_ok_recall_0(saida, &x) {
                    Ok(n) => Some(Despacho {
                        rotulo: rotulo_resposta(0, 0),
                        corpo: n,
                        caps: 0,
                    }),
                    Err(_) => protocolo(5),
                },
                Err(x) => match resp_err_recall_0(saida, &x) {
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
pub fn despacha_recall_palavras<S: Recall>(
    s: &mut S,
    rotulo: u64,
    p: &[u64; 6],
    ctx: &Contexto,
) -> Option<(u64, [u64; 6])> {
    if (rotulo >> 32) as u32 != ID_RECALL {
        return None;
    }
    match (rotulo & 0xFFFF) as u16 {
        _ => None,
    }
}
