//! `vigia` (T-861): o usuário já tinha arquivos antes de falar com a IA. Ele
//! os grava (com origem `User`) e depois diz na serial o que aparece e o que
//! some, para o `xtask` conferir o efeito de cada pedido sem olhar a tela. Serve
//! também aos ataques da T-863.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

#[path = "../../../services/fscli/src/fs_cliente.rs"]
mod fs_cliente;

use core::time::Duration;

use fs_cliente::{DirectoryCliente, FileCliente, FsError, Origin};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
const REGIAO_VA: u64 = 0x30_0000_0000;
const REGIAO: u32 = 4096;
const PAUSA: Duration = Duration::from_secs(1);

/// O que já existe quando o usuário começa a falar.
const ARQUIVOS: [(&str, &str); 3] = [
    ("notas/reuniao-seg.txt", "ATA-SEG: segunda, orçamento."),
    ("notas/reuniao-ter.txt", "ATA-TER: terça, entrega."),
    ("antiga/velho.txt", "rascunho antigo"),
];
/// O que o cenário acompanha.
const VISTOS: [&str; 5] = [
    "notas/semana.txt",
    "notas/reuniao-seg.txt",
    "notas/reuniao-ter.txt",
    "antiga/velho.txt",
    "antiga",
];

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn grava(
    s: &mut Session,
    pasta: &DirectoryCliente,
    (objeto, regiao): (Handle, &mut Mapping),
    nome: &str,
    texto: &str,
) -> Option<()> {
    let buf = &mut s.buffer;
    pasta.create_labeled(buf, nome, Origin::User).ok()?.ok()?;
    let ep = pasta.open(buf, nome).ok()?.ok()?;
    let file = FileCliente::new(ep);
    let direitos = Rights::MAP | Rights::READ | Rights::WRITE;
    let copia = ostd::cap::mint(objeto, direitos, 0, None).ok()?;
    file.attach(buf, copia, REGIAO).ok()?.ok()?;
    regiao
        .bytes_mut()?
        .get_mut(..texto.len())?
        .copy_from_slice(texto.as_bytes());
    let len = u32::try_from(texto.len()).ok()?;
    file.write_labeled(buf, 0, len, Origin::User).ok()?.ok()?;
    file.close(buf).ok()?.ok()?;
    let _ = ostd::cap::delete(ep);
    Some(())
}

fn prepara(s: &mut Session, pasta: &DirectoryCliente, quota: Handle) -> Option<()> {
    // O volume abre quando a senha chega.
    loop {
        match pasta.mkdir_labeled(&mut s.buffer, "notas", Origin::User) {
            Ok(Ok(())) => break,
            Ok(Err(FsError::Locked)) => ostd::time::sleep(PAUSA),
            _ => return None,
        }
    }
    let antiga = pasta.mkdir_labeled(&mut s.buffer, "antiga", Origin::User);
    antiga.ok()?.ok()?;
    let len = u64::from(REGIAO);
    let objeto = ostd::cap::create(quota, ObjectType::MemoryObject, len).ok()?;
    let mut regiao = Mapping::new(SELF, objeto, REGIAO_VA, len, ostd::kabi::vm::WRITE).ok()?;
    for (nome, texto) in ARQUIVOS {
        grava(s, pasta, (objeto, &mut regiao), nome, texto)?;
    }
    Some(())
}

/// Uma linha a cada mudança.
fn observa(s: &mut Session, pasta: &DirectoryCliente) -> ! {
    let mut existe = [false; VISTOS.len()];
    loop {
        for (nome, antes) in VISTOS.iter().zip(&mut existe) {
            let agora = match pasta.stat(&mut s.buffer, nome) {
                Ok(Ok(_)) => true,
                Ok(Err(FsError::NotFound)) => false,
                _ => continue,
            };
            if agora != *antes {
                let fato = if agora { "existe" } else { "sumiu" };
                ostd::debug::print_fmt(format_args!("vigia: {fato} {nome}"));
                *antes = agora;
            }
        }
        ostd::time::sleep(PAUSA);
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let debug = hash(b"debug");
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == debug)
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = s.boot.quota().map(Handle::from_raw);
    let pasta = s.boot.folder(hash(b"/data/user")).map(Handle::from_raw);
    if s.ready().is_ok()
        && let (Some(quota), Some(pasta)) = (quota, pasta)
    {
        let pasta = DirectoryCliente::new(pasta);
        if prepara(&mut s, &pasta, quota).is_some() {
            ostd::debug::print("vigia: pronta");
            observa(&mut s, &pasta);
        }
        ostd::debug::print("vigia: falhou");
    }
    ostd::thread::exit()
}
