//! AES-256 e GHASH por AES-NI e PCLMULQDQ, em blocos `asm!` (ADR 0078).
//! Veja as invariantes em [`super`].
//!
//! Cada bloco faz uma operação inteira: os dados entram e saem pela
//! memória, nenhum valor fica num XMM de um bloco para o outro, e todo XMM
//! escrito vai declarado como destruído. As chaves de rodada ficam
//! alinhadas a 16 bytes ([`Keys`]), porque `aesenc` e `pxor` com operando
//! de memória exigem o alinhamento na codificação legada.

use core::arch::asm;
use core::arch::x86_64::__cpuid;
use core::sync::atomic::{AtomicU8, Ordering};

use crate::secret::wipe;

/// Chaves de rodada (15 de 16 bytes) e a subchave do GHASH com os bytes em
/// ordem invertida, como o GHASH em registrador a usa.
#[repr(C, align(16))]
pub struct Keys {
    rk: [[u8; 16]; 15],
    hr: [u8; 16],
}

impl Drop for Keys {
    fn drop(&mut self) {
        for k in &mut self.rk {
            wipe(k);
        }
        wipe(&mut self.hr);
    }
}

/// Máscara do `pshufb` que inverte os 16 bytes.
static REVERSE: [u8; 16] = [15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0];

/// Bits de [`CPU`]: lido, extensões presentes, XSAVE ligado.
const READ: u8 = 1;
const EXTS: u8 = 2;
const XSAVE: u8 = 4;
static CPU: AtomicU8 = AtomicU8::new(0);

/// CPUID lido uma vez (numa máquina virtual cada `cpuid` sai para o
/// hipervisor).
fn cpu() -> u8 {
    let c = CPU.load(Ordering::Relaxed);
    if c & READ != 0 {
        return c;
    }
    let r = __cpuid(1);
    let (ecx, edx) = (r.ecx, r.edx);
    let mut bits = READ;
    // AES-NI, PCLMULQDQ, SSSE3 e SSE2.
    if (ecx >> 25) & 1 == 1 && (ecx >> 1) & 1 == 1 && (ecx >> 9) & 1 == 1 && (edx >> 26) & 1 == 1 {
        bits |= EXTS;
    }
    // CPUID.1:ECX.OSXSAVE espelha o CR4.OSXSAVE; o XCR0 precisa de x87 e SSE.
    if (ecx >> 27) & 1 == 1 && xcr0() & 0b11 == 0b11 {
        bits |= XSAVE;
    }
    CPU.store(bits, Ordering::Relaxed);
    bits
}

/// XCR0, por `XGETBV`. Só com CPUID.1:ECX.OSXSAVE.
fn xcr0() -> u64 {
    let (lo, hi): (u32, u32);
    // SAFETY: quem chama conferiu CPUID.1:ECX.OSXSAVE; `XGETBV` com
    // ECX = 0 roda no anel 3 e só lê o XCR0, sem memória nem flags.
    unsafe {
        asm!("xgetbv", in("ecx") 0u32, out("eax") lo, out("edx") hi, options(nomem, nostack, preserves_flags));
    }
    (u64::from(hi) << 32) | u64::from(lo)
}

/// A CPU tem AES-NI, PCLMULQDQ, SSE2 e SSSE3?
#[must_use]
pub fn supported() -> bool {
    cpu() & EXTS != 0
}

/// MXCSR do estado inicial e área de `XRSTOR` com `XSTATE_BV` zerado.
const MXCSR_INIT: u32 = 0x1f80;
#[repr(C, align(64))]
struct InitArea([u8; 576]);
static INIT_AREA: InitArea = {
    let mut area = [0u8; 576];
    let m = MXCSR_INIT.to_le_bytes();
    area[24] = m[0];
    area[25] = m[1];
    area[26] = m[2];
    area[27] = m[3];
    InitArea(area)
};

/// Devolve os XMM ao estado inicial ao fim de cada operação (ADR 0078,
/// item 6): apaga a chave e o texto dos registradores e, com XSAVE, zera
/// o XINUSE do SSE. É o mesmo que `ostd::arch::simd_reset`, repetido aqui
/// porque a `optcrypt` não depende do `ostd` (roda também no host).
fn reset() {
    if cpu() & XSAVE != 0 {
        // SAFETY: CR4.OSXSAVE e SSE no XCR0 conferidos por `cpu()`;
        // `INIT_AREA` é estática, alinhada a 64, na forma padrão, com
        // cabeçalho zerado e MXCSR válido. RFBM = SSE: os XMM vão ao estado
        // inicial e o MXCSR ao padrão; nada além de ler a área.
        unsafe {
            asm!(
                "xrstor64 [{area}]",
                area = in(reg) INIT_AREA.0.as_ptr(),
                in("eax") 2u32,
                in("edx") 0u32,
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                out("xmm8") _, out("xmm9") _, out("xmm10") _, out("xmm11") _,
                out("xmm12") _, out("xmm13") _, out("xmm14") _, out("xmm15") _,
                options(nostack, readonly, preserves_flags),
            );
        }
    } else {
        // SAFETY: `pxor` de cada XMM que esta crate usa consigo mesmo; sem
        // memória, pilha, flags nem MXCSR.
        unsafe {
            asm!(
                "pxor xmm0, xmm0", "pxor xmm1, xmm1", "pxor xmm2, xmm2", "pxor xmm3, xmm3",
                "pxor xmm4, xmm4", "pxor xmm5, xmm5", "pxor xmm6, xmm6", "pxor xmm7, xmm7",
                "pxor xmm8, xmm8", "pxor xmm9, xmm9", "pxor xmm15, xmm15",
                out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
                out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
                out("xmm8") _, out("xmm9") _, out("xmm15") _,
                options(nomem, nostack, preserves_flags),
            );
        }
    }
}

/// As 13 rodadas do meio e a última sobre `xmm0`, com as chaves em `{k}`.
macro_rules! rounds {
    () => {
        concat!(
            "aesenc xmm0, [{k} + 16]\n",
            "aesenc xmm0, [{k} + 32]\n",
            "aesenc xmm0, [{k} + 48]\n",
            "aesenc xmm0, [{k} + 64]\n",
            "aesenc xmm0, [{k} + 80]\n",
            "aesenc xmm0, [{k} + 96]\n",
            "aesenc xmm0, [{k} + 112]\n",
            "aesenc xmm0, [{k} + 128]\n",
            "aesenc xmm0, [{k} + 144]\n",
            "aesenc xmm0, [{k} + 160]\n",
            "aesenc xmm0, [{k} + 176]\n",
            "aesenc xmm0, [{k} + 192]\n",
            "aesenc xmm0, [{k} + 208]\n",
            "aesenclast xmm0, [{k} + 224]",
        )
    };
}

/// Uma etapa da expansão da AES-256: `rk[i] = f(rk[i-2], assist(rk[i-1]))`,
/// com a palavra `sh` do `aeskeygenassist` (0xff nas pares, com `rcon`;
/// 0xaa nas ímpares, com `rcon` zero).
macro_rules! key_step {
    ($rk:expr, $i:literal, $rcon:literal, $sh:literal) => {
        // SAFETY: `$rk` é `&mut [[u8; 16]; 15]` e `$i` vai de 2 a 14, então
        // os três acessos de 16 bytes ficam dentro dele (`movdqu` não exige
        // alinhamento); AES-NI conferido por `supported()` antes de
        // `expand_inner`; xmm0 a xmm2 declarados; sem pilha.
        unsafe {
            asm!(
                "movdqu xmm0, [{p} + {a}]",
                "movdqu xmm1, [{p} + {b}]",
                "aeskeygenassist xmm1, xmm1, {rc}",
                "pshufd xmm1, xmm1, {sh}",
                "movdqa xmm2, xmm0",
                "pslldq xmm2, 4",
                "pxor xmm0, xmm2",
                "pslldq xmm2, 4",
                "pxor xmm0, xmm2",
                "pslldq xmm2, 4",
                "pxor xmm0, xmm2",
                "pxor xmm0, xmm1",
                "movdqu [{p} + {c}], xmm0",
                p = in(reg) $rk.as_mut_ptr(),
                a = const ($i - 2) * 16,
                b = const ($i - 1) * 16,
                c = const $i * 16,
                rc = const $rcon,
                sh = const $sh,
                out("xmm0") _, out("xmm1") _, out("xmm2") _,
                options(nostack, preserves_flags),
            );
        }
    };
}

/// Cifra um bloco: `out = AES-256(rk, inp)`.
fn enc_block(rk: &[[u8; 16]; 15], inp: &[u8; 16], out: &mut [u8; 16]) {
    // SAFETY: lê 16 bytes de `inp` e grava 16 em `out` (`movdqu`); lê as
    // 15 chaves de `rk`, que está em `Keys` (alinhado a 16) ou no início
    // de um `Keys` em construção, como `aesenc` com memória exige; AES-NI
    // conferido antes de existir um `Keys`; só xmm0; sem pilha.
    unsafe {
        asm!(
            "movdqu xmm0, [{i}]",
            "pxor xmm0, [{k}]",
            rounds!(),
            "movdqu [{o}], xmm0",
            i = in(reg) inp.as_ptr(),
            o = in(reg) out.as_mut_ptr(),
            k = in(reg) rk.as_ptr(),
            out("xmm0") _,
            options(nostack, preserves_flags),
        );
    }
}

/// Expande `key` e calcula a subchave do GHASH.
fn expand_inner(key: &[u8; 32]) -> Keys {
    let mut keys = Keys {
        rk: [[0; 16]; 15],
        hr: [0; 16],
    };
    keys.rk[0].copy_from_slice(&key[..16]);
    keys.rk[1].copy_from_slice(&key[16..]);
    let rk = &mut keys.rk;
    key_step!(rk, 2, 0x01, 0xff);
    key_step!(rk, 3, 0, 0xaa);
    key_step!(rk, 4, 0x02, 0xff);
    key_step!(rk, 5, 0, 0xaa);
    key_step!(rk, 6, 0x04, 0xff);
    key_step!(rk, 7, 0, 0xaa);
    key_step!(rk, 8, 0x08, 0xff);
    key_step!(rk, 9, 0, 0xaa);
    key_step!(rk, 10, 0x10, 0xff);
    key_step!(rk, 11, 0, 0xaa);
    key_step!(rk, 12, 0x20, 0xff);
    key_step!(rk, 13, 0, 0xaa);
    key_step!(rk, 14, 0x40, 0xff);
    let mut h = [0u8; 16];
    enc_block(&keys.rk, &[0; 16], &mut h);
    h.reverse();
    keys.hr = h;
    wipe(&mut h);
    keys
}

/// Xor do fluxo CTR em `blocks` blocos inteiros de `buf`, a partir do
/// contador `ctr`; `tpl` é o nonce seguido de quatro zeros.
fn ctr_blocks(keys: &Keys, tpl: &[u8; 16], ctr: u32, buf: &mut [u8], blocks: usize) {
    debug_assert!(blocks * 16 <= buf.len());
    // SAFETY: lê e grava `blocks` * 16 bytes de `buf` (quem chama garante
    // o tamanho; `movdqu` sem alinhamento); lê `tpl` e as chaves (alinhadas
    // em `Keys`); os desvios só dependem de `blocks`, que é público; xmm0 e
    // xmm1 e os registradores gerais declarados; sem pilha.
    unsafe {
        asm!(
            "test {n}, {n}",
            "jz 3f",
            "2:",
            "mov {t:e}, {c:e}",
            "bswap {t:e}",
            "movd xmm1, {t:e}",
            "pslldq xmm1, 12",
            "movdqu xmm0, [{tpl}]",
            "por xmm0, xmm1",
            "pxor xmm0, [{k}]",
            rounds!(),
            "movdqu xmm1, [{b}]",
            "pxor xmm1, xmm0",
            "movdqu [{b}], xmm1",
            "add {b}, 16",
            "add {c:e}, 1",
            "sub {n}, 1",
            "jnz 2b",
            "3:",
            n = inout(reg) blocks => _,
            b = inout(reg) buf.as_mut_ptr() => _,
            c = inout(reg) ctr => _,
            t = out(reg) _,
            tpl = in(reg) tpl.as_ptr(),
            k = in(reg) keys.rk.as_ptr(),
            out("xmm0") _, out("xmm1") _,
            options(nostack),
        );
    }
}

/// GHASH de `blocks` blocos inteiros de `data` sobre o estado `x` (bytes em
/// ordem invertida). Multiplicação em GF(2^128) da nota técnica da Intel.
fn ghash_blocks(keys: &Keys, x: &mut [u8; 16], data: &[u8], blocks: usize) {
    debug_assert!(blocks * 16 <= data.len());
    // SAFETY: lê `blocks` * 16 bytes de `data` (quem chama garante o
    // tamanho), lê e grava os 16 de `x`, lê `hr` e `REVERSE`, tudo com
    // `movdqu`; PCLMULQDQ e SSSE3 conferidos antes de existir um `Keys`;
    // sem desvio que dependa de dado, só de `blocks`; xmm0 a xmm9 e xmm15
    // declarados; sem pilha.
    unsafe {
        asm!(
            "movdqu xmm0, [{x}]",
            "movdqu xmm1, [{h}]",
            "movdqu xmm15, [{m}]",
            "test {n}, {n}",
            "jz 3f",
            "2:",
            "movdqu xmm2, [{d}]",
            "pshufb xmm2, xmm15",
            "pxor xmm0, xmm2",
            "movdqa xmm3, xmm0",
            "pclmulqdq xmm3, xmm1, 0x00",
            "movdqa xmm4, xmm0",
            "pclmulqdq xmm4, xmm1, 0x10",
            "movdqa xmm5, xmm0",
            "pclmulqdq xmm5, xmm1, 0x01",
            "movdqa xmm6, xmm0",
            "pclmulqdq xmm6, xmm1, 0x11",
            "pxor xmm4, xmm5",
            "movdqa xmm5, xmm4",
            "pslldq xmm5, 8",
            "psrldq xmm4, 8",
            "pxor xmm3, xmm5",
            "pxor xmm6, xmm4",
            "movdqa xmm7, xmm3",
            "psrld xmm7, 31",
            "movdqa xmm8, xmm6",
            "psrld xmm8, 31",
            "pslld xmm3, 1",
            "pslld xmm6, 1",
            "movdqa xmm9, xmm7",
            "psrldq xmm9, 12",
            "pslldq xmm8, 4",
            "pslldq xmm7, 4",
            "por xmm3, xmm7",
            "por xmm6, xmm8",
            "por xmm6, xmm9",
            "movdqa xmm7, xmm3",
            "pslld xmm7, 31",
            "movdqa xmm8, xmm3",
            "pslld xmm8, 30",
            "movdqa xmm9, xmm3",
            "pslld xmm9, 25",
            "pxor xmm7, xmm8",
            "pxor xmm7, xmm9",
            "movdqa xmm8, xmm7",
            "psrldq xmm8, 4",
            "pslldq xmm7, 12",
            "pxor xmm3, xmm7",
            "movdqa xmm2, xmm3",
            "psrld xmm2, 1",
            "movdqa xmm4, xmm3",
            "psrld xmm4, 2",
            "movdqa xmm5, xmm3",
            "psrld xmm5, 7",
            "pxor xmm2, xmm4",
            "pxor xmm2, xmm5",
            "pxor xmm2, xmm8",
            "pxor xmm3, xmm2",
            "pxor xmm6, xmm3",
            "movdqa xmm0, xmm6",
            "add {d}, 16",
            "sub {n}, 1",
            "jnz 2b",
            "3:",
            "movdqu [{x}], xmm0",
            x = in(reg) x.as_mut_ptr(),
            h = in(reg) keys.hr.as_ptr(),
            m = in(reg) REVERSE.as_ptr(),
            d = inout(reg) data.as_ptr() => _,
            n = inout(reg) blocks => _,
            out("xmm0") _, out("xmm1") _, out("xmm2") _, out("xmm3") _,
            out("xmm4") _, out("xmm5") _, out("xmm6") _, out("xmm7") _,
            out("xmm8") _, out("xmm9") _, out("xmm15") _,
            options(nostack),
        );
    }
}

/// GHASH de `data` inteiro, com o último bloco completado com zeros.
fn ghash(keys: &Keys, x: &mut [u8; 16], data: &[u8]) {
    let full = data.len() / 16;
    ghash_blocks(keys, x, data, full);
    let rest = &data[full * 16..];
    if !rest.is_empty() {
        let mut last = [0u8; 16];
        last[..rest.len()].copy_from_slice(rest);
        ghash_blocks(keys, x, &last, 1);
        wipe(&mut last);
    }
}

fn ctr_block(nonce: &[u8; 12], ctr: u32) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..12].copy_from_slice(nonce);
    b[12..].copy_from_slice(&ctr.to_be_bytes());
    b
}

/// Expande a chave de 256 bits. `None` se a CPU não tem as extensões.
#[must_use]
pub fn expand(key: &[u8; 32]) -> Option<Keys> {
    if !supported() {
        return None;
    }
    let keys = expand_inner(key);
    reset();
    Some(keys)
}

/// Tag GCM sobre `ct`.
#[must_use]
pub fn tag(keys: &Keys, nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> [u8; 16] {
    let mut x = [0u8; 16];
    ghash(keys, &mut x, aad);
    ghash(keys, &mut x, ct);
    let mut lens = [0u8; 16];
    lens[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
    lens[8..].copy_from_slice(&((ct.len() as u64) * 8).to_be_bytes());
    ghash_blocks(keys, &mut x, &lens, 1);
    x.reverse();
    let mut ek = [0u8; 16];
    enc_block(&keys.rk, &ctr_block(nonce, 1), &mut ek);
    reset();
    let mut t = [0u8; 16];
    for ((o, a), b) in t.iter_mut().zip(&x).zip(&ek) {
        *o = a ^ b;
    }
    wipe(&mut x);
    wipe(&mut ek);
    t
}

/// Xor do fluxo CTR (contador 2 em diante) em `buf`.
pub fn ctr(keys: &Keys, nonce: &[u8; 12], buf: &mut [u8]) {
    let mut tpl = [0u8; 16];
    tpl[..12].copy_from_slice(nonce);
    let full = buf.len() / 16;
    ctr_blocks(keys, &tpl, 2, buf, full);
    let rest = &mut buf[full * 16..];
    if !rest.is_empty() {
        let mut ks = [0u8; 16];
        // GCM limita a mensagem a 2^32 - 2 blocos; o contador dá a volta
        // como na especificação.
        let n = 2u32.wrapping_add(u32::try_from(full % (1 << 32)).unwrap_or(0));
        enc_block(&keys.rk, &ctr_block(nonce, n), &mut ks);
        for (d, k) in rest.iter_mut().zip(&ks) {
            *d ^= k;
        }
        wipe(&mut ks);
    }
    reset();
}
