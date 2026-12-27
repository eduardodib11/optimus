//! Testes do estado SIMD em usuário (ADR 0078, item 7): os XMM de cada
//! thread sobrevivem às trocas, não vazam para outra thread e
//! `simd_reset` os devolve ao estado inicial.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use optcrypt::aes_gcm::{self, AesGcm};
use optcrypt::secret::Secret;
use ostd::cap::{create, delete};
use ostd::ipc::{self, Message};
use ostd::kabi::sched::CpuMask;
use ostd::kabi::{Handle, ObjectType, Rights, handle_pair, split_handle_pair};
use ostd::rt::{Env, Start};
use ostd::thread::Builder;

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

/// Medições do XINUSE em cada conferência.
const XINUSE_ROUNDS: usize = 256;
/// Medições com o bit do SSE ligado que ainda são do hipervisor.
///
/// Zerado o estado, o bit pode voltar sem nenhum código do sistema rodar:
/// num KVM aninhado, toda saída da máquina virtual o religa, com os XMM
/// ainda zerados (T-895), e a arquitetura permite XINUSE = 1 com o estado
/// inicial. Medido nos runners: até 0,02 % das leituras logo depois do
/// `simd_reset` e 0,5 % depois de um `yield`. Um defeito nosso liga o bit
/// em todas.
const XINUSE_STRAY: usize = XINUSE_ROUNDS / 4;

/// Em quantas de [`XINUSE_ROUNDS`] medições o SSE está em uso depois de
/// `op`.
fn left_in_use(mut op: impl FnMut()) -> usize {
    (0..XINUSE_ROUNDS)
        .filter(|_| {
            op();
            sse_in_use() != Some(false)
        })
        .count()
}

/// O XINUSE do SSE vale nesta CPU: o `XRSTOR` do `simd_reset` o zera. No
/// QEMU TCG ele fica ligado sempre.
fn tracks_sse() -> bool {
    left_in_use(simd_reset) < XINUSE_ROUNDS
}

/// O que a thread limpa de [`troca_com_suja`] viu.
struct Switched {
    /// Trocas com o SSE em uso na volta.
    in_use: usize,
    /// Trocas com dado nos XMM na volta.
    leaked: usize,
}

/// [`XINUSE_ROUNDS`] trocas, na mesma CPU, com uma thread que deixa os XMM
/// sujos; `None` se a outra thread não rodou.
fn troca_com_suja() -> Option<Switched> {
    let turns = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let on_cpu0 = || Builder::new().affinity(CpuMask::only(0));
    let dirty = {
        let (turns, stop) = (Arc::clone(&turns), Arc::clone(&stop));
        on_cpu0().spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                xmm_write(&pattern(0x96));
                turns.fetch_add(1, Ordering::Relaxed);
                ostd::thread::yield_now();
            }
            simd_reset();
        })
    };
    let clean = on_cpu0().spawn(move || {
        let limit = deadline();
        let mut seen = Switched {
            in_use: 0,
            leaked: 0,
        };
        let mut rounds = 0;
        while rounds < XINUSE_ROUNDS && ostd::time::now_ns() < limit {
            let before = turns.load(Ordering::Relaxed);
            simd_reset();
            ostd::thread::yield_now();
            let in_use = sse_in_use() != Some(false);
            if turns.load(Ordering::Relaxed) == before {
                continue;
            }
            let mut got = [[0xffu8; 16]; 16];
            xmm_read(&mut got);
            rounds += 1;
            seen.in_use += usize::from(in_use);
            seen.leaked += usize::from(got != [[0u8; 16]; 16]);
        }
        stop.store(true, Ordering::Relaxed);
        (rounds == XINUSE_ROUNDS).then_some(seen)
    });
    let seen = clean.ok()?.join().ok()?;
    dirty.ok()?.join().ok()?;
    seen
}

/// `simd_reset` zera os XMM; com XINUSE de verdade (não no TCG), também
/// zera o bit do SSE, e ele continua zerado depois de uma troca com uma
/// thread que suja os XMM. O bit se mede muitas vezes, por causa do
/// hipervisor ([`XINUSE_STRAY`]); os XMM têm de estar certos em todas.
///
/// A thread principal nunca escreveu nos XMM, então eles têm de estar
/// zerados no começo.
pub fn reset_volta_ao_inicial(_: &Ctx) -> Outcome {
    let mut got = [[0xffu8; 16]; 16];
    xmm_read(&mut got);
    if got != [[0u8; 16]; 16] {
        return Err("a thread principal começou com dado nos XMM");
    }
    let tracked = tracks_sse();
    let mut lost = 0;
    let mut kept = 0;
    let reset = left_in_use(|| {
        xmm_write(&pattern(0x3c));
        lost += usize::from(sse_in_use() == Some(false));
        simd_reset();
        xmm_read(&mut got);
        kept += usize::from(got != [[0u8; 16]; 16]);
    });
    let switched = troca_com_suja().ok_or("a thread que suja os XMM não rodou")?;
    ostd::debug::print_fmt(format_args!(
        "utest: simd: XINUSE do SSE ligado em {reset} de {XINUSE_ROUNDS} simd_reset e {} de {XINUSE_ROUNDS} trocas",
        switched.in_use
    ));
    if kept != 0 {
        return Err("simd_reset não zerou os XMM");
    }
    if switched.leaked != 0 {
        return Err("os XMM de outra thread chegaram numa troca");
    }
    if !tracked {
        ostd::debug::print_fmt(format_args!(
            "utest: simd: XINUSE não rastreado nesta CPU, só os XMM conferidos"
        ));
        return Ok(());
    }
    if lost != 0 {
        return Err("XINUSE do SSE zerado com os XMM sujos");
    }
    if reset > XINUSE_STRAY {
        return Err("XINUSE do SSE ligado depois do simd_reset");
    }
    if switched.in_use > XINUSE_STRAY {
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
    let want = hex(
        "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662",
    );
    if buf != want || tag[..] != hex("76fc6ece0f4e1768cddf8853bb2d551b")[..] {
        return Err("AES-GCM diverge do caso 16 do NIST");
    }
    g.open(&nonce, &aad, &mut buf, &tag)
        .map_err(|_| "open recusou a própria tag")?;
    if buf != plain {
        return Err("open não devolveu o texto");
    }
    let mut regs = [[0xffu8; 16]; 16];
    xmm_read(&mut regs);
    if regs != [[0u8; 16]; 16] {
        return Err("AES-GCM deixou dados nos XMM");
    }
    if !tracked {
        return Ok(());
    }
    let mut sealed = Vec::new();
    let mut tag = tag;
    if left_in_use(|| {
        sealed.clone_from(&plain);
        tag = g.seal(&nonce, &aad, &mut sealed);
    }) > XINUSE_STRAY
    {
        return Err("XINUSE do SSE ligado depois do seal");
    }
    let mut opened = true;
    let in_use = left_in_use(|| {
        buf.clone_from(&sealed);
        opened &= g.open(&nonce, &aad, &mut buf, &tag).is_ok();
    });
    if !opened || in_use > XINUSE_STRAY {
        return Err("open recusou a própria tag ou deixou o SSE em uso");
    }
    Ok(())
}
