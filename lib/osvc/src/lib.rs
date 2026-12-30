//! `osvc`: o protocolo `optimus.svc.Supervisor@1` (ADR 0034, item 6) no
//! formato de fio do OIDL (ADR 0033), sem syscalls: rótulos dos métodos e
//! das respostas e o descritor de partida ([`Boot`]). O `svcmgr` codifica
//! e os serviços decodificam (pelo `ostd`).
//!
//! A especificação está em `idl/optimus/svc.oidl`; este código à mão vale
//! até os stubs gerados pelo `oidlc`.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use oidl_rt::{Reader, Writer};

/// Métodos de `Supervisor`, pelo ordinal da declaração.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum Method {
    /// `bootstrap() -> Boot`.
    Bootstrap = 0,
    /// `ready()`.
    Ready = 1,
    /// `connect(interface, minor) -> handle<Endpoint>`.
    Connect = 2,
    /// `name_of(id) -> string<31>`.
    NameOf = 3,
    /// `driver(index) -> DriverInfo` (1.1; só para o `devmgr`).
    Driver = 4,
    /// `driver_give(id, names)` com até 4 capabilities (1.2; só para o
    /// `devmgr`).
    DriverGive = 5,
    /// `driver_start(id)` (1.2; só para o `devmgr`).
    DriverStart = 6,
    /// `driver_stop(id)` (1.3; só para o `devmgr`).
    DriverStop = 7,
    /// `net_policy(id)` (1.4; só para quem provê `optimus.net.Socket`).
    NetPolicy = 8,
    /// `net_dns()` (1.5; só para quem provê `optimus.net.Socket`): o texto do
    /// `netd.dns` do bootfs (T-730; ADR 0076, item 7).
    NetDns = 9,
    /// `instance(id) -> u16` (1.6; só para quem provê
    /// `optimus.net.Socket` ou `optimus.mem.Mem`): a geração da instância viva de `id`, 0 se
    /// não há nenhuma.
    Instance = 10,
    /// `health() -> Health` (1.7; só para quem provê `optimus.sys.Status`):
    /// serviços reiniciados e faltas de DMA (T-819; ADR 0089, item 3).
    Health = 11,
    /// `folder(badge) -> Folder` (1.8; só para quem provê
    /// `optimus.fs.Directory`): a pasta do badge que o `svcmgr` cunhou de uma
    /// necessidade `fs:dir:` (ADR 0083, item 2).
    Folder = 12,
    /// `fault_denied(process, reason, address)` (1.9; só para quem provê
    /// `optimus.mem.Mem`): o `memd` negou uma falta (T-921).
    FaultDenied = 13,
}

/// Versão menor do protocolo.
pub const MINOR: u16 = 9;

/// `SvcError` no fio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SvcError {
    /// Fora do manifesto.
    NotInManifest = 0,
    /// Provedor parado ou instância velha.
    NotRunning = 1,
    /// Versão menor abaixo da pedida.
    VersionTooOld = 2,
    /// O kernel recusou.
    Busy = 3,
}

impl SvcError {
    /// Do byte do fio.
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::NotInManifest,
            1 => Self::NotRunning,
            2 => Self::VersionTooOld,
            3 => Self::Busy,
            _ => return None,
        })
    }
}

/// `interface_id` de `optimus.svc.Supervisor@1` (ADR 0033).
#[must_use]
pub fn interface_id() -> u32 {
    let h = optcrypt::blake3::hash(b"optimus.svc.Supervisor@1");
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Rótulo do pedido de `m`, com o `minor_min` da versão que trouxe o
/// método (0 nos da 1.0, 1 no `driver`).
#[must_use]
pub fn label(m: Method) -> u64 {
    let minor = match m {
        Method::Driver => 1,
        Method::DriverGive | Method::DriverStart => 2,
        Method::DriverStop => 3,
        Method::NetPolicy => 4,
        Method::NetDns => 5,
        Method::Instance => 6,
        Method::Health => 7,
        Method::Folder => 8,
        Method::FaultDenied => 9,
        _ => 0,
    };
    (u64::from(interface_id()) << 32) | (minor << 16) | m as u64
}

/// Método de um rótulo de pedido, se for desta interface e de uma versão
/// menor até [`MINOR`].
#[must_use]
pub fn method_of(label: u64) -> Option<Method> {
    if label >> 32 != u64::from(interface_id()) || (label >> 16) & 0xFFFF > u64::from(MINOR) {
        return None;
    }
    Some(match label & 0xFFFF {
        0 => Method::Bootstrap,
        1 => Method::Ready,
        2 => Method::Connect,
        3 => Method::NameOf,
        4 => Method::Driver,
        5 => Method::DriverGive,
        6 => Method::DriverStart,
        7 => Method::DriverStop,
        8 => Method::NetPolicy,
        9 => Method::NetDns,
        10 => Method::Instance,
        11 => Method::Health,
        12 => Method::Folder,
        13 => Method::FaultDenied,
        _ => return None,
    })
}

/// Rótulo de resposta `Ok`.
pub const REPLY_OK: u64 = 0;
/// Rótulo de resposta `Err` (corpo: o `SvcError`, um byte).
pub const REPLY_ERR: u64 = 1 << 62;
/// Rótulo de erro de protocolo `UnknownMethod`.
pub const REPLY_UNKNOWN_METHOD: u64 = (2 << 62) | 2;
/// Rótulo de erro de protocolo `BadMessage`.
pub const REPLY_BAD_MESSAGE: u64 = (2 << 62) | 4;

/// Limite de capabilities do descritor.
pub const MAX_CAPS: usize = 96;
/// Bytes de um `CapDesc` no fio.
pub const CAP_DESC_BYTES: usize = 12;
/// Cabeça de `Boot`: o ponteiro do `vec` (8) e `generation` (2).
const BOOT_HEAD: usize = 10;
/// Maior corpo de `Boot`.
pub const MAX_BOOT_BYTES: usize = 16 + MAX_CAPS * CAP_DESC_BYTES;

/// `kind` do canal de controle.
pub const KIND_CONTROL: u8 = 0;
/// `kind` de `mem:`; a cota do processo tem `index` [`QUOTA_INDEX`] e a de
/// páginas grandes, a posição em `needs`.
pub const KIND_MEM: u8 = 2;
/// `kind` de `fs:`: o endpoint de uma pasta; `name_hash` é o do caminho do
/// manifesto (`/data/ai`).
pub const KIND_FS: u8 = 4;
/// `kind` de uma interface provida.
pub const KIND_PROVIDE: u8 = 6;
/// `index` da cota do processo.
pub const QUOTA_INDEX: u16 = 0xFFFF;

/// Uma capability do descritor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CapDesc {
    /// 0 controle, 1 a 5 como em `needs`, 6 `provide`.
    pub kind: u8,
    /// Posição em `needs` ou `provides`.
    pub index: u16,
    /// Handle no `CapSpace` do serviço.
    pub handle: u32,
    /// `interface_id` ou hash do nome.
    pub name_hash: u32,
}

/// Descritor de partida decodificado, sem alocar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boot {
    caps: [CapDesc; MAX_CAPS],
    count: usize,
    /// Geração da instância.
    pub generation: u16,
}

impl Boot {
    /// As capabilities, na ordem do item 6.
    #[must_use]
    pub fn caps(&self) -> &[CapDesc] {
        &self.caps[..self.count]
    }

    /// A primeira capability de `kind` e `index`.
    #[must_use]
    pub fn find(&self, kind: u8, index: u16) -> Option<CapDesc> {
        self.caps()
            .iter()
            .copied()
            .find(|c| c.kind == kind && c.index == index)
    }

    /// A cota do processo.
    #[must_use]
    pub fn quota(&self) -> Option<u32> {
        self.find(KIND_MEM, QUOTA_INDEX).map(|c| c.handle)
    }

    /// A cota de páginas grandes (`mem:pages:`; ADR 0082, item 6).
    #[must_use]
    pub fn pages(&self) -> Option<u32> {
        self.caps()
            .iter()
            .find(|c| c.kind == KIND_MEM && c.index != QUOTA_INDEX)
            .map(|c| c.handle)
    }

    /// O endpoint da pasta cujo caminho no manifesto tem o hash `name_hash`.
    #[must_use]
    pub fn folder(&self, name_hash: u32) -> Option<u32> {
        self.caps()
            .iter()
            .find(|c| c.kind == KIND_FS && c.name_hash == name_hash)
            .map(|c| c.handle)
    }

    /// O endpoint da interface provida `name_hash`.
    #[must_use]
    pub fn provided(&self, name_hash: u32) -> Option<u32> {
        self.caps()
            .iter()
            .find(|c| c.kind == KIND_PROVIDE && c.name_hash == name_hash)
            .map(|c| c.handle)
    }
}

/// Codifica `Boot` em `out`; devolve os bytes do corpo.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] acima de [`MAX_CAPS`] ou sem espaço.
pub fn encode_boot(caps: &[CapDesc], generation: u16, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, BOOT_HEAD)?;
    let off = w.vec(caps.len(), CAP_DESC_BYTES, MAX_CAPS)?;
    w.u16(generation)?;
    for (i, c) in caps.iter().enumerate() {
        w.seek(off + i * CAP_DESC_BYTES);
        w.u8(c.kind)?;
        w.u16(c.index)?;
        w.u32(c.handle)?;
        w.u32(c.name_hash)?;
    }
    Ok(w.finish())
}

/// Decodifica um corpo de `Boot`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_boot(body: &[u8]) -> oidl_rt::Result<Boot> {
    let mut r = Reader::new(body, BOOT_HEAD)?;
    let elems = r.vec(MAX_CAPS, CAP_DESC_BYTES)?;
    let generation = r.u16()?;
    let mut caps = [CapDesc::default(); MAX_CAPS];
    for (i, c) in caps.iter_mut().take(elems.count()).enumerate() {
        r.seek(elems.off() + i * CAP_DESC_BYTES);
        c.kind = r.u8()?;
        c.index = r.u16()?;
        c.handle = r.u32()?;
        c.name_hash = r.u32()?;
    }
    r.finish()?;
    Ok(Boot {
        caps,
        count: elems.count(),
        generation,
    })
}

/// Cabeça de `connect(interface: u32, minor: u16)`.
const CONNECT_HEAD: usize = 6;
/// Cabeça de `name_of(id: u32)`.
const NAME_OF_HEAD: usize = 4;
/// Cabeça da resposta de `name_of` (`string<31>`: ponteiro de 8 bytes).
const NAME_HEAD: usize = 8;
/// Tamanho máximo do nome em `name_of`.
pub const MAX_NAME: usize = 31;
/// Bytes que bastam para qualquer pedido ou resposta curta deste protocolo.
pub const MAX_SHORT_BYTES: usize = 48;

/// Codifica o pedido de `connect`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_connect(interface: u32, minor: u16, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, CONNECT_HEAD)?;
    w.u32(interface)?;
    w.u16(minor)?;
    Ok(w.finish())
}

/// Decodifica o pedido de `connect`: `(interface, minor)`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_connect(body: &[u8]) -> oidl_rt::Result<(u32, u16)> {
    let mut r = Reader::new(body, CONNECT_HEAD)?;
    let v = (r.u32()?, r.u16()?);
    r.finish()?;
    Ok(v)
}

/// Codifica o pedido de `name_of`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_name_of(id: u32, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, NAME_OF_HEAD)?;
    w.u32(id)?;
    Ok(w.finish())
}

/// Decodifica o pedido de `name_of`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_name_of(body: &[u8]) -> oidl_rt::Result<u32> {
    let mut r = Reader::new(body, NAME_OF_HEAD)?;
    let id = r.u32()?;
    r.finish()?;
    Ok(id)
}

/// Codifica a resposta de `name_of`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] acima de [`MAX_NAME`] ou sem espaço.
pub fn encode_name(name: &str, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, NAME_HEAD)?;
    w.string(name, MAX_NAME)?;
    Ok(w.finish())
}

/// Decodifica a resposta de `name_of`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_name(body: &[u8]) -> oidl_rt::Result<&str> {
    let mut r = Reader::new(body, NAME_HEAD)?;
    let s = r.string(MAX_NAME)?;
    r.finish()?;
    Ok(s)
}

/// Cabeça da resposta de `net_policy`: o ponteiro do texto.
const POLICY_HEAD: usize = 8;
/// Maior texto de política de rede (a necessidade `net:access:`).
pub const MAX_POLICY: usize = 480;

/// Codifica a resposta de `net_policy`: o texto da política `net:access:`
/// do manifesto (ADR 0068, item 2).
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] acima de [`MAX_POLICY`] ou sem espaço.
pub fn encode_policy(text: &str, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, POLICY_HEAD)?;
    w.string(text, MAX_POLICY)?;
    Ok(w.finish())
}

/// Decodifica a resposta de `net_policy`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_policy(body: &[u8]) -> oidl_rt::Result<&str> {
    let mut r = Reader::new(body, POLICY_HEAD)?;
    let s = r.string(MAX_POLICY)?;
    r.finish()?;
    Ok(s)
}

/// Cabeça da resposta de `instance`.
const INSTANCE_HEAD: usize = 2;

/// Codifica a resposta de `instance` (o pedido é o de `name_of`).
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_instance(generation: u16, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, INSTANCE_HEAD)?;
    w.u16(generation)?;
    Ok(w.finish())
}

/// Decodifica a resposta de `instance`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_instance(body: &[u8]) -> oidl_rt::Result<u16> {
    let mut r = Reader::new(body, INSTANCE_HEAD)?;
    let generation = r.u16()?;
    r.finish()?;
    Ok(generation)
}

/// Cabeça de `fault_denied(process: u32, reason: u8, address: u64)`.
const FAULT_HEAD: usize = 16;

/// Por que o `memd` negou uma falta (T-921).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FaultReason {
    /// Exceção que não é falta de página.
    NotPageFault = 0,
    /// Endereço abaixo de 64 KiB.
    Null = 1,
    /// Violação de proteção.
    Protection = 2,
    /// Execução em região sem execução.
    Exec = 3,
    /// Fora de qualquer região do processo.
    Unmanaged = 4,
    /// O `COMMIT` da página falhou.
    Commit = 5,
}

impl FaultReason {
    /// Do byte do fio.
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            0 => Self::NotPageFault,
            1 => Self::Null,
            2 => Self::Protection,
            3 => Self::Exec,
            4 => Self::Unmanaged,
            5 => Self::Commit,
            _ => return None,
        })
    }
}

/// Codifica o pedido de `fault_denied`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_fault(
    process: u32,
    reason: FaultReason,
    address: u64,
    out: &mut [u8],
) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, FAULT_HEAD)?;
    w.u32(process)?;
    w.u8(reason as u8)?;
    w.u64(address)?;
    Ok(w.finish())
}

/// Decodifica o pedido de `fault_denied`: `(process, reason, address)`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_fault(body: &[u8]) -> oidl_rt::Result<(u32, FaultReason, u64)> {
    let mut r = Reader::new(body, FAULT_HEAD)?;
    let process = r.u32()?;
    let reason = FaultReason::from_u8(r.u8()?).ok_or(oidl_rt::Error::BadMessage)?;
    let address = r.u64()?;
    r.finish()?;
    Ok((process, reason, address))
}

/// Cabeça de `folder(badge: u64)`.
const FOLDER_REQUEST: usize = 8;
/// Cabeça de `Folder`: `write` e o ponteiro de `path`.
const FOLDER_HEAD: usize = 12;
/// Maior caminho de pasta.
pub const MAX_FOLDER: usize = 255;
/// Maior corpo da resposta de `folder`.
pub const MAX_FOLDER_BYTES: usize = FOLDER_HEAD + MAX_FOLDER + 8;

/// Codifica o pedido de `folder`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_folder_request(badge: u64, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, FOLDER_REQUEST)?;
    w.u64(badge)?;
    Ok(w.finish())
}

/// Decodifica o pedido de `folder`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_folder_request(body: &[u8]) -> oidl_rt::Result<u64> {
    let mut r = Reader::new(body, FOLDER_REQUEST)?;
    let badge = r.u64()?;
    r.finish()?;
    Ok(badge)
}

/// Codifica a resposta de `folder`: se aceita escrita e o caminho relativo à
/// raiz do volume.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] acima de [`MAX_FOLDER`] ou sem espaço.
pub fn encode_folder(write: bool, path: &str, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, FOLDER_HEAD)?;
    w.bool(write)?;
    w.seek(4);
    w.string(path, MAX_FOLDER)?;
    Ok(w.finish())
}

/// Decodifica a resposta de `folder`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_folder(body: &[u8]) -> oidl_rt::Result<(bool, &str)> {
    let mut r = Reader::new(body, FOLDER_HEAD)?;
    let write = r.bool()?;
    r.seek(4);
    let path = r.string(MAX_FOLDER)?;
    r.finish()?;
    Ok((write, path))
}

/// Cabeça da resposta de `health`: os dois `u32`.
const HEALTH_HEAD: usize = 8;

/// O que o `svcmgr` conta para o `statd`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Health {
    /// Serviços que partiram mais de uma vez desde o boot.
    pub restarted: u32,
    /// Drivers que o `devmgr` parou por falta de DMA (ADR 0051).
    pub dma_faults: u32,
}

/// Codifica a resposta de `health` (o pedido é vazio).
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_health(h: Health, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, HEALTH_HEAD)?;
    w.u32(h.restarted)?;
    w.u32(h.dma_faults)?;
    Ok(w.finish())
}

/// Decodifica a resposta de `health`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_health(body: &[u8]) -> oidl_rt::Result<Health> {
    let mut r = Reader::new(body, HEALTH_HEAD)?;
    let h = Health {
        restarted: r.u32()?,
        dma_faults: r.u32()?,
    };
    r.finish()?;
    Ok(h)
}

/// Cabeça de `driver(index: u16)`.
const DRIVER_HEAD: usize = 2;
/// Cabeça de `DriverInfo`: `id`, `total` e os ponteiros de `name` e `rules`.
const DRIVER_INFO_HEAD: usize = 24;
/// Teto de regras `[match]` de um driver em `DriverInfo`.
pub const MAX_RULES: usize = 16;
/// Teto de cada regra (o nome da necessidade `dev:`).
pub const MAX_RULE: usize = 63;
/// Maior corpo de `DriverInfo`.
pub const MAX_DRIVER_BYTES: usize = DRIVER_INFO_HEAD + 32 + MAX_RULES * (8 + 64);
/// Maior corpo de resposta do `svcmgr`.
pub const MAX_REPLY_BYTES: usize = if MAX_BOOT_BYTES > MAX_DRIVER_BYTES {
    MAX_BOOT_BYTES
} else {
    MAX_DRIVER_BYTES
};
/// Maior corpo de `net_policy` (cabeça, texto e arredondamento).
pub const MAX_POLICY_BYTES: usize = POLICY_HEAD + MAX_POLICY + 8;

/// Um driver do conjunto compilado (ADR 0042, item 3), para o `devmgr`
/// casar: o id do serviço, quantos drivers há, o nome e as regras.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverInfo<'a> {
    /// Id do serviço no `svcmgr`.
    pub id: u32,
    /// Quantos drivers o `svcmgr` tem.
    pub total: u16,
    /// Nome do serviço.
    pub name: &'a str,
    rules: [&'a str; MAX_RULES],
    count: usize,
}

impl<'a> DriverInfo<'a> {
    /// Monta o valor; `None` acima de [`MAX_RULES`].
    #[must_use]
    pub fn new(id: u32, total: u16, name: &'a str, rules: &[&'a str]) -> Option<Self> {
        let mut out = [""; MAX_RULES];
        out.get_mut(..rules.len())?.copy_from_slice(rules);
        Some(Self {
            id,
            total,
            name,
            rules: out,
            count: rules.len(),
        })
    }

    /// As regras, como os nomes das necessidades `dev:` do manifesto.
    #[must_use]
    pub fn rules(&self) -> &[&'a str] {
        &self.rules[..self.count]
    }
}

/// Codifica o pedido de `driver`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_driver(index: u16, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, DRIVER_HEAD)?;
    w.u16(index)?;
    Ok(w.finish())
}

/// Decodifica o pedido de `driver`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_driver(body: &[u8]) -> oidl_rt::Result<u16> {
    let mut r = Reader::new(body, DRIVER_HEAD)?;
    let index = r.u16()?;
    r.finish()?;
    Ok(index)
}

/// Codifica a resposta de `driver`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] acima dos tetos ou sem espaço.
pub fn encode_driver_info(info: &DriverInfo<'_>, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, DRIVER_INFO_HEAD)?;
    w.u32(info.id)?;
    w.u16(info.total)?;
    w.string(info.name, MAX_NAME)?;
    let off = w.vec(info.count, 8, MAX_RULES)?;
    for (i, rule) in info.rules().iter().enumerate() {
        w.seek(off + i * 8);
        w.string(rule, MAX_RULE)?;
    }
    Ok(w.finish())
}

/// Decodifica a resposta de `driver`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_driver_info(body: &[u8]) -> oidl_rt::Result<DriverInfo<'_>> {
    let mut r = Reader::new(body, DRIVER_INFO_HEAD)?;
    let id = r.u32()?;
    let total = r.u16()?;
    let name = r.string(MAX_NAME)?;
    let elems = r.vec(MAX_RULES, 8)?;
    let mut rules = [""; MAX_RULES];
    for (i, rule) in rules.iter_mut().take(elems.count()).enumerate() {
        r.seek(elems.off() + i * 8);
        *rule = r.string(MAX_RULE)?;
    }
    r.finish()?;
    Ok(DriverInfo {
        id,
        total,
        name,
        rules,
        count: elems.count(),
    })
}

/// Capabilities por mensagem (ADR 0033).
pub const MAX_MSG_CAPS: usize = 4;
/// Cabeça de `driver_give(id: u32, names: vec<u32, 4>)`.
const DRIVER_GIVE_HEAD: usize = 12;
/// `kind` de um recurso de dispositivo no descritor (como `dev:` em
/// `needs`); `name_hash` diz qual (`bar0`, `irq0`, `dma`...).
pub const KIND_DEV: u8 = 3;

/// Codifica o pedido de `driver_give`: o hash do nome de cada capability
/// anexada, na mesma ordem.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] acima de [`MAX_MSG_CAPS`] ou sem espaço.
pub fn encode_driver_give(id: u32, names: &[u32], out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, DRIVER_GIVE_HEAD)?;
    w.u32(id)?;
    let off = w.vec(names.len(), 4, MAX_MSG_CAPS)?;
    for (i, n) in names.iter().enumerate() {
        w.seek(off + i * 4);
        w.u32(*n)?;
    }
    Ok(w.finish())
}

/// Decodifica o pedido de `driver_give` em `names`; devolve o id e quantos
/// nomes vieram.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_driver_give(
    body: &[u8],
    names: &mut [u32; MAX_MSG_CAPS],
) -> oidl_rt::Result<(u32, usize)> {
    let mut r = Reader::new(body, DRIVER_GIVE_HEAD)?;
    let id = r.u32()?;
    let elems = r.vec(MAX_MSG_CAPS, 4)?;
    for (i, n) in names.iter_mut().take(elems.count()).enumerate() {
        r.seek(elems.off() + i * 4);
        *n = r.u32()?;
    }
    r.finish()?;
    Ok((id, elems.count()))
}

/// Codifica o pedido de `driver_start(id)`: o mesmo corpo de `name_of`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_driver_start(id: u32, out: &mut [u8]) -> oidl_rt::Result<usize> {
    encode_name_of(id, out)
}

/// Decodifica o pedido de `driver_start`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_driver_start(body: &[u8]) -> oidl_rt::Result<u32> {
    decode_name_of(body)
}

/// Codifica o pedido de `driver_stop(id)`: o mesmo corpo de `name_of`.
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_driver_stop(id: u32, out: &mut [u8]) -> oidl_rt::Result<usize> {
    encode_name_of(id, out)
}

/// Decodifica o pedido de `driver_stop`.
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_driver_stop(body: &[u8]) -> oidl_rt::Result<u32> {
    decode_name_of(body)
}

/// Codifica um `SvcError` (corpo de uma resposta [`REPLY_ERR`]).
///
/// # Errors
/// [`oidl_rt::Error::TooLarge`] sem espaço em `out`.
pub fn encode_error(e: SvcError, out: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(out, 1)?;
    w.u8(e as u8)?;
    Ok(w.finish())
}

/// Decodifica o corpo de uma resposta [`REPLY_ERR`].
///
/// # Errors
/// [`oidl_rt::Error::BadMessage`] para corpo fora do formato.
pub fn decode_error(body: &[u8]) -> oidl_rt::Result<SvcError> {
    let mut r = Reader::new(body, 1)?;
    let v = r.u8()?;
    r.finish()?;
    SvcError::from_u8(v).ok_or(oidl_rt::Error::BadMessage)
}

#[cfg(test)]
mod tests;
