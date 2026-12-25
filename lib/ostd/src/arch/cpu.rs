//! Extensões da CPU que o código SIMD de usuário pode usar (ADR 0078,
//! item 5). O CPUID é lido uma vez e guardado: numa máquina virtual cada
//! `cpuid` sai para o hipervisor.

use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicU32, Ordering};

/// Bit de "já lido" em [`CACHE`].
const READ: u32 = 1 << 31;
const SSE2: u32 = 1 << 0;
const SSE3: u32 = 1 << 1;
const SSSE3: u32 = 1 << 2;
const SSE41: u32 = 1 << 3;
const SSE42: u32 = 1 << 4;
const AES: u32 = 1 << 5;
const PCLMULQDQ: u32 = 1 << 6;
/// CR4.OSXSAVE ligado e o XCR0 com x87 e SSE: `XGETBV` e `XRSTOR` valem.
const XSAVE: u32 = 1 << 7;
/// `XGETBV` com ECX = 1 (XINUSE) existe.
const XINUSE: u32 = 1 << 8;
/// Com [`XSAVE`], o XCR0 também tem o componente AVX.
const AVX_STATE: u32 = 1 << 9;

static CACHE: AtomicU32 = AtomicU32::new(0);

/// Extensões desta CPU, lidas uma vez por processo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Features(u32);

impl Features {
    /// SSE2.
    #[must_use]
    pub fn sse2(self) -> bool {
        self.0 & SSE2 != 0
    }
    /// SSE3.
    #[must_use]
    pub fn sse3(self) -> bool {
        self.0 & SSE3 != 0
    }
    /// SSSE3.
    #[must_use]
    pub fn ssse3(self) -> bool {
        self.0 & SSSE3 != 0
    }
    /// SSE4.1.
    #[must_use]
    pub fn sse41(self) -> bool {
        self.0 & SSE41 != 0
    }
    /// SSE4.2.
    #[must_use]
    pub fn sse42(self) -> bool {
        self.0 & SSE42 != 0
    }
    /// AES-NI.
    #[must_use]
    pub fn aes(self) -> bool {
        self.0 & AES != 0
    }
    /// PCLMULQDQ.
    #[must_use]
    pub fn pclmulqdq(self) -> bool {
        self.0 & PCLMULQDQ != 0
    }
    /// O kernel ligou XSAVE (CR4.OSXSAVE e SSE no XCR0).
    #[must_use]
    pub fn xsave(self) -> bool {
        self.0 & XSAVE != 0
    }
    /// O kernel ligou o componente AVX do XCR0: os YMM existem e são salvos.
    #[must_use]
    pub fn avx_state(self) -> bool {
        self.0 & AVX_STATE != 0
    }
    /// A CPU informa o XINUSE (`XGETBV` com ECX = 1).
    #[must_use]
    pub fn xinuse(self) -> bool {
        self.0 & XINUSE != 0
    }
}

/// As extensões desta CPU.
#[must_use]
pub fn features() -> Features {
    let cached = CACHE.load(Ordering::Relaxed);
    if cached & READ != 0 {
        return Features(cached);
    }
    let bits = probe() | READ;
    CACHE.store(bits, Ordering::Relaxed);
    Features(bits)
}

/// Lê o CPUID (folhas 1 e 0xd) e o XCR0.
fn probe() -> u32 {
    let leaf1 = __cpuid(1);
    let (c, d) = (leaf1.ecx, leaf1.edx);
    let bit = |reg: u32, n: u32, flag: u32| if (reg >> n) & 1 == 1 { flag } else { 0 };
    let mut bits = bit(d, 26, SSE2)
        | bit(c, 0, SSE3)
        | bit(c, 9, SSSE3)
        | bit(c, 19, SSE41)
        | bit(c, 20, SSE42)
        | bit(c, 25, AES)
        | bit(c, 1, PCLMULQDQ);
    // CPUID.1:ECX.OSXSAVE espelha o CR4.OSXSAVE que o kernel ligou.
    if (c >> 27) & 1 == 1 && xgetbv(0) & 0b11 == 0b11 {
        bits |= XSAVE;
        if xgetbv(0) & 0b100 != 0 {
            bits |= AVX_STATE;
        }
        if __cpuid(0).eax >= 0xd && (core::arch::x86_64::__cpuid_count(0xd, 1).eax >> 2) & 1 == 1 {
            bits |= XINUSE;
        }
    }
    bits
}

/// `XGETBV`: o XCR0 com `ecx = 0`, o XINUSE com `ecx = 1`. Só com
/// CR4.OSXSAVE ligado (e, para `ecx = 1`, com a folha 0xd anunciando).
fn xgetbv(ecx: u32) -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: quem chama conferiu CPUID.1:ECX.OSXSAVE (e a folha 0xd para
    // `ecx = 1`); `XGETBV` roda no anel 3, só lê o registrador pedido e
    // não toca a memória nem as flags.
    unsafe {
        asm!("xgetbv", in("ecx") ecx, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    (u64::from(hi) << 32) | u64::from(lo)
}

/// Componentes do estado de FPU/SIMD desta thread fora do estado inicial
/// (XINUSE). `None` se a CPU não informa. No QEMU TCG o valor diz "tudo em
/// uso" sempre, porque o emulador não rastreia o XINUSE.
#[must_use]
pub fn xinuse() -> Option<u64> {
    features().xinuse().then(|| xgetbv(1))
}
