//! Partida de um driver casado (ADR 0042, item 4; ADR 0043, item 4; ADR
//! 0044, item 3): o `devmgr` cria os recursos do nó com a cota de
//! dispositivo, programa o que só o espaço de configuração faz (MSI, bus
//! master) e os manda ao `svcmgr`, que os entrega ao driver.
//!
//! O driver recebe, no descritor, com `kind` 3 e o hash do nome:
//!
//! - `barN`: o `MemoryObject` de MMIO de cada BAR de memória;
//! - `irq0`...: um `Interrupt` por vetor, já programado na função: até
//!   [`MAX_VECTORS`] entradas de MSI-X, quando existe, senão o vetor MSI;
//! - `dma`: uma cópia só com `MAP` do `DmaDomain` ligado ao BDF;
//! - `cfg`: uma cópia só de leitura dos primeiros 256 bytes do espaço de
//!   configuração da função, tirada na partida (o driver não tem a janela
//!   ECAM; é daqui que ele lê, por exemplo, as capabilities do virtio);
//! - `ioN`: a `IoPortRange` de cada faixa de portas de um nó legado, e as
//!   IRQs ISA dele como `irqN` (ADR 0049, item 8).
//!
//! O `devmgr` fica com as originais (o domínio com `BIND`). Revogá-las tira
//! os recursos do driver (item 5).

use alloc::format;
use alloc::vec::Vec;

use odev::wire::Resources;
use ostd::kabi::vm::WRITE;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

/// Onde o espaço de configuração da função fica mapeado.
const CONFIG_VA: u64 = 0x20_0000_0000;
/// Onde a tabela de MSI-X fica mapeada enquanto o `devmgr` a programa.
const TABLE_VA: u64 = 0x20_0010_0000;
/// Onde a cópia do espaço de configuração fica mapeada enquanto é escrita.
const SNAPSHOT_VA: u64 = 0x20_0020_0000;
/// Onde fica o barramento que [`endpoints`] está lendo.
const BUS_VA: u64 = 0x20_1000_0000;
/// Bytes de configuração de um barramento (32 dispositivos × 8 funções ×
/// 4 KiB).
const BUS_BYTES: u64 = 1 << 20;
/// Bytes copiados do espaço de configuração.
const SNAPSHOT_BYTES: usize = 256;
/// Vetores de MSI-X por função.
const MAX_VECTORS: usize = 8;
/// Registrador de comando: memória, bus master e `INTx` desligado.
const COMMAND: u16 = 0x04;
const MEMORY_ENABLE: u32 = 1 << 1;
const BUS_MASTER: u32 = 1 << 2;
const INTX_DISABLE: u32 = 1 << 10;

/// Hash de um nome de recurso (o mesmo do descritor).
pub fn name_hash(text: &str) -> u32 {
    let h = optcrypt::blake3::hash(text.as_bytes());
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O endereço da função `bdf`, do formato de `Resources` para o do `opci`.
fn address(bdf: u16) -> opci::Bdf {
    let [bus, devfn] = bdf.to_be_bytes();
    opci::Bdf {
        bus,
        dev: devfn >> 3,
        func: devfn & 7,
    }
}

/// A janela ECAM inteira, com um barramento mapeado de cada vez, só para
/// leitura do cabeçalho. Um barramento fora da janela não mapeia e lê como
/// ausente.
struct Buses {
    ecam: Handle,
    current: Option<(u8, Option<Mapping>)>,
}

impl opci::Config for Buses {
    fn read(&mut self, bdf: opci::Bdf, offset: u16) -> u32 {
        if self.current.as_ref().is_none_or(|(b, _)| *b != bdf.bus) {
            // Solta o anterior antes: os dois usam o mesmo endereço.
            self.current = None;
            let at = u64::from(bdf.bus) * BUS_BYTES;
            let map = Mapping::new_at(SELF, self.ecam, BUS_VA, at, BUS_BYTES, WRITE).ok();
            self.current = Some((bdf.bus, map));
        }
        let within = bdf.ecam_offset() & (BUS_BYTES - 1);
        let at = usize::try_from(within).unwrap_or(usize::MAX) + usize::from(offset & 0xFFC);
        self.current
            .as_ref()
            .and_then(|(_, m)| m.as_ref())
            .and_then(|m| m.read32(at))
            .unwrap_or(u32::MAX)
    }

    /// Só [`opci::endpoints`] usa esta janela, e ele não grava.
    fn write(&mut self, _: opci::Bdf, _: u16, _: u32) {}
}

/// As funções de ponta que existem na máquina ([`opci::endpoints`]). A lista
/// não depende dos nós publicados: um `devmgr` reiniciado não os recebe de
/// novo (T-856).
pub fn endpoints(ecam: Handle) -> Vec<u16> {
    let mut cfg = Buses {
        ecam,
        current: None,
    };
    let mut out = Vec::new();
    opci::endpoints(&mut cfg, u8::MAX, |f| {
        out.push(u16::from_be_bytes([f.bus, f.dev << 3 | f.func]));
    });
    out
}

/// A função `bdf` está com o bus master ligado.
pub fn bus_master(ecam: Handle, bdf: u16) -> bool {
    use opci::Config;
    Function::open(ecam, bdf).is_ok_and(|mut f| {
        let at = f.bdf;
        f.read(at, COMMAND) & BUS_MASTER != 0
    })
}

/// O espaço de configuração de uma função só, pela janela ECAM.
struct Function {
    bdf: opci::Bdf,
    map: Mapping,
}

impl Function {
    fn open(ecam: Handle, bdf: u16) -> Result<Self, Error> {
        let bdf = address(bdf);
        let map = Mapping::new_at(SELF, ecam, CONFIG_VA, bdf.ecam_offset(), 4096, WRITE)?;
        Ok(Self { bdf, map })
    }
}

impl opci::Config for Function {
    fn read(&mut self, bdf: opci::Bdf, offset: u16) -> u32 {
        if bdf != self.bdf {
            return u32::MAX;
        }
        self.map
            .read32(usize::from(offset & 0xFFC))
            .unwrap_or(u32::MAX)
    }

    fn write(&mut self, bdf: opci::Bdf, offset: u16, value: u32) {
        if bdf == self.bdf {
            self.map.write32(usize::from(offset & 0xFFC), value);
        }
    }
}

/// Pino de interrupção (`INTERRUPT_PIN`, registrador `0x3D`) da função
/// `bdf`: 0 sem `INTx`, 1 a 4 para INTA a INTD.
#[allow(clippy::cast_possible_truncation, reason = "o pino é um byte")]
pub fn interrupt_pin(ecam: Handle, bdf: u16) -> Option<u8> {
    use opci::Config;
    let mut f = Function::open(ecam, bdf).ok()?;
    let at = f.bdf;
    Some(((f.read(at, 0x3C) >> 8) & 0xFF) as u8)
}

/// Desliga o DMA da função `bdf` antes de o domínio dela morrer (T-750). O
/// driver pode ter sido morto sem resetar o dispositivo, que segue
/// consultando as filas: sem isto, cada consulta sem domínio é uma falta.
pub fn stop_dma(ecam: Handle, bdf: u16) {
    let idle = Function::open(ecam, bdf).map(|mut f| {
        let at = f.bdf;
        opci::stop_dma(&mut f, at)
    });
    if idle != Ok(true) {
        ostd::debug::print_fmt(format_args!(
            "devmgr: {:02x}:{:02x}.{}: DMA não parou: {idle:?}",
            bdf >> 8,
            (bdf >> 3) & 0x1f,
            bdf & 7
        ));
    }
}

/// Programa a capability MSI em `at` com um vetor (sem múltiplas
/// mensagens) e a liga.
#[allow(
    clippy::cast_possible_truncation,
    reason = "o endereço vai em duas metades de 32 bits"
)]
fn program_msi(f: &mut Function, at: u16, address: u64, data: u32) {
    use opci::Config;
    let bdf = f.bdf;
    let head = f.read(bdf, at);
    let control = head >> 16;
    let wide = control & (1 << 7) != 0;
    f.write(bdf, at + 4, address as u32);
    let data_at = if wide {
        f.write(bdf, at + 8, (address >> 32) as u32);
        at + 12
    } else {
        at + 8
    };
    f.write(bdf, data_at, data & 0xFFFF);
    // Enable (bit 0) e MME = 0 (um vetor).
    let control = (control & !0x70) | 1;
    f.write(bdf, at, (head & 0xFFFF) | control << 16);
}

/// Liga o MSI-X com a função mascarada, escreve uma entrada da tabela por
/// vetor (desmascarada) e tira a máscara da função. As entradas além de
/// `vectors` ficam mascaradas, como o reset as deixa.
#[allow(
    clippy::cast_possible_truncation,
    reason = "o endereço vai em duas metades de 32 bits"
)]
fn program_msix(
    f: &mut Function,
    x: opci::Msix,
    table: Handle,
    vectors: &[ostd::dev::Msi],
) -> Result<(), Error> {
    use opci::Config;
    let bdf = f.bdf;
    let head = f.read(bdf, x.at);
    let enable_masked = (head & 0xFFFF) | (1 << 31) | (1 << 30);
    f.write(bdf, x.at, enable_masked);
    let start = u64::from(x.table.offset);
    let page = start & !0xFFF;
    let end = start + 16 * vectors.len() as u64;
    let len = (end - page).next_multiple_of(4096);
    let mut map = Mapping::new_at(SELF, table, TABLE_VA, page, len, WRITE)?;
    let base = usize::try_from(start - page).map_err(|_| Error::InvalidArgument)?;
    for (i, m) in vectors.iter().enumerate() {
        let at = base + i * 16;
        map.write32(at, m.address as u32);
        map.write32(at + 4, (m.address >> 32) as u32);
        map.write32(at + 8, m.data);
        map.write32(at + 12, 0);
    }
    drop(map);
    f.write(bdf, x.at, (head & 0xFFFF) | (1 << 31));
    Ok(())
}

/// Os recursos de um driver em vida: as capabilities originais do
/// `devmgr`.
pub struct Bound {
    /// Id do driver no `svcmgr`.
    pub driver: u32,
    /// Originais (revogar tira as cópias do driver).
    pub originals: Vec<Handle>,
    /// Recursos do nó, para partir o driver de novo (ADR 0051, item 4).
    pub res: Resources,
    /// O `DmaDomain` original (com `BIND`), se o nó é PCI: a contenção
    /// desliga o dispositivo dele (ADR 0051, item 3).
    pub domain: Option<Handle>,
    /// Número da partida: 0 na primeira, e a cópia `dma` leva o `badge`
    /// `partida + 1` (item 5).
    pub generation: u32,
}

/// Bit que a falta de DMA do driver `driver` sinaliza (ADR 0051, item 2).
#[must_use]
pub const fn fault_bit(driver: u32) -> u64 {
    1 << (driver % 64)
}

/// Cria os recursos do nó, liga a função (se for PCI) e parte o driver
/// `driver`.
///
/// # Errors
///
/// Os do kernel; `NotSupported` para nó PCI sem a janela ECAM. Os recursos
/// já criados são apagados.
pub fn start(
    s: &mut Session,
    device: Handle,
    ecam: Option<Handle>,
    faults: Handle,
    driver: u32,
    res: &Resources,
    generation: u32,
) -> Result<Bound, Error> {
    let mut originals = Vec::new();
    let plan = Plan { faults, generation };
    let r = build(s, device, ecam, driver, res, &plan, &mut originals);
    match r {
        Ok(()) => Ok(Bound {
            driver,
            domain: domain_of(&originals, res),
            originals,
            res: *res,
            generation,
        }),
        Err(e) => {
            for h in originals {
                let _ = ostd::cap::delete(h);
            }
            Err(e)
        }
    }
}

/// O domínio entre as originais: o primeiro `DmaDomain` (só nós PCI têm).
fn domain_of(originals: &[Handle], res: &Resources) -> Option<Handle> {
    res.bdf?;
    originals
        .iter()
        .copied()
        .find(|&h| ostd::cap::info(h).is_ok_and(|i| i.object_type == ObjectType::DmaDomain))
}

/// O que muda de uma partida para outra (ADR 0051).
struct Plan {
    /// Notificação das faltas de DMA, ligada ao domínio.
    faults: Handle,
    generation: u32,
}

/// O que vai ao driver: capability e hash do nome.
type Give = Vec<(Handle, u32)>;

fn build(
    s: &mut Session,
    device: Handle,
    ecam: Option<Handle>,
    driver: u32,
    res: &Resources,
    plan: &Plan,
    originals: &mut Vec<Handle>,
) -> Result<(), Error> {
    let mut give = Give::new();
    let mut bars = [None; 6];
    for (i, bar) in res.bars.iter().enumerate() {
        if let Some(b) = bar.filter(|b| !b.io) {
            let h = ostd::dev::mmio(device, b.base, b.size)?;
            originals.push(h);
            bars[i] = Some(h);
            give.push((h, name_hash(&format!("bar{i}"))));
        }
    }
    let mut irqs = 0;
    if let Some(bdf) = res.bdf {
        let ecam = ecam.ok_or(Error::NotSupported)?;
        let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
        irqs = pci(
            device,
            quota,
            ecam,
            (bdf, driver),
            res,
            plan,
            &bars,
            originals,
            &mut give,
        )?;
    }
    // Nó legado (ADR 0049, item 8): portas de E/S e IRQs ISA.
    for (i, p) in res.ports.iter().flatten().enumerate() {
        let h = ostd::port::create(device, p.base, p.count)?;
        originals.push(h);
        give.push((h, name_hash(&format!("io{i}"))));
    }
    for (i, irq) in res.irqs.iter().flatten().enumerate() {
        let h = ostd::dev::isa_irq(device, *irq)?;
        originals.push(h);
        give.push((h, name_hash(&format!("irq{}", irqs + i))));
    }
    let started = hand_over(s, driver, &give);
    // O bus master já está ligado, e quem chama vai apagar o domínio.
    if let (Err(_), Some(ecam), Some(bdf)) = (&started, ecam, res.bdf) {
        stop_dma(ecam, bdf);
    }
    started
}

/// Entrega os recursos ao `svcmgr` e parte o driver.
fn hand_over(s: &mut Session, driver: u32, give: &Give) -> Result<(), Error> {
    for chunk in give.chunks(osvc::MAX_MSG_CAPS) {
        s.driver_give(driver, chunk)?;
    }
    s.driver_start(driver)
}

/// Copia o começo do espaço de configuração para um `MemoryObject` do
/// `devmgr` e devolve uma cópia dele só de leitura.
fn snapshot(f: &mut Function, quota: Handle, originals: &mut Vec<Handle>) -> Result<Handle, Error> {
    use opci::Config;
    let object = ostd::cap::create(quota, ObjectType::MemoryObject, 4096)?;
    originals.push(object);
    let mut map = Mapping::new(SELF, object, SNAPSHOT_VA, 4096, WRITE)?;
    let bdf = f.bdf;
    for off in (0..SNAPSHOT_BYTES).step_by(4) {
        let word = f.read(bdf, u16::try_from(off).map_err(|_| Error::InvalidArgument)?);
        map.write32(off, word);
    }
    drop(map);
    let read_only = ostd::cap::mint(object, Rights::MAP | Rights::READ, 0, None)?;
    originals.push(read_only);
    Ok(read_only)
}

/// A parte PCI: `DmaDomain` ligado ao BDF, MSI-X ou MSI programados e bus
/// master. Devolve quantos `irqN` entregou.
#[allow(clippy::too_many_arguments, reason = "o estado da partida em curso")]
fn pci(
    device: Handle,
    quota: Handle,
    ecam: Handle,
    (bdf, driver): (u16, u32),
    res: &Resources,
    plan: &Plan,
    bars: &[Option<Handle>; 6],
    originals: &mut Vec<Handle>,
    give: &mut Give,
) -> Result<usize, Error> {
    let domain = ostd::cap::create(device, ObjectType::DmaDomain, 0)?;
    originals.push(domain);
    ostd::dev::dma_bind(domain, bdf, true)?;
    // Cada falta de DMA do dispositivo sinaliza o bit do driver (ADR 0051,
    // itens 1 e 2).
    ostd::cap::bind_notify(domain, plan.faults, fault_bit(driver))?;
    let badge = u64::from(plan.generation) + 1;
    let map_only = ostd::cap::mint(domain, Rights::MAP, badge, None)?;
    originals.push(map_only);
    give.push((map_only, name_hash("dma")));
    let mut f = Function::open(ecam, bdf)?;
    let fbdf = f.bdf;
    give.push((snapshot(&mut f, quota, originals)?, name_hash("cfg")));
    let caps = opci::probe(&mut f, fbdf)
        .map(|p| p.caps)
        .unwrap_or_default();
    let mut command = MEMORY_ENABLE | BUS_MASTER;
    let mut irqs = 0;
    if let Some(x) = caps.msix {
        // MSI-X primeiro, quando existe (virtio moderno só tem ele).
        let table = bars
            .get(usize::from(x.table.bar))
            .copied()
            .flatten()
            .ok_or(Error::InvalidArgument)?;
        let count = usize::from(x.entries).min(MAX_VECTORS);
        let mut vectors = Vec::with_capacity(count);
        for _ in 0..count {
            let m = ostd::dev::msi(device, bdf)?;
            originals.push(m.irq);
            vectors.push(m);
        }
        program_msix(&mut f, x, table, &vectors)?;
        for (i, m) in vectors.iter().enumerate() {
            give.push((m.irq, name_hash(&format!("irq{i}"))));
        }
        irqs = count;
        command |= INTX_DISABLE;
    } else if let Some(at) = caps.msi.filter(|_| res.msi) {
        let m = ostd::dev::msi(device, bdf)?;
        originals.push(m.irq);
        program_msi(&mut f, at, m.address, m.data);
        give.push((m.irq, name_hash("irq0")));
        irqs = 1;
        command |= INTX_DISABLE;
    }
    // Bus master só agora, com o domínio já ligado (ADR 0043, item 4).
    let old = opci::Config::read(&mut f, fbdf, COMMAND);
    opci::Config::write(&mut f, fbdf, COMMAND, (old & 0xFFFF) | command);
    Ok(irqs)
}
