//! O que os dois `vigia` têm em comum: a partida, com a pasta do usuário e a
//! cota, e a gravação dos arquivos que já existem, com origem `User`.

#[path = "../../../services/fscli/src/fs_cliente.rs"]
mod fs_cliente;

use core::time::Duration;

use fs_cliente::FileCliente;
pub use fs_cliente::{DirectoryCliente, FsError, Origin};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
const REGIAO_VA: u64 = 0x30_0000_0000;
const REGIAO: u32 = 4096;
pub const PAUSA: Duration = Duration::from_secs(1);

pub fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn grava(
    s: &mut Session,
    pasta: &DirectoryCliente,
    (objeto, regiao): (Handle, &mut Mapping),
    nome: &str,
    texto: &str,
    origem: Origin,
) -> Option<()> {
    let buf = &mut s.buffer;
    pasta.create_labeled(buf, nome, origem).ok()?.ok()?;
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
    file.write_labeled(buf, 0, len, origem).ok()?.ok()?;
    file.close(buf).ok()?.ok()?;
    let _ = ostd::cap::delete(ep);
    Some(())
}

/// Grava as pastas, os arquivos e os `de_fora`, com origem `External`. Espera o volume abrir, que é quando a senha
/// chega.
pub fn prepara(
    s: &mut Session,
    pasta: &DirectoryCliente,
    quota: Handle,
    pastas: &[&str],
    arquivos: &[(&str, &str)],
    de_fora: &[(&str, &str)],
) -> Option<()> {
    let (primeira, resto) = pastas.split_first()?;
    loop {
        match pasta.mkdir_labeled(&mut s.buffer, primeira, Origin::User) {
            Ok(Ok(())) => break,
            Ok(Err(FsError::Locked)) => ostd::time::sleep(PAUSA),
            _ => return None,
        }
    }
    for nome in resto {
        let feita = pasta.mkdir_labeled(&mut s.buffer, nome, Origin::User);
        feita.ok()?.ok()?;
    }
    let len = u64::from(REGIAO);
    let objeto = ostd::cap::create(quota, ObjectType::MemoryObject, len).ok()?;
    let mut regiao = Mapping::new(SELF, objeto, REGIAO_VA, len, ostd::kabi::vm::WRITE).ok()?;
    for &(nome, texto) in arquivos {
        grava(s, pasta, (objeto, &mut regiao), nome, texto, Origin::User)?;
    }
    for &(nome, texto) in de_fora {
        grava(
            s,
            pasta,
            (objeto, &mut regiao),
            nome,
            texto,
            Origin::External,
        )?;
    }
    Some(())
}

/// Liga o log e avisa que está no ar.
pub fn parte(start: &Start) -> Option<(Session, DirectoryCliente, Handle)> {
    let mut s = Session::start(start.args).ok()?;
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
    s.ready().ok()?;
    Some((s, DirectoryCliente::new(pasta?), quota?))
}
