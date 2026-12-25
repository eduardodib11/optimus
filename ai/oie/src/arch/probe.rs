//! Só para o teste de isolamento do `utest` (T-823): segura um padrão nos YMM
//! enquanto outras threads usam os seus.
//!
//! Um bloco não pode deixar valor em YMM (ADR 0084, item 1), então a espera
//! acontece dentro dele: a thread só anda quando a outra anda, e com uma CPU
//! isso obriga o kernel a trocar de thread no meio do bloco.

use core::arch::asm;
use core::sync::atomic::AtomicU64;

use super::Avx2;

/// YMM0 a YMM15.
pub type Regs = [[u8; 32]; 16];

/// Carrega `regs` nos YMM e, por `rounds` voltas, grava a volta em `mine` e
/// espera `other` chegar nela, com até `spins` leituras por volta. No fim
/// grava os YMM em `regs`. Devolve se todas as voltas foram dadas.
#[must_use]
pub fn hold(
    _: Avx2,
    regs: &mut Regs,
    mine: &AtomicU64,
    other: &AtomicU64,
    rounds: u64,
    spins: u64,
) -> bool {
    let left: u64;
    // SAFETY: `Avx2` prova as extensões. Lê e grava só os 512 bytes de
    // `regs`, um empréstimo exclusivo, e os dois contadores atômicos,
    // alinhados, com `mov` de 64 bits, que no x86-64 é atômico e tem a ordem
    // de aquisição e liberação. Os registradores que escreve vão
    // declarados.
    unsafe {
        asm!(
            "vmovdqu ymm0, [{p}]", "vmovdqu ymm1, [{p} + 32]",
            "vmovdqu ymm2, [{p} + 64]", "vmovdqu ymm3, [{p} + 96]",
            "vmovdqu ymm4, [{p} + 128]", "vmovdqu ymm5, [{p} + 160]",
            "vmovdqu ymm6, [{p} + 192]", "vmovdqu ymm7, [{p} + 224]",
            "vmovdqu ymm8, [{p} + 256]", "vmovdqu ymm9, [{p} + 288]",
            "vmovdqu ymm10, [{p} + 320]", "vmovdqu ymm11, [{p} + 352]",
            "vmovdqu ymm12, [{p} + 384]", "vmovdqu ymm13, [{p} + 416]",
            "vmovdqu ymm14, [{p} + 448]", "vmovdqu ymm15, [{p} + 480]",
            "xor {round:e}, {round:e}",
            "mov {left}, {spins}",
            "2:",
            "cmp {round}, {rounds}",
            "je 5f",
            "inc {round}",
            "mov [{mine}], {round}",
            "mov {left}, {spins}",
            "3:",
            "cmp [{other}], {round}",
            "jae 2b",
            "pause",
            "dec {left}",
            "jnz 3b",
            "5:",
            "vmovdqu [{p}], ymm0", "vmovdqu [{p} + 32], ymm1",
            "vmovdqu [{p} + 64], ymm2", "vmovdqu [{p} + 96], ymm3",
            "vmovdqu [{p} + 128], ymm4", "vmovdqu [{p} + 160], ymm5",
            "vmovdqu [{p} + 192], ymm6", "vmovdqu [{p} + 224], ymm7",
            "vmovdqu [{p} + 256], ymm8", "vmovdqu [{p} + 288], ymm9",
            "vmovdqu [{p} + 320], ymm10", "vmovdqu [{p} + 352], ymm11",
            "vmovdqu [{p} + 384], ymm12", "vmovdqu [{p} + 416], ymm13",
            "vmovdqu [{p} + 448], ymm14", "vmovdqu [{p} + 480], ymm15",
            "vzeroupper",
            p = in(reg) regs.as_mut_ptr(),
            mine = in(reg) mine.as_ptr(),
            other = in(reg) other.as_ptr(),
            rounds = in(reg) rounds,
            spins = in(reg) spins,
            round = out(reg) _,
            left = out(reg) left,
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
            out("ymm4") _, out("ymm5") _, out("ymm6") _, out("ymm7") _,
            out("ymm8") _, out("ymm9") _, out("ymm10") _, out("ymm11") _,
            out("ymm12") _, out("ymm13") _, out("ymm14") _, out("ymm15") _,
            options(nostack),
        );
    }
    left != 0
}

/// Grava em `regs` o que está nos YMM desta thread.
pub fn read(_: Avx2, regs: &mut Regs) {
    // SAFETY: `Avx2` prova as extensões. Grava só os 512 bytes de `regs`, um
    // empréstimo exclusivo; o `vzeroupper` muda os YMM, declarados.
    unsafe {
        asm!(
            "vmovdqu [{p}], ymm0", "vmovdqu [{p} + 32], ymm1",
            "vmovdqu [{p} + 64], ymm2", "vmovdqu [{p} + 96], ymm3",
            "vmovdqu [{p} + 128], ymm4", "vmovdqu [{p} + 160], ymm5",
            "vmovdqu [{p} + 192], ymm6", "vmovdqu [{p} + 224], ymm7",
            "vmovdqu [{p} + 256], ymm8", "vmovdqu [{p} + 288], ymm9",
            "vmovdqu [{p} + 320], ymm10", "vmovdqu [{p} + 352], ymm11",
            "vmovdqu [{p} + 384], ymm12", "vmovdqu [{p} + 416], ymm13",
            "vmovdqu [{p} + 448], ymm14", "vmovdqu [{p} + 480], ymm15",
            "vzeroupper",
            p = in(reg) regs.as_mut_ptr(),
            out("ymm0") _, out("ymm1") _, out("ymm2") _, out("ymm3") _,
            out("ymm4") _, out("ymm5") _, out("ymm6") _, out("ymm7") _,
            out("ymm8") _, out("ymm9") _, out("ymm10") _, out("ymm11") _,
            out("ymm12") _, out("ymm13") _, out("ymm14") _, out("ymm15") _,
            options(nostack, preserves_flags),
        );
    }
}
