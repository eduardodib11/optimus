//! Testes no host do backend de AMD-Vi, com uma unidade falsa que executa
//! os comandos do buffer.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::*;
use crate::acpi::ivrs;
use crate::mm::paging::{ENTRIES, Table, TableMemory};

#[derive(Default)]
struct Seen {
    regs: Vec<HashMap<usize, u64>>,
    tables: HashMap<u64, Box<Table>>,
    next: u64,
    /// Comandos executados (sem os `COMPLETION_WAIT`): unidade e opcode.
    done: Vec<(usize, u32, u64)>,
}

#[derive(Clone)]
struct Fake(Arc<Mutex<Seen>>);

impl Fake {
    fn new(units: usize) -> Self {
        let seen = Seen {
            regs: vec![HashMap::new(); units],
            next: 0x10_0000,
            ..Seen::default()
        };
        Self(Arc::new(Mutex::new(seen)))
    }

    fn reg(&self, u: usize, off: usize) -> u64 {
        self.0.lock().unwrap().regs[u]
            .get(&off)
            .copied()
            .unwrap_or(0)
    }

    fn word(&self, phys: u64) -> u64 {
        self.0.lock().unwrap().tables[&(phys & !0xfff)][((phys & 0xfff) / 8) as usize]
    }

    fn live(&self) -> usize {
        self.0.lock().unwrap().tables.len()
    }

    /// Executa os comandos de `head` a `tail` da unidade `u`.
    fn run(seen: &mut Seen, u: usize, tail: u64) {
        let base = seen.regs[u][&CMD_BUF] & ADDR;
        let mut head = seen.regs[u].get(&CMD_HEAD).copied().unwrap_or(0);
        while head != tail {
            let t = &seen.tables[&base];
            let (lo, hi) = (t[(head / 8) as usize], t[(head / 8) as usize + 1]);
            let op = (lo >> 60) as u32;
            if op == 1 {
                let addr = (lo & 0xffff_fff8) | (lo >> 32 & 0xf_ffff) << 32;
                seen.tables.get_mut(&(addr & !0xfff)).unwrap()[0] = hi;
            } else {
                seen.done.push((u, op, lo));
            }
            head = (head + 16) % 4096;
        }
        seen.regs[u].insert(CMD_HEAD, head);
    }
}

impl TableMemory for Fake {
    fn table(&mut self, phys: PhysAddr) -> &mut Table {
        let mut seen = self.0.lock().unwrap();
        let t: *mut Table = &raw mut **seen.tables.get_mut(&phys.0).expect("tabela desconhecida");
        // SAFETY: a caixa vive no mapa até `free_table`, e o backend só a
        // toca com a trava dele na mão, uma de cada vez.
        unsafe { &mut *t }
    }

    fn alloc_table(&mut self) -> Option<PhysAddr> {
        self.alloc_contiguous(0)
    }

    fn free_table(&mut self, phys: PhysAddr) {
        assert!(self.0.lock().unwrap().tables.remove(&phys.0).is_some());
    }
}

impl Hw for Fake {
    fn read32(&mut self, unit: usize, off: usize) -> u32 {
        self.reg(unit, off) as u32
    }

    fn read64(&mut self, unit: usize, off: usize) -> u64 {
        self.reg(unit, off)
    }

    fn write32(&mut self, unit: usize, off: usize, value: u32) {
        self.write64(unit, off, value.into());
    }

    fn write64(&mut self, unit: usize, off: usize, value: u64) {
        let mut seen = self.0.lock().unwrap();
        // Os três bits baixos do status se limpam escrevendo 1.
        let value = if off == STATUS {
            seen.regs[unit].get(&off).copied().unwrap_or(0) & !(value & 7)
        } else {
            value
        };
        seen.regs[unit].insert(off, value);
        let on = seen.regs[unit]
            .get(&CONTROL)
            .is_some_and(|c| c & CMD_BUF_EN != 0);
        if off == CMD_TAIL && on {
            Self::run(&mut seen, unit, value);
        }
    }

    fn flush(&mut self, _: PhysAddr, _: usize) {}

    fn alloc_contiguous(&mut self, order: u32) -> Option<PhysAddr> {
        let mut seen = self.0.lock().unwrap();
        let first = seen.next;
        for p in 0..1u64 << order {
            seen.tables.insert(first + p * 4096, Box::new([0; ENTRIES]));
        }
        seen.next += 4096 << order;
        Some(PhysAddr(first))
    }
}

fn ivrs_all(units: usize) -> Ivrs {
    let mut t = vec![0u8; 48];
    for u in 0..units {
        let mut b = vec![0u8; 24];
        b[0] = 0x10;
        b[8..16].copy_from_slice(&(0xfed8_0000u64 + u as u64 * 0x10_0000).to_le_bytes());
        b.extend([1, 0, 0, 0]);
        b[2..4].copy_from_slice(&28u16.to_le_bytes());
        t.extend(b);
    }
    ivrs::parse(&t).unwrap()
}

/// Uma unidade que cobre tudo e lista o IOAPIC 0 como 00:14.0.
fn with_ioapic() -> (Fake, AmdVi) {
    let mut t = vec![0u8; 48 + 24];
    t[48] = 0x10;
    t[48 + 2] = 36;
    t[48 + 8..48 + 16].copy_from_slice(&0xfed8_0000u64.to_le_bytes());
    t.extend([1, 0, 0, 0, 0x48, 0, 0, 0, 0, 0xa0, 0, 1]);
    let fake = Fake::new(1);
    let amd = AmdVi::new(Box::new(fake.clone()), ivrs::parse(&t).unwrap()).unwrap();
    (fake, amd)
}

/// Palavra de interrupções da entrada de `bdf`.
fn interrupts(fake: &Fake, bdf: u16) -> u64 {
    let base = fake.reg(0, DEV_TAB) & ADDR;
    fake.word(base + u64::from(bdf) * 32 + 16)
}

/// Entrada `vector` da tabela de interrupções em `table`.
fn irte(fake: &Fake, table: u64, vector: u8) -> u32 {
    let pair = fake.word(table + u64::from(vector) / 2 * 8);
    (pair >> (u32::from(vector) % 2 * 32)) as u32
}

fn one_unit() -> (Fake, AmdVi) {
    let fake = Fake::new(1);
    let amd = AmdVi::new(Box::new(fake.clone()), ivrs_all(1)).unwrap();
    (fake, amd)
}

fn no_quota() -> impl FnMut() -> Result<(), Error> {
    || Ok(())
}

/// Entrada bloqueada: a tabela vazia da unidade 0, domínio 0.
fn blocked_entry(fake: &Fake) -> (u64, u64) {
    let (lo, hi) = entry(fake, 0);
    assert_eq!(lo & !ADDR, VALID | TRANSLATE | 3 << 9 | IR | IW);
    let empty = lo & ADDR;
    assert!((0..512).all(|e| fake.word(empty + e * 8) == ABSENT));
    (lo, hi)
}

fn entry(fake: &Fake, bdf: u16) -> (u64, u64) {
    let base = fake.reg(0, DEV_TAB) & ADDR;
    let at = base + u64::from(bdf) * 32;
    (fake.word(at), fake.word(at + 8))
}

#[test]
fn liga_com_todo_dispositivo_bloqueado() {
    let (fake, amd) = one_unit();
    assert_eq!(amd.units(), 1);
    assert_eq!(fake.reg(0, DEV_TAB) & 0x1ff, 0x1ff);
    assert_eq!(
        fake.reg(0, CONTROL) & (IOMMU_EN | CMD_BUF_EN),
        IOMMU_EN | CMD_BUF_EN
    );
    let blocked = blocked_entry(&fake);
    for bdf in [0x18, 0xffff] {
        assert_eq!(entry(&fake, bdf), blocked);
    }
}

#[test]
fn attach_e_map_montam_as_tabelas() {
    let (fake, amd) = one_unit();
    let before = fake.live();
    let id = amd.create(&mut no_quota()).unwrap();
    amd.map(id, 0x40_2000, PhysAddr(0x1234_5000), true, &mut no_quota())
        .unwrap();
    amd.map(id, 0x40_3000, PhysAddr(0x1234_6000), false, &mut no_quota())
        .unwrap();
    amd.attach(id, 0x0018).unwrap();
    assert_eq!(amd.attach(id, 0x0018), Err(Error::Busy));
    let (lo, hi) = entry(&fake, 0x0018);
    assert_eq!(
        (lo & !ADDR, hi),
        (VALID | TRANSLATE | 3 << 9 | IR | IW, u64::from(id))
    );
    assert!(
        fake.0
            .lock()
            .unwrap()
            .done
            .contains(&(0, 2, 0x2000_0000_0000_0018))
    );
    // 0x40_2000: índices 0, 2 e 2; diretórios com o nível de baixo.
    let l3 = lo & ADDR;
    let l2 = fake.word(l3);
    let l1 = fake.word((l2 & ADDR) + 2 * 8);
    assert_eq!((l2 & 0xe00, l1 & 0xe00), (2 << 9, 1 << 9));
    let leaf = |i: u64| fake.word((l1 & ADDR) + i * 8);
    assert_eq!(leaf(2), 0x1234_5000 | IR | IW | PRESENT);
    assert_eq!(leaf(3), 0x1234_6000 | IR | PRESENT);
    // As entradas vagas são `ABSENT`, nunca zero (o QEMU só registra falta
    // numa entrada não nula).
    assert_eq!((leaf(4), fake.word(l3 + 8)), (ABSENT, ABSENT));
    // Desmapear tira a folha e invalida as páginas do domínio.
    let flushes = |f: &Fake| f.0.lock().unwrap().done.iter().filter(|d| d.1 == 3).count();
    amd.unmap(id, 0x40_2000, 1);
    assert_eq!(leaf(2), ABSENT);
    assert_eq!(flushes(&fake), 1);
    // Destruir bloqueia de novo e devolve as três tabelas.
    assert_eq!(amd.destroy(id), 3);
    assert_eq!(entry(&fake, 0x0018), blocked_entry(&fake));
    assert_eq!(fake.live(), before);
}

#[test]
fn detach_so_do_proprio_dominio() {
    let (fake, amd) = one_unit();
    let a = amd.create(&mut no_quota()).unwrap();
    let b = amd.create(&mut no_quota()).unwrap();
    amd.attach(a, 0x0100).unwrap();
    amd.detach(b, 0x0100);
    assert_eq!(entry(&fake, 0x0100).1, u64::from(a));
    amd.detach(a, 0x0100);
    assert_eq!(entry(&fake, 0x0100), blocked_entry(&fake));
}

#[test]
fn faltas_do_log_de_eventos() {
    let (fake, amd) = one_unit();
    {
        let mut seen = fake.0.lock().unwrap();
        let log = seen.regs[0][&EVT_LOG] & ADDR;
        let t = seen.tables.get_mut(&log).unwrap();
        // Falta de página de escrita do 00:03.0 e um evento de outro tipo.
        t[0] = 0x0018 | (2u64 << 28 | 1 << 21) << 32;
        t[1] = 0x40_2abc;
        t[2] = 1 << 60;
        seen.regs[0].insert(EVT_TAIL, 32);
    }
    let mut got = Vec::new();
    fake.0.lock().unwrap().regs[0].insert(STATUS, EVENT_LOG_INT | EVENT_LOG_RUN);
    assert_eq!(amd.faults(&mut |f| got.push(f)), 0);
    // `EventLogInt` limpo, o log continua ligado.
    assert_eq!(fake.reg(0, STATUS), EVENT_LOG_RUN);
    let fault = Fault {
        bdf: 0x0018,
        iova: 0x40_2000,
        reason: 2,
        write: true,
    };
    assert_eq!(got, [fault]);
    assert_eq!(fake.reg(0, EVT_HEAD), 32);
}

#[test]
fn recusas() {
    assert!(AmdVi::new(Box::new(Fake::new(0)), ivrs_all(0)).is_none());
    let (fake, amd) = one_unit();
    let live = fake.live();
    let mut deny = || Err(Error::QuotaExceeded);
    assert_eq!(amd.create(&mut deny), Err(Error::QuotaExceeded));
    assert_eq!(fake.live(), live);
    // Duas unidades: cada dispositivo na de `ALL` (a primeira).
    let fake = Fake::new(2);
    let amd = AmdVi::new(Box::new(fake.clone()), ivrs_all(2)).unwrap();
    let id = amd.create(&mut no_quota()).unwrap();
    amd.attach(id, 0x0018).unwrap();
    assert!(fake.0.lock().unwrap().done.iter().all(|d| d.0 == 0));
}

#[test]
fn interrupcao_e_transbordo_do_log() {
    let (fake, amd) = one_unit();
    assert_eq!(fake.reg(0, CONTROL) & EVENT_INT_EN, 0);
    amd.enable_fault_irq(0);
    let control = fake.reg(0, CONTROL);
    assert_eq!(
        control & (EVENT_INT_EN | EVENT_LOG_EN),
        EVENT_INT_EN | EVENT_LOG_EN
    );
    // Transbordo com uma falta ainda no log: ela sai, e o log volta vazio
    // e ligado, sem o bit de transbordo.
    {
        let mut seen = fake.0.lock().unwrap();
        let log = seen.regs[0][&EVT_LOG] & ADDR;
        let t = seen.tables.get_mut(&log).unwrap();
        t[2] = 0x0020 | (2u64 << 28) << 32;
        t[3] = 0x9000;
        let regs = &mut seen.regs[0];
        regs.insert(EVT_HEAD, 16);
        regs.insert(EVT_TAIL, 32);
        regs.insert(STATUS, EVENT_OVERFLOW | EVENT_LOG_INT);
    }
    let mut got = Vec::new();
    assert_eq!(amd.faults(&mut |f| got.push(f.bdf)), 1);
    assert_eq!(got, [0x0020]);
    assert_eq!((fake.reg(0, EVT_HEAD), fake.reg(0, EVT_TAIL)), (0, 0));
    assert_eq!(fake.reg(0, STATUS), 0);
    assert_eq!(fake.reg(0, CONTROL), control);
}

#[test]
fn funcao_da_iommu_e_do_kernel() {
    let (_, amd) = one_unit();
    // O IVHD de `ivrs_all` dá à IOMMU o BDF 00:00.0.
    assert_eq!(amd.functions(), [0]);
    assert!(amd.owns(0) && !amd.owns(0x18));
    let id = amd.create(&mut no_quota()).unwrap();
    assert_eq!(amd.attach(id, 0), Err(Error::AccessDenied));
}

#[test]
fn sem_ioapic_na_ivrs_nao_remapeia() {
    let (fake, amd) = one_unit();
    assert!(!amd.remapping());
    // `IV` = 0: a unidade deixa as interrupções passarem.
    assert_eq!(interrupts(&fake, 0x18), 0);
    assert_eq!(amd.remap(0x40, 0, Some(0x18)), Err(Error::NotSupported));
}

#[test]
fn remapeia_so_a_msi_do_dispositivo() {
    let (fake, amd) = with_ioapic();
    assert!(amd.remapping());
    // Toda entrada nasce com as interrupções barradas (`IV` = 1, `IntCtl` = 0).
    for bdf in [0, 0x18, 0xa0, 0xffff] {
        assert_eq!(interrupts(&fake, bdf), 1);
    }
    let dma = entry(&fake, 0x18);
    // O índice é o vetor, no dado; o endereço é o de sempre.
    assert_eq!(amd.remap(0x41, 3, Some(0x18)), Ok((0xfee0_3000, 0x41)));
    let word = interrupts(&fake, 0x18);
    // `IntCtl` = 2 (remapeia), 2^8 entradas, `IV`; nada passa direto.
    assert_eq!(word & !ADDR, 2 << 60 | 8 << 1 | 1);
    // `RemapEn`, destino 3 em modo físico, vetor 0x41, entrega fixa.
    assert_eq!(irte(&fake, word & ADDR, 0x41), 0x0041_0301);
    // Só essa entrada vale, e o DMA e os outros dispositivos não mudam.
    let valid = (0..=255).filter(|&v| irte(&fake, word & ADDR, v) != 0);
    assert_eq!(valid.collect::<Vec<_>>(), [0x41]);
    assert_eq!(entry(&fake, 0x18), dma);
    assert_eq!(interrupts(&fake, 0x20), 1);
    // As duas caches da unidade foram invalidadas, a da tabela por último.
    let done = fake.0.lock().unwrap().done.clone();
    assert_eq!(
        done,
        [(0, 2, 2 << 60 | 0x18), (0, 5, 5 << 60 | 0x18)],
        "INVALIDATE_DEVTAB_ENTRY e INVALIDATE_INTERRUPT_TABLE"
    );
    // O segundo vetor do mesmo dispositivo usa a mesma tabela.
    amd.remap(0x40, 3, Some(0x18)).unwrap();
    assert_eq!(interrupts(&fake, 0x18), word);
    assert_eq!(irte(&fake, word & ADDR, 0x40), 0x0040_0301);
    assert_eq!(irte(&fake, word & ADDR, 0x41), 0x0041_0301);
}

#[test]
fn vetor_reusado_sai_do_dono_antigo() {
    let (fake, amd) = with_ioapic();
    let before = fake.live();
    amd.remap(0x40, 0, Some(0x18)).unwrap();
    amd.remap(0x41, 0, Some(0x18)).unwrap();
    let old = interrupts(&fake, 0x18) & ADDR;
    // O vetor passa a outro dispositivo: o antigo não o dispara mais.
    amd.remap(0x40, 0, Some(0x20)).unwrap();
    assert_eq!(irte(&fake, old, 0x40), 0);
    assert_eq!(irte(&fake, old, 0x41), 0x0041_0001);
    assert_eq!(fake.live(), before + 2);
    // Sem nenhum vetor, o dispositivo volta a barrado e a tabela é solta.
    amd.remap(0x41, 0, Some(0x20)).unwrap();
    assert_eq!(interrupts(&fake, 0x18), 1);
    assert_eq!(fake.live(), before + 1);
    // A invalidação do dono antigo vem antes de o vetor voltar a valer.
    let done = fake.0.lock().unwrap().done.clone();
    let last = done.iter().rposition(|d| d.2 == 5 << 60 | 0x18).unwrap();
    assert_eq!(done[last - 1], (0, 2, 2 << 60 | 0x18));
    assert!(done[last + 1..].contains(&(0, 5, 5 << 60 | 0x20)));
}

#[test]
fn attach_e_detach_nao_mexem_nas_interrupcoes() {
    let (fake, amd) = with_ioapic();
    amd.remap(0x40, 0, Some(0x18)).unwrap();
    let word = interrupts(&fake, 0x18);
    let id = amd.create(&mut no_quota()).unwrap();
    amd.attach(id, 0x18).unwrap();
    assert_eq!(interrupts(&fake, 0x18), word);
    amd.detach(id, 0x18);
    assert_eq!(interrupts(&fake, 0x18), word);
}

#[test]
fn remapeamento_exige_dispositivo_conhecido() {
    let (_, amd) = with_ioapic();
    // A tabela é por dispositivo: sem a origem não há o que programar.
    assert_eq!(amd.remap(0x40, 0, None), Err(Error::NotSupported));
    // O IOAPIC, que não é uma função PCI, também tem tabela.
    assert!(amd.remap(0x40, 0, Some(0xa0)).is_ok());
}
