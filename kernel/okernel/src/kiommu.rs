//! IOMMU no boot (ADR 0044, item 1; T-403): lê a DMAR (VT-d) ou a IVRS
//! (AMD-Vi), mapeia os registradores de cada unidade e instala o backend em
//! [`okernel::dma`]. Sem nenhuma das duas, nada é instalado e o `kroot` avisa
//! "isolamento de DMA ausente".

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ptr;

use kabi::Error;
use okernel::acpi::{dmar, ivrs};
use okernel::dma::amdvi::AmdVi;
use okernel::dma::vtd::{Fault, Hw, VtD};
use okernel::mm::PhysAddr;
use okernel::mm::paging::{Table, TableMemory};
use okernel::sync::{LockClass, SpinLock};

use crate::arch::x86_64::cpu;
use crate::kmem::{self, DirectMap};
use crate::{bootinfo, ktime};

mod tests;
pub use tests::TESTS;

/// O backend instalado, para ler as faltas.
#[derive(Clone, Copy)]
enum Unit {
    Vtd(&'static VtD),
    Amd(&'static AmdVi),
}

static UNIT: SpinLock<Option<Unit>> = SpinLock::with_class(LockClass::Diagnostic, None);

/// `source-id` de cada IOAPIC, pelo id, como a DMAR ou a IVRS os lista
/// (`0xffff_ffff`: não listado).
static IOAPIC_SOURCES: [core::sync::atomic::AtomicU32; 256] =
    [const { core::sync::atomic::AtomicU32::new(0xffff_ffff) }; 256];

/// Guarda o `source-id` de cada IOAPIC que a tabela lista.
fn set_ioapic_sources(source: impl Fn(u8) -> Option<u16>) {
    for (id, slot) in (0u8..=255).zip(&IOAPIC_SOURCES) {
        if let Some(sid) = source(id) {
            slot.store(u32::from(sid), core::sync::atomic::Ordering::Relaxed);
        }
    }
}

/// `source-id` do IOAPIC `id` para o remapeamento de interrupções (ADR
/// 0049, item 7).
fn ioapic_source(id: u8) -> Option<u16> {
    let v = IOAPIC_SOURCES[usize::from(id)].load(core::sync::atomic::Ordering::Relaxed);
    u16::try_from(v).ok()
}

/// Registradores das unidades (endereço virtual sem cache de cada uma) e as
/// tabelas, no mapa direto. As tabelas da IOMMU são só do backend, que as
/// toca com a trava dele: nenhuma é tabela de CPU guardada por `KERNEL_PT`.
struct Regs(Vec<u64>, DirectMap, usize);

impl Regs {
    fn at(&self, unit: usize, off: usize) -> u64 {
        assert!(off < self.2, "iommu: registrador fora das páginas mapeadas");
        self.0[unit] + off as u64
    }
}

impl TableMemory for Regs {
    fn table(&mut self, phys: PhysAddr) -> &mut Table {
        self.1.table(phys)
    }

    fn alloc_table(&mut self) -> Option<PhysAddr> {
        self.1.alloc_table()
    }

    fn free_table(&mut self, phys: PhysAddr) {
        self.1.free_table(phys);
    }
}

// SAFETY (os quatro acessos): `at` cai nas duas páginas de registradores da
// unidade, mapeadas sem cache por `kmem::mmio` em `init`; os deslocamentos
// do VT-d são alinhados à largura do acesso.
impl Hw for Regs {
    fn read32(&mut self, unit: usize, off: usize) -> u32 {
        // SAFETY: ver acima.
        unsafe { ptr::read_volatile(self.at(unit, off) as *const u32) }
    }

    fn read64(&mut self, unit: usize, off: usize) -> u64 {
        // SAFETY: ver acima.
        unsafe { ptr::read_volatile(self.at(unit, off) as *const u64) }
    }

    fn write32(&mut self, unit: usize, off: usize, value: u32) {
        // SAFETY: ver acima.
        unsafe { ptr::write_volatile(self.at(unit, off) as *mut u32, value) }
    }

    fn write64(&mut self, unit: usize, off: usize, value: u64) {
        // SAFETY: ver acima.
        unsafe { ptr::write_volatile(self.at(unit, off) as *mut u64, value) }
    }

    fn flush(&mut self, phys: PhysAddr, len: usize) {
        cpu::clflush(kmem::direct(phys), len);
    }

    fn alloc_contiguous(&mut self, order: u32) -> Option<PhysAddr> {
        let first = kmem::alloc_frames(order as usize)?;
        for p in 0..1u64 << order {
            self.1.table(PhysAddr(first.0 + p * 4096)).fill(0);
        }
        Some(first)
    }
}

/// Mapeia `pages` páginas de registradores de cada unidade em `bases`.
fn map_units(bases: impl Iterator<Item = u64>, pages: u64) -> Option<Regs> {
    let mut regs = Regs(Vec::new(), DirectMap, usize::try_from(pages * 0x1000).ok()?);
    for base in bases {
        let mut virt = None;
        for p in 0..pages {
            let Ok(v) = kmem::mmio(base + p * 0x1000) else {
                warn!("okernel: IOMMU em {base:#x} não mapeou");
                return None;
            };
            virt.get_or_insert(v);
        }
        regs.0.push(virt?);
    }
    Some(regs)
}

/// Liga a IOMMU: VT-d se houver DMAR, senão AMD-Vi se houver IVRS. Chamar
/// uma vez, no boot, antes do `kroot`.
pub fn init() {
    let Some(rsdp) = bootinfo::get().and_then(kabi::boot::BootInfo::acpi_rsdp) else {
        return;
    };
    if let Ok(table) = dmar::read(&mut ktime::DirectRead, rsdp) {
        // Duas páginas: os registradores de IOTLB e de falta podem passar
        // da primeira.
        let Some(regs) = map_units(table.units().iter().map(|u| u.base), 2) else {
            return;
        };
        let units = table.units().len();
        set_ioapic_sources(|id| table.ioapic_source(id));
        let Some(vtd) = VtD::new(Box::new(regs), table) else {
            warn!("okernel: VT-d sem formato de tabela aceito ({units} unidades)");
            return;
        };
        let vtd: &'static VtD = Box::leak(Box::new(vtd));
        *UNIT.lock() = Some(Unit::Vtd(vtd));
        okernel::dma::install(vtd);
        let (units, levels) = vtd.shape();
        info!("okernel: VT-d ligado: {units} unidade(s), tabelas de {levels} níveis");
        if vtd.remapping() {
            info!("okernel: remapeamento de interrupções ligado");
        }
        // Faltas por interrupção, entregues ao BSP. Sem remapeamento de
        // interrupção o destino tem 8 bits.
        if let Some(dest) = crate::ksmp::apic_id(0).and_then(|d| u8::try_from(d).ok()) {
            let address = 0xfee0_0000 | u64::from(dest) << 12;
            vtd.enable_fault_irq(
                address,
                u32::from(crate::arch::x86_64::apic::IOMMU_FAULT_VECTOR),
            );
        }
    } else if let Ok(table) = ivrs::read(&mut ktime::DirectRead, rsdp) {
        // Três páginas: cabeças e caudas dos anéis ficam em 0x2000.
        let Some(regs) = map_units(table.units().iter().map(|u| u.base), 3) else {
            return;
        };
        set_ioapic_sources(|id| table.ioapic_source(id));
        let Some(amd) = AmdVi::new(Box::new(regs), table) else {
            warn!("okernel: AMD-Vi sem memória para as tabelas");
            return;
        };
        let amd: &'static AmdVi = Box::leak(Box::new(amd));
        *UNIT.lock() = Some(Unit::Amd(amd));
        okernel::dma::install(amd);
        info!("okernel: AMD-Vi ligado: {} unidade(s)", amd.units());
        if amd.remapping() {
            info!("okernel: remapeamento de interrupções ligado");
        } else {
            warn!("okernel: IVRS sem IOAPIC: AMD-Vi sem remapeamento de interrupções");
        }
        // Faltas por interrupção (ADR 0055, item 1): a MSI de cada função
        // da IOMMU, pela ECAM, vai ao BSP. Sem ela o kernel continua
        // tickless e não lê o log por prazo (item 4).
        let ecam = okernel::acpi::mcfg(&mut ktime::DirectRead, rsdp).ok();
        let dest = crate::ksmp::apic_id(0).and_then(|d| u8::try_from(d).ok());
        for (unit, bdf) in amd.functions().into_iter().enumerate() {
            let programmed = ecam
                .zip(dest)
                .is_some_and(|(e, dest)| amd_msi(e.base, bdf, dest));
            if programmed {
                amd.enable_fault_irq(unit);
            } else {
                warn!("okernel: AMD-Vi sem interrupção de falta: contenção de DMA ausente");
            }
        }
    }
}

/// Programa a MSI da função `bdf` da IOMMU AMD (ADR 0055, item 1), pelo
/// espaço de configuração dela na ECAM em `ecam`: destino `dest`, vetor
/// [`IOMMU_FAULT_VECTOR`](crate::arch::x86_64::apic::IOMMU_FAULT_VECTOR),
/// fixo e por borda. A IOMMU não remapeia as próprias interrupções: a
/// mensagem vai direta (item 5). `false` se a função não tem MSI ou a página não mapeou.
#[allow(
    clippy::cast_possible_truncation,
    reason = "deslocamentos de capability têm 8 bits"
)]
fn amd_msi(ecam: u64, bdf: u16, dest: u8) -> bool {
    let Ok(cfg) = kmem::mmio_shared(ecam + (u64::from(bdf) << 12)) else {
        return false;
    };
    let reg = |off: u8| (cfg + u64::from(off & 0xfc)) as *mut u32;
    // SAFETY: `cfg` é a página de configuração da função, mapeada sem cache
    // por `mmio_shared`; os deslocamentos ficam nela, alinhados a 4 bytes.
    let read = |off: u8| unsafe { ptr::read_volatile(reg(off)) };
    // SAFETY: como acima; só se escrevem o comando e a capability de MSI.
    let write = |off: u8, v: u32| unsafe { ptr::write_volatile(reg(off), v) };
    // Lista de capabilities (status, bit 4), com teto contra laço.
    let mut at = if read(0x04) & 1 << 20 != 0 {
        read(0x34) as u8 & 0xfc
    } else {
        0
    };
    let mut msi = None;
    for _ in 0..48 {
        if at == 0 {
            break;
        }
        let head = read(at);
        if head as u8 == 5 {
            msi = Some((at, head));
            break;
        }
        at = (head >> 8) as u8 & 0xfc;
    }
    let Some((at, head)) = msi else {
        return false;
    };
    let address = 0xfee0_0000 | u32::from(dest) << 12;
    let vector = u32::from(crate::arch::x86_64::apic::IOMMU_FAULT_VECTOR);
    write(at + 4, address);
    // Bit 23: endereço de 64 bits; o dado vem depois da parte alta.
    if head & 1 << 23 != 0 {
        write(at + 8, 0);
        write(at + 12, vector);
    } else {
        write(at + 8, vector);
    }
    // Um vetor só (MME = 0) e MSI ligada; bus master para a escrita dela.
    write(at, (head & !(7 << 20)) | 1 << 16);
    write(0x04, read(0x04) & 0xffff | 1 << 2);
    true
}

/// `bdf` é a função PCI de uma IOMMU, que é do kernel: nada de MSI,
/// `DmaDomain` ou driver para ela (ADR 0055, item 3).
pub fn owns(bdf: u16) -> bool {
    let unit = *UNIT.lock();
    matches!(unit, Some(Unit::Amd(a)) if a.owns(bdf))
}

/// A IOMMU ligada: `"VT-d"`, `"AMD-Vi"` ou nenhuma.
pub fn kind() -> Option<&'static str> {
    Some(match (*UNIT.lock())? {
        Unit::Vtd(_) => "VT-d",
        Unit::Amd(_) => "AMD-Vi",
    })
}

/// Entrada de remapeamento do vetor `vector` de MSI (ADR 0044, item 6): o
/// endereço e o dado que `source` escreve. `None` sem remapeamento.
///
/// # Errors
///
/// Os de [`AmdVi::remap`]: a tabela do AMD-Vi é por dispositivo.
pub fn remap_msi(vector: u8, dest: u8, source: Option<u16>) -> Result<Option<(u64, u64)>, Error> {
    // A trava de `UNIT` sai antes: a tabela fica sob a trava do backend.
    let unit = *UNIT.lock();
    match unit {
        Some(Unit::Vtd(v)) => Ok(v.remap(vector, dest, source).map(|address| (address, 0))),
        Some(Unit::Amd(a)) if a.remapping() => a.remap(vector, dest, source).map(Some),
        _ => Ok(None),
    }
}

/// Metade alta da entrada do IOAPIC de id `id` no formato remapeável do
/// VT-d: bit 48 e o índice a partir do 49.
const REMAPPABLE: u32 = 1 << 16;

/// Entrada de remapeamento do vetor `vector` para o IOAPIC de id `id` (ADR
/// 0049, item 7): a metade alta da entrada de redirecionamento, que leva o
/// vetor na metade baixa. `None` sem remapeamento.
///
/// # Errors
///
/// [`Error::NotSupported`] sem o `source-id` do IOAPIC na DMAR ou na IVRS;
/// os de [`remap_msi`].
pub fn remap_ioapic(id: u8, vector: u8, dest: u8) -> Result<Option<u32>, Error> {
    if !remap_msi_on() {
        return Ok(None);
    }
    let source = ioapic_source(id).ok_or(Error::NotSupported)?;
    remap_msi(vector, dest, Some(source))?;
    let unit = *UNIT.lock();
    Ok(Some(match unit {
        Some(Unit::Vtd(_)) => REMAPPABLE | u32::from(vector) << 17,
        // No AMD-Vi o índice é o vetor da metade baixa.
        _ => u32::from(dest) << 24,
    }))
}

/// O remapeamento de interrupções está ligado.
pub fn remap_msi_on() -> bool {
    let unit = *UNIT.lock();
    match unit {
        Some(Unit::Vtd(v)) => v.remapping(),
        Some(Unit::Amd(a)) => a.remapping(),
        None => false,
    }
}

/// Faltas lidas pelo tratador da interrupção, para o aceite (ADR 0055,
/// item 7).
pub static FAULT_IRQS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// Instante (`ktime`) em que o tratador entrou pela última vez.
pub static FAULT_IRQ_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Tratador da interrupção de falta: registra as faltas no log.
pub fn on_fault_irq() {
    FAULT_IRQ_AT.store(ktime::now_ns(), core::sync::atomic::Ordering::Relaxed);
    // `faults` roda sob a trava da IOMMU (nível 5): os BDFs saem dela e só
    // depois cada um sinaliza a ligação do domínio dele (ADR 0051, item 1).
    // Faltas além do teto ficam só no log.
    let mut seen = [0u16; 16];
    let mut n = 0;
    faults(&mut |f| {
        FAULT_IRQS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if n < seen.len() && !seen[..n].contains(&f.bdf) {
            seen[n] = f.bdf;
            n += 1;
        }
    });
    for &bdf in &seen[..n] {
        if let Some((ntfy, bits)) = okernel::dma::fault_binding(bdf)
            && let Some((thread, word)) = ntfy.signal(bits)
        {
            crate::kthread::wake(thread, word);
        }
    }
}

/// Lê e limpa as faltas de DMA; cada uma vira um registro no log (ADR
/// 0044, item 4) e é passada a `out`.
pub fn faults(out: &mut dyn FnMut(Fault)) {
    let Some(unit) = *UNIT.lock() else {
        return;
    };
    let mut log = |f: Fault| {
        warn!(
            "okernel: falta de DMA: dev={:02x}:{:02x}.{} iova={:#x} motivo={:#x} {}",
            f.bdf >> 8,
            (f.bdf >> 3) & 31,
            f.bdf & 7,
            f.iova,
            f.reason,
            if f.write { "escrita" } else { "leitura" }
        );
        out(f);
    };
    match unit {
        Unit::Vtd(u) => u.faults(&mut log),
        Unit::Amd(u) => {
            if u.faults(&mut log) > 0 {
                // ADR 0055, item 2: as faltas perdidas só ficam contadas.
                let n = OVERFLOWS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
                warn!("okernel: log de eventos do AMD-Vi transbordou ({n}ª vez)");
            }
        }
    }
}

/// Transbordos do log de eventos do AMD-Vi.
pub static OVERFLOWS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
