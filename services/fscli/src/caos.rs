//! Queda do `storaged` com o `fscli` gravando (T-879): o `optfs` religa ao
//! novo sem que o cliente veja erro. O primeiro boot grava por [`RUN_NS`],
//! relendo cada volta; o segundo confere que o disco tem a última.

use ostd::kabi::Handle;
use ostd::svc::Session;
use ostd::vm::Mapping;

use crate::fs_cliente::{DirectoryCliente, FsError};
use crate::gravacao::{Arquivo, confere, corpo, feito, grava};

/// Quanto gravar, contado do primeiro commit. O `svcmgr` mata o `storaged`
/// 1,5 s depois dele, e quem estiver gravando espera o novo.
const RUN_NS: u64 = 10_000_000_000;

/// O número da volta, gravado depois do dado dela.
const VOLTA: &str = "volta";

pub fn run(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    let previous = dir.stat(&mut s.buffer, VOLTA).map_err(|_| "chamada stat")?;
    match previous {
        Ok(_) => reread(s, dir, region, object),
        Err(FsError::NotFound) => write(s, dir, region, object),
        Err(_) => Err("stat da volta"),
    }
}

/// O arquivo da volta `n`: um novo por volta, para cada uma também mudar a
/// árvore de diretórios.
fn name(n: u8, out: &mut [u8; 4]) -> &str {
    *out = [b'v', b'0' + n / 100, b'0' + n / 10 % 10, b'0' + n % 10];
    core::str::from_utf8(out).unwrap_or("")
}

fn write(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    grava(s, dir, region, object, VOLTA, &[0])?;
    // O `connect` numa interface que não existe é o aviso ao `svcmgr` de que
    // já há um commit: o atraso da queda conta daqui.
    let h = optcrypt::blake3::hash(b"optimus.test.Escrita@1");
    let id = u32::from_le_bytes([h[0], h[1], h[2], h[3]]);
    let until = ostd::time::now_ns().saturating_add(1_000_000_000);
    let _ = s.connect_svc_until(id, 0, until);
    let end = ostd::time::now_ns().saturating_add(RUN_NS);
    let mut n = 0u8;
    while ostd::time::now_ns() < end && n < u8::MAX {
        n += 1;
        let mut buf = [0; 4];
        let path = name(n, &mut buf);
        let body = corpo(n);
        grava(s, dir, region, object, path, &body)?;
        confere(s, dir, region, object, path, &body)?;
        let a = Arquivo::abre(s, dir, VOLTA, object)?;
        region.bytes_mut().ok_or("região só leitura")?[0] = n;
        feito(a.file.write(&mut s.buffer, 0, 1))?;
        a.fecha(s)?;
    }
    ostd::debug::print_fmt(format_args!("fscli: caos: gravado ({n} voltas)"));
    Ok(())
}

fn reread(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    let mut last = 0;
    crate::read_all(s, dir, VOLTA, region, object, |_, b| {
        last = b[0];
        b.len() == 1
    })?;
    if last == 0 {
        return Err("nenhuma volta no disco");
    }
    for n in 1..=last {
        let mut buf = [0; 4];
        confere(s, dir, region, object, name(n, &mut buf), &corpo(n))?;
    }
    ostd::debug::print_fmt(format_args!("fscli: caos: relido igual ({last} voltas)"));
    Ok(())
}
