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

/// Enumeração `SurfaceError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceError(pub u8);

impl SurfaceError {
    /// Variante `BadSurface`.
    pub const BadSurface: SurfaceError = SurfaceError(0);
    /// Variante `BadBuffer`.
    pub const BadBuffer: SurfaceError = SurfaceError(1);
    /// Variante `Denied`.
    pub const Denied: SurfaceError = SurfaceError(2);
    /// Variante `Limit`.
    pub const Limit: SurfaceError = SurfaceError(3);
    /// Variante `Io`.
    pub const Io: SurfaceError = SurfaceError(4);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<SurfaceError> {
        match v {
            0 | 1 | 2 | 3 | 4 => Some(SurfaceError(v)),
            _ => None,
        }
    }
}

/// Enumeração `Role`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Role(pub u8);

impl Role {
    /// Variante `Shell`.
    pub const Shell: Role = Role(0);
    /// Variante `App`.
    pub const App: Role = Role(1);
    /// Variante `Overlay`.
    pub const Overlay: Role = Role(2);
    /// Converte o valor de fio; `None` se fora do conjunto.
    pub fn from_raw(v: u8) -> Option<Role> {
        match v {
            0 | 1 | 2 => Some(Role(v)),
            _ => None,
        }
    }
}

/// Struct `Output`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// Campo `width`.
    pub width: u16,
    /// Campo `height`.
    pub height: u16,
    /// Campo `top`.
    pub top: u16,
}

fn enc_output(w: &mut Writer<'_>, v: &Output, base: usize) -> Result<(), Error> {
    w.seek(base);
    w.u16(v.width)?;
    w.seek(base + 2);
    w.u16(v.height)?;
    w.seek(base + 4);
    w.u16(v.top)?;
    Ok(())
}

/// Cliente da interface `Surface` (T-345).
pub struct SurfaceCliente {
    /// Endpoint para onde as chamadas vão.
    pub ep: ostd::kabi::Handle,
    /// Até quando esperar cada resposta, no relógio de `ostd::time::now_ns`; 0 é
    /// sem prazo.
    pub prazo: u64,
}

impl SurfaceCliente {
    /// Cliente para `ep`, sem prazo.
    #[must_use]
    pub const fn new(ep: ostd::kabi::Handle) -> Self {
        Self { ep, prazo: 0 }
    }
    /// Método `output` (ordinal 0).
    pub fn output(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<Output, SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_surface_0(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x117B526700020000,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_0(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_0(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `set_notify` (ordinal 1).
    pub fn set_notify(
        &self,
        buf: &mut ostd::ipc::Buffer,
        notify: ostd::kabi::Handle,
    ) -> Result<Result<(), SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_surface_1(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x117B526700020001,
            &pedido[..n],
            &[notify],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_1(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_1(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `create_surface` (ordinal 2).
    pub fn create_surface(
        &self,
        buf: &mut ostd::ipc::Buffer,
        buffer: ostd::kabi::Handle,
        width: u16,
        height: u16,
        stride: u32,
        role: Role,
    ) -> Result<Result<u32, SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 16];
        let n =
            codifica_surface_2(&mut pedido, &width, &height, &stride, &role).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x117B526700020002,
            &pedido[..n],
            &[buffer],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_2(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_2(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `present` (ordinal 3).
    pub fn present(
        &self,
        buf: &mut ostd::ipc::Buffer,
        surface: u32,
        count: u8,
        r0: u64,
        r1: u64,
        r2: u64,
        r3: u64,
        r4: u64,
        r5: u64,
        r6: u64,
        r7: u64,
        r8: u64,
        r9: u64,
        r10: u64,
        r11: u64,
        r12: u64,
        r13: u64,
        r14: u64,
        r15: u64,
    ) -> Result<Result<(), SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 136];
        let n = codifica_surface_3(
            &mut pedido,
            &surface,
            &count,
            &r0,
            &r1,
            &r2,
            &r3,
            &r4,
            &r5,
            &r6,
            &r7,
            &r8,
            &r9,
            &r10,
            &r11,
            &r12,
            &r13,
            &r14,
            &r15,
        )
        .map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x117B526700020003,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_3(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_3(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `destroy_surface` (ordinal 4).
    pub fn destroy_surface(
        &self,
        buf: &mut ostd::ipc::Buffer,
        surface: u32,
    ) -> Result<Result<(), SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_surface_4(&mut pedido, &surface).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x117B526700020004,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_4(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_4(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `attach_input` (ordinal 5).
    pub fn attach_input(
        &self,
        buf: &mut ostd::ipc::Buffer,
        ring: ostd::kabi::Handle,
        signal: ostd::kabi::Handle,
    ) -> Result<Result<(), SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_surface_5(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo_caps(
            self.ep,
            buf,
            0x117B526700020005,
            &pedido[..n],
            &[ring, signal],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_5(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_5(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `focus` (ordinal 6).
    pub fn focus(
        &self,
        buf: &mut ostd::ipc::Buffer,
        role: Role,
    ) -> Result<Result<(), SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 8];
        let n = codifica_surface_6(&mut pedido, &role).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x117B526700020006,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_6(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_6(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }

    /// Método `capturing` (ordinal 7).
    pub fn capturing(
        &self,
        buf: &mut ostd::ipc::Buffer,
    ) -> Result<Result<bool, SurfaceError>, ostd::kabi::Error> {
        let mut pedido = [0u8; 0];
        let n = codifica_surface_7(&mut pedido).map_err(erro_oidl)?;
        let mut saida = [0u8; 8];
        let (rotulo, m) = ostd::ipc::call_corpo(
            self.ep,
            buf,
            0x117B526700020007,
            &pedido[..n],
            &mut saida,
            self.prazo,
        )?;
        if rotulo >> 62 == 0 {
            Ok(Ok(decodifica_ok_surface_7(&saida[..m]).map_err(erro_oidl)?))
        } else {
            Ok(Err(
                decodifica_err_surface_7(&saida[..m]).map_err(erro_oidl)?
            ))
        }
    }
}

fn codifica_surface_0(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_surface_0(corpo: &[u8]) -> Result<Output, Error> {
    let mut r = Reader::new(corpo, 6)?;
    let v = Output {
        width: r.u16()?,
        height: r.u16()?,
        top: r.u16()?,
    };
    r.finish()?;
    Ok(v)
}

fn decodifica_err_surface_0(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_1(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_surface_1(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_surface_1(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_2(
    saida: &mut [u8],
    width: &u16,
    height: &u16,
    stride: &u32,
    role: &Role,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 12)?;
    w.seek(0);
    w.u16((*width))?;
    w.seek(2);
    w.u16((*height))?;
    w.seek(4);
    w.u32((*stride))?;
    w.seek(8);
    w.u8((role).0)?;
    Ok(w.finish())
}

fn decodifica_ok_surface_2(corpo: &[u8]) -> Result<u32, Error> {
    let mut r = Reader::new(corpo, 4)?;
    let v = r.u32()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_surface_2(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_3(
    saida: &mut [u8],
    surface: &u32,
    count: &u8,
    r0: &u64,
    r1: &u64,
    r2: &u64,
    r3: &u64,
    r4: &u64,
    r5: &u64,
    r6: &u64,
    r7: &u64,
    r8: &u64,
    r9: &u64,
    r10: &u64,
    r11: &u64,
    r12: &u64,
    r13: &u64,
    r14: &u64,
    r15: &u64,
) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 136)?;
    w.seek(0);
    w.u32((*surface))?;
    w.seek(4);
    w.u8((*count))?;
    w.seek(8);
    w.u64((*r0))?;
    w.seek(16);
    w.u64((*r1))?;
    w.seek(24);
    w.u64((*r2))?;
    w.seek(32);
    w.u64((*r3))?;
    w.seek(40);
    w.u64((*r4))?;
    w.seek(48);
    w.u64((*r5))?;
    w.seek(56);
    w.u64((*r6))?;
    w.seek(64);
    w.u64((*r7))?;
    w.seek(72);
    w.u64((*r8))?;
    w.seek(80);
    w.u64((*r9))?;
    w.seek(88);
    w.u64((*r10))?;
    w.seek(96);
    w.u64((*r11))?;
    w.seek(104);
    w.u64((*r12))?;
    w.seek(112);
    w.u64((*r13))?;
    w.seek(120);
    w.u64((*r14))?;
    w.seek(128);
    w.u64((*r15))?;
    Ok(w.finish())
}

fn decodifica_ok_surface_3(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_surface_3(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_4(saida: &mut [u8], surface: &u32) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 4)?;
    w.seek(0);
    w.u32((*surface))?;
    Ok(w.finish())
}

fn decodifica_ok_surface_4(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_surface_4(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_5(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_surface_5(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_surface_5(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_6(saida: &mut [u8], role: &Role) -> Result<usize, Error> {
    let mut w = Writer::new(saida, 1)?;
    w.seek(0);
    w.u8((role).0)?;
    Ok(w.finish())
}

fn decodifica_ok_surface_6(corpo: &[u8]) -> Result<(), Error> {
    let r = Reader::new(corpo, 0)?;
    let _ = corpo;
    r.finish()?;
    Ok(())
}

fn decodifica_err_surface_6(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}

fn codifica_surface_7(saida: &mut [u8]) -> Result<usize, Error> {
    let w = Writer::new(saida, 0)?;
    Ok(w.finish())
}

fn decodifica_ok_surface_7(corpo: &[u8]) -> Result<bool, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = r.bool()?;
    r.finish()?;
    Ok(v)
}

fn decodifica_err_surface_7(corpo: &[u8]) -> Result<SurfaceError, Error> {
    let mut r = Reader::new(corpo, 1)?;
    let v = SurfaceError::from_raw(r.u8()?).ok_or(Error::BadMessage)?;
    r.finish()?;
    Ok(v)
}
