//! Testes do estado SIMD em usuário (ADR 0078, item 7): os XMM de cada
//! thread sobrevivem às trocas, não vazam para outra thread e
//! `simd_reset` os devolve ao estado inicial.

use alloc::vec::Vec;

use optcrypt::aes_gcm::{self, AesGcm};
use optcrypt::secret::Secret;
use ostd::cap::{create, delete};
use ostd::ipc::{self, Message};
use ostd::kabi::{Handle, ObjectType, Rights, handle_pair, split_handle_pair};
use ostd::rt::{Env, Start};

use ostd::arch::cpu;
use ostd::arch::{simd_reset, xmm_read, xmm_write};

use super::{Ctx, Outcome};

/// Voltas de cada thread no teste de isolamento.
const ROUNDS: usize = 300;

/// Padrão de XMM0 a XMM15 que depende de `seed` e do registrador, sem
/// nenhum registrador zerado.
fn pattern(seed: u8) -> [[u8; 16]; 16] {
    let mut regs = [[0u8; 16]; 16];
    for (r, reg) in (0u8..).zip(regs.iter_mut()) {
        for (b, byte) in (0u8..).zip(reg.iter_mut()) {
            *byte = (seed ^ r.wrapping_mul(17) ^ b.wrapping_mul(29)) | 1;
        }
    }
    regs
}

/// Duas threads com padrões próprios e uma que nunca escreve nos XMM
/// alternam por `yield`; cada uma confere os próprios registradores a cada
/// volta, e a limpa confere que eles seguem zerados.
pub fn isolados_entre_threads(_: &Ctx) -> Outcome {
    let mut hs = Vec::new();
    for seed in [0x5au8, 0xa5] {
        hs.push(ostd::thread::spawn(move || {
            let want = pattern(seed);
            xmm_write(&want);
            let mut got = [[0u8; 16]; 16];
            for _ in 0..ROUNDS {
                ostd::thread::yield_now();
                xmm_read(&mut got);
                if got != want {
                    return false;
                }
            }
            simd_reset();
            true
        }));
    }
    hs.push(ostd::thread::spawn(|| {
        let mut got = [[0xffu8; 16]; 16];
        for _ in 0..ROUNDS {
            xmm_read(&mut got);
            if got != [[0u8; 16]; 16] {
                return false;
            }
            ostd::thread::yield_now();
        }
        true
    }));
    for h in hs {
        if h.join() != Ok(true) {
            return Err("os XMM de uma thread mudaram ou vazaram para outra");
        }
    }
    Ok(())
}

/// `rdx` inicial do processo filho de [`isolados_entre_processos`]: o bit
/// de `anel::CHILD_FLAG` e um que o número de itens do anel não alcança.
pub const CHILD_ARG: u64 = 0b11 << 62;
/// Rótulos das chamadas do filho: uma volta e o veredito.
const ROUND: u64 = 1;
const DONE: u64 = 2;

/// O que o processo de semente `seed` espera nos XMM; 0 é o processo limpo,
/// que nunca escreve neles.
fn expected(seed: u8) -> [[u8; 16]; 16] {
    if seed == 0 {
        [[0; 16]; 16]
    } else {
        pattern(seed)
    }
}

fn deadline() -> u64 {
    ostd::time::now_ns() + 60_000_000_000
}

/// Dois processos alternam por IPC (`ipc_call` e `ipc_reply_recv`, a troca
/// direta), primeiro com um filho que suja os XMM e depois com um limpo: os
/// registradores de cada lado não mudam nem vazam para o outro.
pub fn isolados_entre_processos(ctx: &Ctx) -> Outcome {
    let ep = create(ctx.quota, ObjectType::Endpoint, 0).map_err(|_| "create(endpoint)")?;
    let reply = create(ctx.quota, ObjectType::Reply, 0).map_err(|_| "create(reply)")?;
    let result = [0xc3, 0]
        .into_iter()
        .try_for_each(|seed| com_filho(ctx, ep, reply, seed));
    simd_reset();
    let _ = (delete(reply), delete(ep));
    result
}

fn com_filho(ctx: &Ctx, ep: Handle, reply: Handle, seed: u8) -> Outcome {
    let child = super::anel::load_self(ctx)?;
    let quota = child
        .give(child.quota, Rights::CREATE, 0)
        .map_err(|_| "give quota")?;
    let to = child.give(ep, Rights::SEND, 0).map_err(|_| "give ep")?;
    child
        .start([handle_pair(quota, to), u64::from(seed), CHILD_ARG])
        .map_err(|_| "start")?;
    let want = pattern(0x69);
    let mut got = [[0u8; 16]; 16];
    xmm_write(&want);
    let mut msg = ipc::recv(ep, reply, deadline()).map_err(|_| "o filho não chamou")?;
    let mut rounds = 0;
    let verdict = loop {
        xmm_read(&mut got);
        if got != want {
            break Err("os XMM do processo pai mudaram numa troca por IPC");
        }
        if msg.msg.label == DONE {
            break match msg.msg.words[0] {
                1 if rounds == ROUNDS => Ok(()),
                1 => Err("o filho não fez todas as voltas"),
                _ => Err("os XMM do processo filho mudaram ou receberam os do pai"),
            };
        }
        rounds += 1;
        msg = ipc::reply_recv(ep, reply, &Message::default(), deadline())
            .map_err(|_| "o filho parou de chamar")?;
    };
    let _ = ipc::send(reply, &Message::default(), 0);
    for h in [child.thread, child.cspace, child.aspace, child.quota] {
        let _ = delete(h);
    }
    verdict
}

/// Modo filho: [`ROUNDS`] chamadas ao pai, conferindo os XMM em cada volta.
pub fn child(start: &Start) -> ! {
    let (quota, ep) = split_handle_pair(start.args[0]);
    ostd::rt::init(Env { quota });
    let seed = start.args[1].to_le_bytes()[0];
    let want = expected(seed);
    if seed != 0 {
        xmm_write(&want);
    }
    let mut got = [[0u8; 16]; 16];
    let mut intact = true;
    for _ in 0..ROUNDS {
        xmm_read(&mut got);
        intact &= got == want;
        if ipc::call(ep, &Message::new(ROUND, &[]), deadline()).is_err() {
            ostd::process::abort("utest simd: a chamada ao pai falhou");
        }
    }
    xmm_read(&mut got);
    intact &= got == want;
    let _ = ipc::call(ep, &Message::new(DONE, &[u64::from(intact)]), deadline());
    ostd::thread::exit()
}

/// Bit do SSE no XINUSE desta thread; `None` se a CPU não o informa.
fn sse_in_use() -> Option<bool> {
    cpu::xinuse().map(|x| x & 0b10 != 0)
}

/// O XINUSE do SSE vale nesta CPU: o `XRSTOR` do `simd_reset` o zera. No
/// QEMU TCG ele fica ligado sempre.
fn tracks_sse() -> bool {
    simd_reset();
    sse_in_use() == Some(false)
}

/// `simd_reset` zera os XMM; com XINUSE de verdade (não no TCG), também
/// zera o bit do SSE, e ele continua zerado depois de uma troca.
///
/// A thread principal nunca escreveu nos XMM, então eles têm de estar
/// zerados no começo. O bit do SSE pode já estar ligado ali (visto em KVM
/// aninhado): é só o rastreio, sem dado de ninguém.
pub fn reset_volta_ao_inicial(_: &Ctx) -> Outcome {
    let mut got = [[0xffu8; 16]; 16];
    xmm_read(&mut got);
    if got != [[0u8; 16]; 16] {
        return Err("a thread principal começou com dado nos XMM");
    }
    let start = cpu::xinuse();
    let tracked = tracks_sse();
    let reset = cpu::xinuse();
    xmm_write(&pattern(0x3c));
    let dirty = cpu::xinuse();
    simd_reset();
    let again = cpu::xinuse();
    got = [[0xff; 16]; 16];
    xmm_read(&mut got);
    ostd::thread::yield_now();
    let switched = cpu::xinuse();
    let fresh = ostd::thread::spawn(cpu::xinuse).join().unwrap_or(None);
    ostd::debug::print_fmt(format_args!(
        "utest: simd: XINUSE {:x?}",
        [start, reset, dirty, again, switched, fresh].map(|v| v.unwrap_or(u64::MAX))
    ));
    if got != [[0u8; 16]; 16] {
        return Err("simd_reset não zerou os XMM");
    }
    if !tracked {
        ostd::debug::print_fmt(format_args!(
            "utest: simd: XINUSE não rastreado nesta CPU, só os XMM conferidos"
        ));
        return Ok(());
    }
    if dirty.is_some_and(|x| x & 0b10 == 0) {
        return Err("XINUSE do SSE zerado com os XMM sujos");
    }
    if again.is_some_and(|x| x & 0b10 != 0) {
        return Err("XINUSE do SSE ligado depois do simd_reset");
    }
    if switched.is_some_and(|x| x & 0b10 != 0) {
        return Err("XINUSE do SSE ligado depois de uma troca");
    }
    Ok(())
}

/// Decodifica hexadecimal de um vetor de teste.
fn hex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .map(|p| {
            let d = |c: u8| u8::try_from(char::from(c).to_digit(16).unwrap_or(0)).unwrap_or(0);
            (d(p[0]) << 4) | d(p[1])
        })
        .collect()
}

/// AES-256-GCM na imagem (T-734): o caso 16 do documento do GCM (NIST),
/// a volta pelo `open` e, com XINUSE de verdade, o SSE de novo no estado
/// inicial depois de cada operação.
pub fn aes_gcm_na_imagem(_: &Ctx) -> Outcome {
    if !aes_gcm::available() {
        ostd::debug::print_fmt(format_args!(
            "utest: simd: CPU sem AES-NI, AES-GCM não conferido"
        ));
        return Ok(());
    }
    let tracked = tracks_sse();
    let sse_init = || !tracked || sse_in_use() == Some(false);
    let mut key = [0u8; 32];
    key.copy_from_slice(&hex(
        "feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308",
    ));
    let g = AesGcm::new(&Secret::take(&mut key)).ok_or("AesGcm::new recusou com AES-NI")?;
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&hex("cafebabefacedbaddecaf888"));
    let aad = hex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
    let plain = hex(
        "d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39",
    );
    let mut buf = plain.clone();
    let tag = g.seal(&nonce, &aad, &mut buf);
    if !sse_init() {
        return Err("XINUSE do SSE ligado depois do seal");
    }
    let want = hex(
        "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662",
    );
    if buf != want || tag[..] != hex("76fc6ece0f4e1768cddf8853bb2d551b")[..] {
        return Err("AES-GCM diverge do caso 16 do NIST");
    }
    g.open(&nonce, &aad, &mut buf, &tag)
        .map_err(|_| "open recusou a própria tag")?;
    if buf != plain || !sse_init() {
        return Err("open não devolveu o texto ou deixou o SSE sujo");
    }
    let mut regs = [[0xffu8; 16]; 16];
    xmm_read(&mut regs);
    if regs != [[0u8; 16]; 16] {
        return Err("AES-GCM deixou dados nos XMM");
    }
    Ok(())
}
