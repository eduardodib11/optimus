//! Estado SIMD da thread: a volta ao estado inicial depois de um bloco SIMD
//! (ADR 0078, item 6) e o acesso direto aos XMM para os testes de
//! isolamento (item 7).
//!
//! Os processos do sistema são soft-float: o compilador nunca usa os XMM.
//! Só os blocos `asm!` dos caminhos que a ADR 0078 permite os escrevem, e
//! cada um declara os que escreve.

use core::arch::asm;

use super::cpu;

/// MXCSR do estado inicial (todas as exceções mascaradas).
const MXCSR_INIT: u32 = 0x1f80;
/// Área legada (512 bytes), cabeçalho do XSAVE (64) e as metades altas dos
/// YMM (256), que na forma padrão vêm logo depois do cabeçalho.
const AREA_BYTES: usize = 832;
/// Deslocamento do MXCSR na área legada.
const MXCSR_AT: usize = 24;
/// Componente SSE no RFBM do `XRSTOR`.
const RFBM_SSE: u32 = 1 << 1;
/// Componente AVX no RFBM do `XRSTOR`.
const RFBM_AVX: u32 = 1 << 2;

/// Área de `XRSTOR` com o estado inicial: `XSTATE_BV` e `XCOMP_BV` zerados
/// (forma padrão) e o MXCSR padrão, que o `XRSTOR` carrega da memória
/// quando o SSE está no RFBM.
#[repr(C, align(64))]
struct InitArea([u8; AREA_BYTES]);

static INIT_AREA: InitArea = {
    let mut area = [0u8; AREA_BYTES];
    let mxcsr = MXCSR_INIT.to_le_bytes();
    let mut i = 0;
    while i < 4 {
        area[MXCSR_AT + i] = mxcsr[i];
        i += 1;
    }
    InitArea(area)
};

/// Devolve os XMM, os YMM e o MXCSR desta thread ao estado inicial: apaga
/// dos registradores o que o bloco SIMD deixou (chave expandida, texto em
/// claro) e, com XSAVE, zera o XINUSE do SSE e do AVX, o que deixa a troca
/// de thread de novo sem `XSAVEOPT` nem `XRSTOR` (ADR 0058, item 1).
///
/// Chame ao fim de cada operação inteira (um registro TLS, um setor, um
/// quadro, um token do `oie`). Na cripto é obrigatório (ADR 0078, item 6;
/// ADR 0084, item 3).
pub fn simd_reset() {
    let cpu = cpu::features();
    if cpu.xsave() {
        let avx = if cpu.avx_state() { RFBM_AVX } else { 0 };
        // SAFETY: CR4.OSXSAVE, SSE e AVX no XCR0 conferidos por `features`;
        // `INIT_AREA` é estática, alinhada a 64, com cabeçalho válido
        // (forma padrão, bits reservados zerados) e MXCSR sem bits
        // reservados. Com RFBM = SSE (e AVX) e `XSTATE_BV` zerado, o
        // `XRSTOR` põe os XMM (e as metades altas dos YMM) no estado
        // inicial, zero, e carrega o MXCSR padrão; não toca x87 nem a
        // memória além de ler a área. Os 16 XMM vão declarados como
        // destruídos, e o compilador os trata como o mesmo registrador que
        // o YMM.
        unsafe {
            asm!(
                "xrstor64 [{area}]",
                area = in(reg) INIT_AREA.0.as_ptr(),
                in("eax") RFBM_SSE | avx,
                in("edx") 0u32,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
                options(nostack, readonly, preserves_flags),
            );
        }
    } else {
        // SAFETY: `pxor` de cada XMM consigo mesmo zera o registrador;
        // não toca a memória, a pilha, as flags nem o MXCSR, que os
        // blocos SIMD nunca alteram (ADR 0078, item 4). Os 16 XMM vão
        // declarados como destruídos.
        unsafe {
            asm!(
                "pxor xmm0, xmm0", "pxor xmm1, xmm1", "pxor xmm2, xmm2", "pxor xmm3, xmm3",
                "pxor xmm4, xmm4", "pxor xmm5, xmm5", "pxor xmm6, xmm6", "pxor xmm7, xmm7",
                "pxor xmm8, xmm8", "pxor xmm9, xmm9", "pxor xmm10, xmm10", "pxor xmm11, xmm11",
                "pxor xmm12, xmm12", "pxor xmm13, xmm13", "pxor xmm14, xmm14", "pxor xmm15, xmm15",
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
                options(nomem, nostack, preserves_flags),
            );
        }
    }
}

/// Só para os testes de isolamento: carrega `regs` em XMM0 a XMM15.
///
/// Quebra de propósito a regra de "nenhum valor fica num XMM entre dois
/// blocos" (ADR 0078, item 3): o teste deixa o padrão nos registradores,
/// cede a CPU e confere com [`xmm_read`] que ele voltou intacto.
#[doc(hidden)]
pub fn xmm_write(regs: &[[u8; 16]; 16]) {
    // SAFETY: lê 256 bytes de `regs` (um empréstimo válido) com `movdqu`,
    // sem exigência de alinhamento; os 16 XMM vão declarados como
    // destruídos; não usa a pilha nem as flags.
    unsafe {
        asm!(
            "movdqu xmm0, [{p}]", "movdqu xmm1, [{p} + 16]",
            "movdqu xmm2, [{p} + 32]", "movdqu xmm3, [{p} + 48]",
            "movdqu xmm4, [{p} + 64]", "movdqu xmm5, [{p} + 80]",
            "movdqu xmm6, [{p} + 96]", "movdqu xmm7, [{p} + 112]",
            "movdqu xmm8, [{p} + 128]", "movdqu xmm9, [{p} + 144]",
            "movdqu xmm10, [{p} + 160]", "movdqu xmm11, [{p} + 176]",
            "movdqu xmm12, [{p} + 192]", "movdqu xmm13, [{p} + 208]",
            "movdqu xmm14, [{p} + 224]", "movdqu xmm15, [{p} + 240]",
            p = in(reg) regs.as_ptr(),
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
            out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
            out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
            options(nostack, readonly, preserves_flags),
        );
    }
}

/// Só para os testes de isolamento: grava XMM0 a XMM15 em `regs`.
#[doc(hidden)]
pub fn xmm_read(regs: &mut [[u8; 16]; 16]) {
    // SAFETY: grava 256 bytes em `regs` (empréstimo exclusivo válido) com
    // `movdqu`, sem exigência de alinhamento; só lê os XMM, que o
    // compilador deste alvo soft-float nunca usa; não usa a pilha nem as
    // flags.
    unsafe {
        asm!(
            "movdqu [{p}], xmm0", "movdqu [{p} + 16], xmm1",
            "movdqu [{p} + 32], xmm2", "movdqu [{p} + 48], xmm3",
            "movdqu [{p} + 64], xmm4", "movdqu [{p} + 80], xmm5",
            "movdqu [{p} + 96], xmm6", "movdqu [{p} + 112], xmm7",
            "movdqu [{p} + 128], xmm8", "movdqu [{p} + 144], xmm9",
            "movdqu [{p} + 160], xmm10", "movdqu [{p} + 176], xmm11",
            "movdqu [{p} + 192], xmm12", "movdqu [{p} + 208], xmm13",
            "movdqu [{p} + 224], xmm14", "movdqu [{p} + 240], xmm15",
            p = in(reg) regs.as_mut_ptr(),
            options(nostack, preserves_flags),
        );
    }
}
