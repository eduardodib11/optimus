// Gerado pelo oidlc a partir do arquivo .oidl. Não edite à mão.
//
// Cliente de IPC (T-345): cada chamada usa `ostd::ipc::call_corpo`.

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
    reason = "código gerado: estilo e campos que um serviço pode não usar"
)]

use oidl_rt::{Error, Reader, Writer};

/// Erro de codificação ou decodificação vira erro de IPC.
fn erro_oidl(_: Error) -> ostd::kabi::Error {
    ostd::kabi::Error::InvalidArgument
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

/// Cliente da interface `Infer` (T-345).
pub struct InferCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl InferCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `abrir` (ordinal 0).
    pub fn abrir(
        &self,
        buf: &mut ostd::ipc::Buffer,
        modelo: &str,
        contexto: u32,
    ) -> Result<Result<u32, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 80];
        let n = codifica_infer_0(&mut pedido, &modelo, &contexto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x282966BE00020000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `anexar` (ordinal 1).
    pub fn anexar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sessao: u32,
        anel: ostd::kabi::Handle,
        sinal: ostd::kabi::Handle,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_infer_1(&mut pedido, &sessao).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x282966BE00020001,
            &pedido[..n],
            &[anel, sinal],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `acrescentar` (ordinal 2).
    pub fn acrescentar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sessao: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 3984];
        let n = codifica_infer_2(&mut pedido, &sessao, &papel, &fim, &texto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x282966BE00020002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `gramatica` (ordinal 3).
    pub fn gramatica(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sessao: u32,
        texto: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_infer_3(&mut pedido, &sessao, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x282966BE00020003,
            &pedido[..n],
            &[texto],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `gerar` (ordinal 4).
    pub fn gerar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sessao: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 24];
        let n = codifica_infer_4(&mut pedido, &sessao, &limite, &temperatura, &semente)
            .map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x282966BE00020004,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_4(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_4(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `cancelar` (ordinal 5).
    pub fn cancelar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sessao: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_infer_5(&mut pedido, &sessao).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x282966BE00020005,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_5(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_5(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `fechar` (ordinal 6).
    pub fn fechar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        sessao: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_infer_6(&mut pedido, &sessao).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x282966BE00020006,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_infer_6(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_infer_6(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_infer_0(saida: &mut [u8], modelo: &&str, contexto: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.string((*modelo), 64)?;
    w.seek(8);
    w.u32((*contexto))?;
    Ok(w.finish())
}

fn decodifica_ok_infer_0(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_infer_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_infer_1(saida: &mut [u8], sessao: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*sessao))?;
    Ok(w.finish())
}

fn decodifica_ok_infer_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_infer_1(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_infer_2(
    saida: &mut [u8],
    sessao: &u32,
    papel: &Papel,
    fim: &bool,
    texto: &&str,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.u32((*sessao))?;
    w.seek(4);
    w.u8((papel).0)?;
    w.seek(5);
    w.bool((*fim))?;
    w.seek(8);
    w.string((*texto), 3968)?;
    Ok(w.finish())
}

fn decodifica_ok_infer_2(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_infer_2(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_infer_3(saida: &mut [u8], sessao: &u32, len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.u32((*sessao))?;
    w.seek(4);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_infer_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_infer_3(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_infer_4(
    saida: &mut [u8],
    sessao: &u32,
    limite: &u32,
    temperatura: &u16,
    semente: &u64,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 24)?;
    w.seek(0);
    w.u32((*sessao))?;
    w.seek(4);
    w.u32((*limite))?;
    w.seek(8);
    w.u16((*temperatura))?;
    w.seek(16);
    w.u64((*semente))?;
    Ok(w.finish())
}

fn decodifica_ok_infer_4(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_infer_4(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_infer_5(saida: &mut [u8], sessao: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*sessao))?;
    Ok(w.finish())
}

fn decodifica_ok_infer_5(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_infer_5(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_infer_6(saida: &mut [u8], sessao: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*sessao))?;
    Ok(w.finish())
}

fn decodifica_ok_infer_6(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_infer_6(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Model` (T-345).
pub struct ModelCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl ModelCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `info` (ordinal 0).
    pub fn info(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<ModelInfo, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_model_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x9CF5575B00020000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_model_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_model_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `nome` (ordinal 1).
    pub fn nome(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<oidl_rt::Bytes<64>, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_model_1(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 72];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x9CF5575B00020001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_model_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_model_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `obter` (ordinal 2).
    pub fn obter(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<ostd::kabi::Handle, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_model_2(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x9CF5575B00020002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_model_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `info_embed` (ordinal 3).
    pub fn info_embed(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<ModelInfo, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_model_3(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x9CF5575B00020003,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_model_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_model_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `obter_embed` (ordinal 4).
    pub fn obter_embed(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<ostd::kabi::Handle, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_model_4(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x9CF5575B00020004,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            let h = buf.get().caps[0];
            if h == 0 {
                return Err(ostd::kabi::Error::InvalidArgument);
            }
            Ok(Ok(ostd::kabi::Handle::from_raw(h)))
        } else {
            Ok(Err(decodifica_err_model_4(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_model_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_model_0(corpo: &[u8]) -> Result<ModelInfo, Error> {
    let mut r = Reader::new(corpo, 16)?;
    let v = ModelInfo {
        gguf: r.u64()?,
        objeto: r.u64()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_model_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_model_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_model_1(corpo: &[u8]) -> Result<oidl_rt::Bytes<64>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<64>::from_slice(r.bytes(64)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_model_1(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_model_2(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_model_2(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_model_2(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_model_3(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_model_3(corpo: &[u8]) -> Result<ModelInfo, Error> {
    let mut r = Reader::new(corpo, 16)?;
    let v = ModelInfo {
        gguf: r.u64()?,
        objeto: r.u64()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_model_3(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_model_4(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_model_4(corpo: &[u8]) -> Result<ostd::kabi::Handle, Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(ostd::kabi::Handle::from_raw(0))
}

fn decodifica_err_model_4(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Embed` (T-345).
pub struct EmbedCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl EmbedCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `embed` (ordinal 0).
    pub fn embed(
        &self,
        buf: &mut ostd::ipc::Buffer,
        texto: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<oidl_rt::Bytes<384>, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_embed_0(&mut pedido, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 392];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x30109A6A00020000,
            &pedido[..n],
            &[texto],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_embed_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_embed_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_embed_0(saida: &mut [u8], len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_embed_0(corpo: &[u8]) -> Result<oidl_rt::Bytes<384>, Error> {
    let mut r = Reader::new(corpo, 8)?;
    let v = oidl_rt::Bytes::<384>::from_slice(r.bytes(384)?)?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_embed_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Chat` (T-345).
pub struct ChatCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl ChatCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `anexar` (ordinal 0).
    pub fn anexar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        anel: ostd::kabi::Handle,
        sinal: ostd::kabi::Handle,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_chat_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x297E328B00020000,
            &pedido[..n],
            &[anel, sinal],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_chat_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_chat_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `perguntar` (ordinal 1).
    pub fn perguntar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        texto: &str,
    ) -> Result<Result<u32, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 3976];
        let n = codifica_chat_1(&mut pedido, &texto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x297E328B00020001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_chat_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_chat_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `formulario` (ordinal 2).
    pub fn formulario(
        &self,
        buf: &mut ostd::ipc::Buffer,
        id: &str,
        valores: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<u32, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 272];
        let n = codifica_chat_2(&mut pedido, &id, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x297E328B00020002,
            &pedido[..n],
            &[valores],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_chat_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_chat_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `cancelar` (ordinal 3).
    pub fn cancelar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_chat_3(&mut pedido, &numero).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x297E328B00020003,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_chat_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_chat_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_chat_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_chat_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_chat_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_chat_1(saida: &mut [u8], texto: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.string((*texto), 3968)?;
    Ok(w.finish())
}

fn decodifica_ok_chat_1(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_chat_1(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_chat_2(saida: &mut [u8], id: &&str, len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.string((*id), 256)?;
    w.seek(8);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_chat_2(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_chat_2(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_chat_3(saida: &mut [u8], numero: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*numero))?;
    Ok(w.finish())
}

fn decodifica_ok_chat_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_chat_3(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Exec` (T-345).
pub struct ExecCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl ExecCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `anexar` (ordinal 0).
    pub fn anexar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        anel: ostd::kabi::Handle,
        sinal: ostd::kabi::Handle,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_exec_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x155743CD00020000,
            &pedido[..n],
            &[anel, sinal],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_exec_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_exec_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `pedir` (ordinal 1).
    pub fn pedir(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
        rota: Rota,
        texto: &str,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 3984];
        let n = codifica_exec_1(&mut pedido, &numero, &rota, &texto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x155743CD00020001,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_exec_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_exec_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `executar` (ordinal 2).
    pub fn executar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
        texto: &str,
        plano: &str,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 3952];
        let n = codifica_exec_2(&mut pedido, &numero, &texto, &plano).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x155743CD00020002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_exec_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_exec_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `formulario` (ordinal 3).
    pub fn formulario(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
        id: &str,
        valores: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 272];
        let n = codifica_exec_3(&mut pedido, &numero, &id, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x155743CD00020003,
            &pedido[..n],
            &[valores],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_exec_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_exec_3(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `cancelar` (ordinal 4).
    pub fn cancelar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_exec_4(&mut pedido, &numero).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x155743CD00020004,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_exec_4(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_exec_4(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `desfazer` (ordinal 5).
    pub fn desfazer(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
        texto: &str,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 1040];
        let n = codifica_exec_5(&mut pedido, &numero, &texto).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x155743CD00020005,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_exec_5(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_exec_5(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_exec_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_exec_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_exec_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_exec_1(
    saida: &mut [u8],
    numero: &u32,
    rota: &Rota,
    texto: &&str,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.u32((*numero))?;
    w.seek(4);
    w.u8((rota).0)?;
    w.seek(8);
    w.string((*texto), 3968)?;
    Ok(w.finish())
}

fn decodifica_ok_exec_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_exec_1(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_exec_2(
    saida: &mut [u8],
    numero: &u32,
    texto: &&str,
    plano: &&str,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 20)?;
    w.seek(0);
    w.u32((*numero))?;
    w.seek(4);
    w.string((*texto), 1024)?;
    w.seek(12);
    w.string((*plano), 2900)?;
    Ok(w.finish())
}

fn decodifica_ok_exec_2(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_exec_2(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_exec_3(saida: &mut [u8], numero: &u32, id: &&str, len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.u32((*numero))?;
    w.seek(4);
    w.string((*id), 256)?;
    w.seek(12);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_exec_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_exec_3(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_exec_4(saida: &mut [u8], numero: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*numero))?;
    Ok(w.finish())
}

fn decodifica_ok_exec_4(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_exec_4(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_exec_5(saida: &mut [u8], numero: &u32, texto: &&str) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.u32((*numero))?;
    w.seek(4);
    w.string((*texto), 1024)?;
    Ok(w.finish())
}

fn decodifica_ok_exec_5(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_exec_5(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Planner` (T-345).
pub struct PlannerCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl PlannerCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `anexar` (ordinal 0).
    pub fn anexar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        anel: ostd::kabi::Handle,
        sinal: ostd::kabi::Handle,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_planner_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x1CFCFF5500020000,
            &pedido[..n],
            &[anel, sinal],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_planner_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_planner_0(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `planejar` (ordinal 1).
    pub fn planejar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
        contexto: ostd::kabi::Handle,
        len: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_planner_1(&mut pedido, &numero, &len).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x1CFCFF5500020001,
            &pedido[..n],
            &[contexto],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_planner_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_planner_1(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `cancelar` (ordinal 2).
    pub fn cancelar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_planner_2(&mut pedido, &numero).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x1CFCFF5500020002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_planner_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_planner_2(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }
}

fn codifica_planner_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_planner_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_planner_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_planner_1(saida: &mut [u8], numero: &u32, len: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 8)?;
    w.seek(0);
    w.u32((*numero))?;
    w.seek(4);
    w.u32((*len))?;
    Ok(w.finish())
}

fn decodifica_ok_planner_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_planner_1(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_planner_2(saida: &mut [u8], numero: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*numero))?;
    Ok(w.finish())
}

fn decodifica_ok_planner_2(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_planner_2(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Leitor` (T-345).
pub struct LeitorCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl LeitorCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `anexar` (ordinal 0).
    pub fn anexar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        anel: ostd::kabi::Handle,
        sinal: ostd::kabi::Handle,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_leitor_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x88F0F41A00020000,
            &pedido[..n],
            &[anel, sinal],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_leitor_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_leitor_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `extrair` (ordinal 1).
    pub fn extrair(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
        esquema: Esquema,
        fonte: ostd::kabi::Handle,
        len: u32,
        pergunta: &str,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 536];
        let n = codifica_leitor_1(&mut pedido, &numero, &esquema, &len, &pergunta)
            .map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x88F0F41A00020001,
            &pedido[..n],
            &[fonte],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_leitor_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_leitor_1(&saida[..m]).map_err(erro_oidl)?))
        }
    }

    /// Método `cancelar` (ordinal 2).
    pub fn cancelar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        numero: u32,
    ) -> Result<Result<(), AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_leitor_2(&mut pedido, &numero).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x88F0F41A00020002,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_leitor_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_leitor_2(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_leitor_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_leitor_0(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_leitor_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_leitor_1(
    saida: &mut [u8],
    numero: &u32,
    esquema: &Esquema,
    len: &u32,
    pergunta: &&str,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 20)?;
    w.seek(0);
    w.u32((*numero))?;
    w.seek(4);
    w.u8((esquema).0)?;
    w.seek(8);
    w.u32((*len))?;
    w.seek(12);
    w.string((*pergunta), 512)?;
    Ok(w.finish())
}

fn decodifica_ok_leitor_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_leitor_1(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_leitor_2(saida: &mut [u8], numero: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*numero))?;
    Ok(w.finish())
}

fn decodifica_ok_leitor_2(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_leitor_2(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

/// Cliente da interface `Recall` (T-345).
pub struct RecallCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl RecallCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `lembrar` (ordinal 0).
    pub fn lembrar(
        &self,
        buf: &mut ostd::ipc::Buffer,
        consulta: &str,
        maximo: u8,
        destino: ostd::kabi::Handle,
        capacidade: u32,
    ) -> Result<Result<Achados, AiError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 1040];
        let n =
            codifica_recall_0(&mut pedido, &consulta, &maximo, &capacidade).map_err(erro_oidl)?;
        let mut saida = [0u8; 16];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0xF7BA8FDA00020000,
            &pedido[..n],
            &[destino],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_recall_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(decodifica_err_recall_0(&saida[..m]).map_err(erro_oidl)?))
        }
    }
}

fn codifica_recall_0(
    saida: &mut [u8],
    consulta: &&str,
    maximo: &u8,
    capacidade: &u32,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 16)?;
    w.seek(0);
    w.string((*consulta), 1024)?;
    w.seek(8);
    w.u8((*maximo))?;
    w.seek(12);
    w.u32((*capacidade))?;
    Ok(w.finish())
}

fn decodifica_ok_recall_0(corpo: &[u8]) -> Result<Achados, Error> {
    let mut r = Reader::new(corpo, 12)?;
    let v = Achados {
        itens: r.u32()?,
        externos: r.u32()?,
        bytes: r.u32()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_recall_0(corpo: &[u8]) -> Result<AiError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = AiError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
