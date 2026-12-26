//! `fscli` (T-814 a T-816): o serviço de teste do `optfs`. Com o volume
//! trancado, toda chamada tem de devolver `Locked`; montado, lista e lê a
//! pasta `/data/casa` (`ro`) do volume que o `xtask` gravou, nada fora dela, e
//! grava em `/data/escrita` (`rw`, que o `optfs` cria). Num volume vazio,
//! recém-criado pelo `optfs`, grava; nos boots seguintes relê (a suíte
//! `persist`).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code, clippy::cast_possible_truncation)]

mod caos;
mod fs_cliente;
mod gravacao;
// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../surfcli/src/sessao.rs"]
mod sessao;

use core::time::Duration;

use fs_cliente::{DirectoryCliente, FileCliente, FsError};
use ostd::ipc::{self, Message};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vec::Vec;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

const REGION_VA: u64 = 0x30_0000_0000;
const REGION: u32 = 64 * 1024;
/// Tamanho de `grande.bin`; o byte `i` vale `i % 251`.
const LARGE: u64 = 300_000;
/// Com menos quadros que isto a máquina é a do cenário de pressão.
const SMALL_MACHINE: u64 = (128 << 20) / 4096;
/// Metade dos blocos do cache do `optfs`.
const HALF_CACHE: u64 = 32;
/// Perguntas, de 100 em 100 ms, até desistir de o volume abrir.
const MOUNT_TRIES: u32 = 100;

/// Aloca até os quadros livres passarem do limiar baixo (1/8) e espera o
/// `memd` tirar pelo menos metade do cache do `optfs`; depois solta tudo.
fn squeeze(quota: Handle) -> Result<(), &'static str> {
    let stats = || ostd::mem::stats().map_err(|_| "sys_info");
    let full = stats()?.lazy_committed;
    if full < HALF_CACHE {
        return Err("o cache do optfs devia estar cheio");
    }
    let mut held = Vec::new();
    loop {
        let s = stats()?;
        let target = (s.total / 8).saturating_sub(256);
        if s.free < target {
            break;
        }
        let bytes = ((s.free - target + 1) * 4096).min(1 << 20);
        let ballast = ostd::cap::create(quota, ObjectType::MemoryObject, bytes)
            .map_err(|_| "sem cota para o lastro")?;
        held.push(ballast);
    }
    let mut left = full;
    for _ in 0..100 {
        ostd::time::sleep(Duration::from_millis(50));
        left = stats()?.lazy_committed;
        if left + HALF_CACHE <= full {
            break;
        }
    }
    for h in held.drain(..) {
        let _ = ostd::cap::delete(h);
    }
    ostd::debug::print_fmt(format_args!(
        "fscli: páginas do cache de {full} para {left}"
    ));
    if left + HALF_CACHE > full {
        return Err("o cache não cedeu");
    }
    Ok(())
}

/// Os nomes de uma listagem empacotada (ver `fs.oidl`), em ordem.
fn names(mut b: &[u8]) -> Vec<(bool, &str)> {
    let mut v = Vec::new();
    while let Some(head) = b.get(..10) {
        let end = 10 + usize::from(head[9]);
        let Some(name) = b.get(10..end) else { break };
        v.push((head[0] == 1, core::str::from_utf8(name).unwrap_or("")));
        b = &b[end..];
    }
    v.sort_unstable_by_key(|e| e.1);
    v
}

fn locked(s: &mut Session, dir: &DirectoryCliente) -> Result<(), &'static str> {
    let list = dir.list(&mut s.buffer, "", 0).map_err(|_| "chamada list")?;
    let open = dir
        .open(&mut s.buffer, "nota.txt")
        .map_err(|_| "chamada open")?;
    if list.err() != Some(FsError::Locked) || open.err() != Some(FsError::Locked) {
        return Err("volume trancado devia dar Locked");
    }
    ostd::debug::print("fscli: trancado: Locked");
    Ok(())
}

/// Lê `path` inteiro pelo endpoint de arquivo e passa cada pedaço a `check`.
fn read_all(
    s: &mut Session,
    dir: &DirectoryCliente,
    path: &str,
    region: &Mapping,
    object: Handle,
    mut check: impl FnMut(u64, &[u8]) -> bool,
) -> Result<u64, &'static str> {
    let ep = dir
        .open(&mut s.buffer, path)
        .map_err(|_| "chamada open")?
        .map_err(|_| "open recusado")?;
    // Quem abriu um arquivo não ganha a pasta.
    if DirectoryCliente::new(ep)
        .list(&mut s.buffer, "", 0)
        .map_err(|_| "chamada list")?
        .err()
        != Some(FsError::NotFound)
    {
        return Err("o endpoint de um arquivo listou a pasta");
    }
    let file = FileCliente::new(ep);
    let rights = Rights::MAP | Rights::READ | Rights::WRITE;
    let copy = ostd::cap::mint(object, rights, 0, None).map_err(|_| "mint")?;
    file.attach(&mut s.buffer, copy, REGION)
        .map_err(|_| "chamada attach")?
        .map_err(|_| "attach recusado")?;
    let mut at = 0;
    loop {
        let n = file
            .read(&mut s.buffer, at, REGION)
            .map_err(|_| "chamada read")?
            .map_err(|_| "read recusado")?;
        if n == 0 {
            break;
        }
        if !check(at, &region.bytes()[..n as usize]) {
            return Err("conteúdo errado");
        }
        at += u64::from(n);
    }
    file.close(&mut s.buffer)
        .map_err(|_| "chamada close")?
        .map_err(|_| "close recusado")?;
    let _ = ostd::cap::delete(ep);
    Ok(at)
}

/// A região por onde os bytes dos arquivos passam.
fn shared(quota: Handle) -> Result<(Mapping, Handle), &'static str> {
    let object = ostd::cap::create(quota, ObjectType::MemoryObject, u64::from(REGION))
        .map_err(|_| "sem cota para a região")?;
    let region = Mapping::new(
        SELF,
        object,
        REGION_VA,
        u64::from(REGION),
        ostd::kabi::vm::WRITE,
    )
    .map_err(|_| "mapeando a região")?;
    Ok((region, object))
}

fn mounted(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let list = dir
        .list(&mut s.buffer, "", 0)
        .map_err(|_| "chamada list")?
        .map_err(|_| "list recusado")?;
    if names(list.as_slice()) != [(true, "docs"), (false, "grande.bin")] {
        return Err("listagem da raiz errada");
    }
    for (path, want) in [
        ("..", FsError::BadPath),
        ("../segredo/outro.txt", FsError::BadPath),
        ("docs/../../segredo/outro.txt", FsError::BadPath),
        ("/segredo/outro.txt", FsError::BadPath),
        ("segredo/outro.txt", FsError::NotFound),
        ("/docs", FsError::BadPath),
        ("nada", FsError::NotFound),
        ("docs", FsError::IsDir),
    ] {
        let r = dir.open(&mut s.buffer, path).map_err(|_| "chamada open")?;
        if r.err() != Some(want) {
            return Err("caminho ruim aceito");
        }
    }
    let note = read_all(s, dir, "docs/nota.txt", region, object, |_, b| {
        b == b"ola do volume\n"
    })?;
    let large = |s: &mut Session| {
        let n = read_all(s, dir, "grande.bin", region, object, |at, b| {
            b.iter().zip(at..).all(|(x, i)| u64::from(*x) == i % 251)
        })?;
        if n != LARGE {
            return Err("tamanho errado");
        }
        Ok(())
    };
    // Duas voltas: a segunda passa pelo cache do `optfs`.
    large(s)?;
    large(s)?;
    if ostd::mem::stats().map_err(|_| "sys_info")?.total < SMALL_MACHINE {
        squeeze(quota)?;
        large(s)?;
        ostd::debug::print("fscli: cache cedeu e o dado está certo");
    }
    if note != 14 {
        return Err("tamanho errado");
    }
    ostd::debug::print("fscli: lido: ok");
    Ok(())
}

/// O endpoint da pasta `full`, que o manifesto deu na partida.
fn folder(s: &Session, full: &[u8]) -> Result<Handle, &'static str> {
    let h = optcrypt::blake3::hash(full);
    let name = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
    s.boot
        .folder(name)
        .map(Handle::from_raw)
        .ok_or("sem a pasta no descritor")
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    // Pelo `connect` o `Directory` não sai.
    if sessao::connect(s, b"optimus.fs.Directory@1") != Err(true) {
        return Err("o connect deu o Directory sem pasta");
    }
    let ep = folder(s, b"/data/casa")?;
    let dir = DirectoryCliente::new(ep);
    let rw = DirectoryCliente::new(folder(s, b"/data/escrita")?);
    let fixa = DirectoryCliente::new(folder(s, b"/data/baixados")?);
    // Interface que o endpoint não conhece: erro de protocolo 1,
    // `UnknownInterface` (ADR 0033, seção 2).
    let other = ipc::call(ep, &Message::new(1 << 32, &[]), 0).map_err(|_| "chamada alheia")?;
    if other.msg.label != (2 << 62) | 1 {
        return Err("interface alheia devia dar UnknownInterface");
    }
    // O volume pode ainda estar esperando a senha: até lá o `optfs` diz
    // `Locked`.
    let mut stat = dir.stat(&mut s.buffer, "").map_err(|_| "chamada stat")?;
    for _ in 0..MOUNT_TRIES {
        if !matches!(stat, Err(FsError::Locked)) {
            break;
        }
        ostd::time::sleep(Duration::from_millis(100));
        stat = dir.stat(&mut s.buffer, "").map_err(|_| "chamada stat")?;
    }
    // Só o manifesto do cenário de queda (T-879) pede esta pasta.
    if let Ok(crash) = folder(s, b"/data/caos")
        && !matches!(stat, Err(FsError::Locked))
    {
        let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
        let (mut region, object) = shared(quota)?;
        return caos::run(s, &DirectoryCliente::new(crash), &mut region, object);
    }
    match stat {
        Err(FsError::Locked) => locked(s, &dir),
        Ok(st) if st.is_dir => {
            let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
            let (mut region, object) = shared(quota)?;
            mounted(s, &dir, &region, object)?;
            gravacao::no_volume_semeado(s, &dir, &rw, &fixa, &mut region, object)
        }
        // Volume novo, criado pelo `optfs`: a pasta `ro` não existe.
        Err(FsError::NotFound) => {
            let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
            let (mut region, object) = shared(quota)?;
            gravacao::persiste(s, &rw, &mut region, object)
        }
        _ => Err("stat da raiz"),
    }
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if let Err(e) = run(&mut s) {
        ostd::debug::print_fmt(format_args!("fscli: falhou: {e}"));
    }
    ostd::thread::exit()
}
