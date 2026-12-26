//! Kernels em blocos `asm!` (ADR 0084, itens 1 e 2). Único lugar da crate
//! com `unsafe` e com assembly.
//!
//! # Unsafe
//!
//! O teto de usos está em `unsafe-allowlist.toml`. As invariantes:
//!
//! - As funções de [`avx2`] pedem um [`Avx2`], que só [`Avx2::detect`] cria,
//!   depois de conferir no CPUID e no XCR0 que a CPU e o kernel têm as
//!   extensões. As de [`sse2`] usam só o que toda CPU x86-64 tem.
//! - O número de voltas de cada bloco sai do menor dos tamanhos recebidos,
//!   calculado em código seguro antes dele: nenhum bloco lê nem grava fora
//!   dos empréstimos, seja qual for o conteúdo dos vetores.
//! - Os dados entram e saem pela memória. Cada bloco faz uma operação
//!   inteira, declara como destruídos todos os registradores SIMD que
//!   escreve, não usa a pilha e não altera o MXCSR.
//! - Todo bloco com YMM termina em `vzeroupper`, que o `cargo xtask check`
//!   confere.
//!
//! Os produtos quantizados, e os de `F16` em SSE2, pedem à CPU os pesos de 2 KiB adiante
//! (`prefetcht0`): sem isso a leitura da memória cai a um terço
//! (`docs/bench/2026-12-24-oie-kernels.md`). O endereço pode passar do fim da
//! matriz; `prefetcht0` não falta nem muda nada além do cache.
//!
//! A equipe de threads de [`pool`] também tem `unsafe`, com as invariantes na
//! documentação do módulo.
//!
//! Os pesos vêm de um arquivo e podem ter qualquer valor: as somas inteiras
//! cabem nos registradores com qualquer byte de peso, porque a ativação fica
//! entre -127 e 127 (veja [`crate::quant::Q8K`]).
#![allow(unsafe_code)]

/// Passa as escalas e os mínimos de 6 bits de um bloco `K` (12 bytes em
/// `[{w} + 4]`) para um byte cada: escalas em `rax`, mínimos em `rcx`.
/// Destrói `rdx` e `r8` a `r10`. É a conta de `quant::unpack_scales`, quatro
/// valores por vez.
macro_rules! unpack_scales {
    () => {
        concat!(
            "mov eax, [{w} + 4]\n",
            "mov ecx, [{w} + 8]\n",
            "mov edx, [{w} + 12]\n",
            "mov r8d, eax\n",
            "mov r9d, ecx\n",
            "shr r8d, 2\n",
            "shr r9d, 2\n",
            "and r8d, 0x30303030\n",
            "and r9d, 0x30303030\n",
            "and eax, 0x3f3f3f3f\n",
            "and ecx, 0x3f3f3f3f\n",
            "mov r10d, edx\n",
            "shr r10d, 4\n",
            "and edx, 0x0f0f0f0f\n",
            "and r10d, 0x0f0f0f0f\n",
            "or r8d, edx\n",
            "or r9d, r10d\n",
            "shl r8, 32\n",
            "shl r9, 32\n",
            "or rax, r8\n",
            "or rcx, r9\n",
        )
    };
}

// Depois da macro, que os dois módulos usam.
pub mod avx2;
mod cpu;
pub mod pool;
pub mod probe;
pub mod sse2;

pub use cpu::Avx2;
