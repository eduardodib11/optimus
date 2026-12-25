//! Extensões que os kernels usam, lidas do CPUID e do XCR0.
//!
//! É uma leitura à parte da de `ostd::arch::cpu` porque a `oie` também roda
//! nos testes do host, sem o `ostd`.

use core::arch::asm;
use core::arch::x86_64::{__cpuid, __cpuid_count};

/// Prova de que a CPU tem AVX2, FMA e F16C e de que o kernel salva o estado
/// do AVX.
#[derive(Clone, Copy, Debug)]
pub struct Avx2(());

impl Avx2 {
    /// Confere a CPU. Cada `cpuid` sai para o hipervisor numa máquina
    /// virtual: chame uma vez, na partida.
    #[must_use]
    pub fn detect() -> Option<Self> {
        const FMA: u32 = 1 << 12;
        const OSXSAVE: u32 = 1 << 27;
        const AVX: u32 = 1 << 28;
        const F16C: u32 = 1 << 29;
        const AVX2: u32 = 1 << 5;
        /// Componentes SSE e AVX do XCR0.
        const STATE: u32 = 0b110;
        let need = FMA | OSXSAVE | AVX | F16C;
        let has = __cpuid(1).ecx & need == need
            && xcr0() & STATE == STATE
            && __cpuid(0).eax >= 7
            && __cpuid_count(7, 0).ebx & AVX2 != 0;
        has.then_some(Self(()))
    }
}

/// Metade baixa do XCR0. Só com CPUID.1:ECX.OSXSAVE.
fn xcr0() -> u32 {
    let low: u32;
    // SAFETY: quem chama conferiu CPUID.1:ECX.OSXSAVE; `XGETBV` com
    // ECX = 0 roda no anel 3 e só lê o XCR0, sem memória nem flags.
    unsafe {
        asm!("xgetbv", in("ecx") 0u32, out("eax") low, out("edx") _, options(nomem, nostack, preserves_flags));
    }
    low
}
