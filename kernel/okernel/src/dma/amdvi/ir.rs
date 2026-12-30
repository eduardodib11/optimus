//! Remapeamento de interrupções do AMD-Vi (ADR 0044, item 6; T-909).
//!
//! No AMD-Vi a tabela de remapeamento é de cada dispositivo, apontada pela
//! terceira palavra da entrada dele na tabela de dispositivos. É isso que
//! prende a MSI à origem: um dispositivo só alcança os vetores da própria
//! tabela. Sem tabela, toda interrupção dele é barrada (`IV` = 1 com
//! `IntCtl` = 0), e NMI, INIT e `ExtINT` nunca passam.
//!
//! A tabela tem 256 entradas de 32 bits e o índice, que vem no dado da MSI,
//! é o próprio vetor do `Interrupt`, como no VT-d. A mensagem fica igual à
//! de compatibilidade, mas o destino e o vetor saem da tabela: os que o
//! dispositivo escreve no endereço são ignorados.
//!
//! O IOAPIC entra pelo `source-id` da entrada especial da IVRS. Se a IVRS
//! não lista nenhum (o QEMU com `intremap=off`, ou firmware com defeito), o
//! remapeamento fica desligado, como no Linux.

use alloc::boxed::Box;

use kabi::Error;

use super::{ADDR, Inner, dte};
use crate::mm::PhysAddr;

/// Interrupções do dispositivo sujeitas à IOMMU.
const VALID: u64 = 1;
/// `IntTabLen`: 2^8 entradas.
const LEN_256: u64 = 8 << 1;
/// `IntCtl` = 2: interrupções fixas passam pela tabela.
const REMAP: u64 = 2 << 60;
const INVALIDATE_TABLE: u32 = 5 << 28;

/// Terceira palavra da entrada de um dispositivo sem tabela.
pub(super) const BLOCKED: u64 = VALID;

/// Dispositivo que tem a entrada de cada vetor.
pub(super) type Owners = Box<[Option<u16>; 256]>;

/// Entrada do vetor `vector`: entrega fixa, por borda, ao APIC `dest` em
/// modo físico.
fn irte(vector: u8, dest: u8) -> u32 {
    1 | u32::from(dest) << 8 | u32::from(vector) << 16
}

impl Inner {
    /// Dá o vetor `vector` a `bdf`, entregue ao APIC `dest`. O dono antigo
    /// do vetor o perde antes.
    pub(super) fn route(&mut self, vector: u8, dest: u8, bdf: u16) -> Result<(), Error> {
        let u = self
            .ivrs
            .interrupt_unit(bdf)
            .ok_or(Error::InvalidArgument)?;
        let old = self.interrupt_table(u, bdf);
        let table = match old {
            Some(t) => t,
            None => self.hw.alloc_table().ok_or(Error::QuotaExceeded)?,
        };
        let owners = self.owners.as_mut().ok_or(Error::NotSupported)?;
        let before = owners[usize::from(vector)].replace(bdf);
        if let Some(prev) = before.filter(|&p| p != bdf) {
            self.revoke(vector, prev);
        }
        self.set_irte(table, vector, irte(vector, dest));
        if old.is_none() {
            let (page, e) = dte(&self.units[u], bdf);
            self.hw.table(page)[e + 2] = table.0 | REMAP | LEN_256 | VALID;
            self.invalidate_dte(u, bdf);
        }
        self.invalidate_interrupts(u, bdf);
        Ok(())
    }

    /// Tira o vetor de `bdf`, que já não é o dono dele; sem mais nenhum, o
    /// dispositivo volta a barrado e a tabela dele é solta.
    fn revoke(&mut self, vector: u8, bdf: u16) {
        let Some(u) = self.ivrs.interrupt_unit(bdf) else {
            return;
        };
        let Some(table) = self.interrupt_table(u, bdf) else {
            return;
        };
        self.set_irte(table, vector, 0);
        let used = self.owners.iter().any(|o| o.contains(&Some(bdf)));
        if !used {
            let (page, e) = dte(&self.units[u], bdf);
            self.hw.table(page)[e + 2] = BLOCKED;
            self.invalidate_dte(u, bdf);
        }
        self.invalidate_interrupts(u, bdf);
        if !used {
            // Só depois de a unidade esquecer a tabela.
            self.hw.free_table(table);
        }
    }

    /// Tabela de interrupções de `bdf`, se ele tem uma.
    fn interrupt_table(&mut self, u: usize, bdf: u16) -> Option<PhysAddr> {
        let (page, e) = dte(&self.units[u], bdf);
        let table = self.hw.table(page)[e + 2] & ADDR;
        (table != 0).then_some(PhysAddr(table))
    }

    /// Troca a entrada `vector` de `table`; a vizinha da mesma palavra fica
    /// como está.
    fn set_irte(&mut self, table: PhysAddr, vector: u8, value: u32) {
        let shift = u32::from(vector % 2) * 32;
        let pair = &mut self.hw.table(table)[usize::from(vector / 2)];
        *pair = *pair & !(0xffff_ffff << shift) | u64::from(value) << shift;
    }

    /// `INVALIDATE_INTERRUPT_TABLE` de `bdf`, esperado.
    fn invalidate_interrupts(&mut self, u: usize, bdf: u16) {
        self.command(u, [u32::from(bdf), INVALIDATE_TABLE, 0, 0]);
        self.wait(u);
    }
}
