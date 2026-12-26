//! A parte que grava (T-815), na pasta `rw`: no volume semeado, uma volta
//! completa e as recusas da pasta `ro`; num volume novo, a suíte `persist`
//! (grava, relê em outra época, relê as duas).

use ostd::kabi::{Handle, Rights};
use ostd::svc::Session;
use ostd::vec::Vec;
use ostd::vm::Mapping;

use crate::fs_cliente::{DirectoryCliente, FileCliente, FsError, Origin};
use crate::{REGION, names, read_all};

/// Texto que não pode aparecer em claro no disco (o `xtask` procura).
const SEGREDO: &[u8] = b"segredo-do-usuario-optfs-cifrado-T815";
const TAMANHO: usize = 5000;

pub fn corpo(seed: u8) -> Vec<u8> {
    let mut v: Vec<u8> = (0..TAMANHO)
        .map(|i| (i as u8).wrapping_mul(5).wrapping_add(seed))
        .collect();
    v[..SEGREDO.len()].copy_from_slice(SEGREDO);
    v
}

pub fn feito(r: Result<Result<(), FsError>, ostd::kabi::Error>) -> Result<(), &'static str> {
    match r {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err("mudança recusada"),
        Err(_) => Err("chamada de mudança"),
    }
}

fn recusado(
    r: Result<Result<(), FsError>, ostd::kabi::Error>,
    want: FsError,
) -> Result<(), &'static str> {
    match r {
        Ok(Err(e)) if e == want => Ok(()),
        _ => Err("devia recusar a mudança"),
    }
}

/// Uma sessão de escrita num arquivo.
pub struct Arquivo {
    ep: Handle,
    pub file: FileCliente,
}

impl Arquivo {
    pub fn abre(
        s: &mut Session,
        dir: &DirectoryCliente,
        path: &str,
        object: Handle,
    ) -> Result<Self, &'static str> {
        let ep = dir
            .open(&mut s.buffer, path)
            .map_err(|_| "chamada open")?
            .map_err(|_| "open recusado")?;
        let file = FileCliente::new(ep);
        let rights = Rights::MAP | Rights::READ | Rights::WRITE;
        let copy = ostd::cap::mint(object, rights, 0, None).map_err(|_| "mint")?;
        feito(file.attach(&mut s.buffer, copy, REGION))?;
        Ok(Self { ep, file })
    }

    pub fn fecha(self, s: &mut Session) -> Result<(), &'static str> {
        feito(self.file.close(&mut s.buffer))?;
        let _ = ostd::cap::delete(self.ep);
        Ok(())
    }
}

/// Cria `path` com `data` (até o tamanho da região).
pub fn grava(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
    path: &str,
    data: &[u8],
) -> Result<(), &'static str> {
    feito(dir.create(&mut s.buffer, path))?;
    let a = Arquivo::abre(s, dir, path, object)?;
    region.bytes_mut().ok_or("região só leitura")?[..data.len()].copy_from_slice(data);
    feito(a.file.write(&mut s.buffer, 0, data.len() as u32))?;
    feito(a.file.sync(&mut s.buffer))?;
    a.fecha(s)
}

pub fn confere(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &Mapping,
    object: Handle,
    path: &str,
    want: &[u8],
) -> Result<(), &'static str> {
    let n = read_all(s, dir, path, region, object, |at, b| {
        want.get(at as usize..at as usize + b.len()) == Some(b)
    })?;
    if n != want.len() as u64 {
        return Err("tamanho errado");
    }
    Ok(())
}

fn s8(p: &[u8]) -> &str {
    core::str::from_utf8(p).unwrap_or("")
}

/// Cria, renomeia, corta e apaga dentro de `base`, com as recusas.
fn volta(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
    base: &str,
) -> Result<(), &'static str> {
    let path = |name: &str| {
        let mut p = Vec::from(base.as_bytes());
        p.push(b'/');
        p.extend_from_slice(name.as_bytes());
        p
    };
    let (dir_x, rascunho, nota, lixo, dentro) = (
        path("x"),
        path("rascunho"),
        path("nota"),
        path("lixo"),
        path("x/dentro"),
    );
    feito(dir.mkdir(&mut s.buffer, s8(&dir_x)))?;
    grava(s, dir, region, object, s8(&rascunho), &corpo(2))?;
    let a = Arquivo::abre(s, dir, s8(&rascunho), object)?;
    feito(a.file.truncate(&mut s.buffer, 3))?;
    a.fecha(s)?;
    feito(dir.rename(&mut s.buffer, s8(&rascunho), s8(&nota)))?;
    confere(s, dir, region, object, s8(&nota), &corpo(2)[..3])?;
    recusado(dir.create(&mut s.buffer, s8(&nota)), FsError::Exists)?;
    recusado(dir.create(&mut s.buffer, "../fora"), FsError::BadPath)?;
    recusado(
        dir.rename(&mut s.buffer, base, s8(&dentro)),
        FsError::BadPath,
    )?;
    recusado(dir.remove(&mut s.buffer, base), FsError::NotEmpty)?;
    feito(dir.create(&mut s.buffer, s8(&lixo)))?;
    feito(dir.remove(&mut s.buffer, s8(&lixo)))?;
    recusado(dir.remove(&mut s.buffer, s8(&lixo)), FsError::NotFound)?;
    feito(dir.remove(&mut s.buffer, s8(&dir_x)))
}

/// Na pasta `ro`, nada muda (ADR 0083, item 2).
fn so_leitura(s: &mut Session, ro: &DirectoryCliente, object: Handle) -> Result<(), &'static str> {
    let nota = "docs/nota.txt";
    recusado(ro.create(&mut s.buffer, "novo"), FsError::ReadOnly)?;
    recusado(ro.mkdir(&mut s.buffer, "novo"), FsError::ReadOnly)?;
    recusado(ro.rename(&mut s.buffer, nota, "novo"), FsError::ReadOnly)?;
    recusado(ro.remove(&mut s.buffer, nota), FsError::ReadOnly)?;
    let a = Arquivo::abre(s, ro, nota, object)?;
    recusado(a.file.write(&mut s.buffer, 0, 1), FsError::ReadOnly)?;
    recusado(a.file.truncate(&mut s.buffer, 0), FsError::ReadOnly)?;
    a.fecha(s)
}

fn origem(
    s: &mut Session,
    dir: &DirectoryCliente,
    path: &str,
    want: Origin,
) -> Result<(), &'static str> {
    match dir.origin(&mut s.buffer, path) {
        Ok(Ok(got)) if got == want => Ok(()),
        _ => Err("origem errada"),
    }
}

/// A origem (T-817): só cresce, e a fixada no manifesto (`baixados`, sempre
/// `External`) vale no lugar da declarada.
fn origens(
    s: &mut Session,
    rw: &DirectoryCliente,
    fixa: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    let dono = Origin(Origin::User.0 | Origin::Ai.0);
    feito(rw.create_labeled(&mut s.buffer, "origem", Origin::User))?;
    origem(s, rw, "origem", Origin::User)?;
    let a = Arquivo::abre(s, rw, "origem", object)?;
    region.bytes_mut().ok_or("região só leitura")?[..4].copy_from_slice(b"dado");
    feito(a.file.write_labeled(&mut s.buffer, 0, 4, Origin::Ai))?;
    origem(s, rw, "origem", dono)?;
    // Sem declarar, o que se grava é de fora; cortar não limpa.
    feito(a.file.write(&mut s.buffer, 0, 4))?;
    feito(a.file.truncate(&mut s.buffer, 0))?;
    a.fecha(s)?;
    feito(rw.rename(&mut s.buffer, "origem", "renomeado"))?;
    origem(s, rw, "renomeado", Origin(dono.0 | Origin::External.0))?;
    feito(fixa.create_labeled(&mut s.buffer, "pagina", Origin::User))?;
    let a = Arquivo::abre(s, fixa, "pagina", object)?;
    feito(a.file.write_labeled(&mut s.buffer, 0, 4, Origin::User))?;
    a.fecha(s)?;
    origem(s, fixa, "pagina", Origin::External)
}

/// Sobre o volume semeado: as recusas em `ro` e a volta em `rw`.
pub fn no_volume_semeado(
    s: &mut Session,
    ro: &DirectoryCliente,
    rw: &DirectoryCliente,
    fixa: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    so_leitura(s, ro, object)?;
    // O volume do `xtask` não tem etiquetas: tudo é de fora.
    origem(s, ro, "docs/nota.txt", Origin::External)?;
    origens(s, rw, fixa, region, object)?;
    feito(rw.mkdir(&mut s.buffer, "docs"))?;
    volta(s, rw, region, object, "docs")?;
    confere(s, rw, region, object, "docs/nota", &corpo(2)[..3])?;
    ostd::debug::print("fscli: escrito: ok");
    Ok(())
}

/// Os três boots da suíte `persist`, pelo que o volume já tem.
pub fn persiste(
    s: &mut Session,
    dir: &DirectoryCliente,
    region: &mut Mapping,
    object: Handle,
) -> Result<(), &'static str> {
    let list = dir
        .list(&mut s.buffer, "", 0)
        .map_err(|_| "chamada list")?
        .map_err(|_| "list recusado")?;
    if names(list.as_slice()).is_empty() {
        feito(dir.mkdir(&mut s.buffer, "casa"))?;
        grava(s, dir, region, object, "casa/segredo.txt", &corpo(1))?;
        volta(s, dir, region, object, "casa")?;
        feito(dir.create_labeled(&mut s.buffer, "casa/dono", Origin::User))?;
        ostd::debug::print("fscli: gravado");
        return Ok(());
    }
    confere(s, dir, region, object, "casa/segredo.txt", &corpo(1))?;
    confere(s, dir, region, object, "casa/nota", &corpo(2)[..3])?;
    // A origem atravessa o reinício.
    origem(s, dir, "casa/dono", Origin::User)?;
    origem(s, dir, "casa/nota", Origin::External)?;
    let depois = dir
        .stat(&mut s.buffer, "casa/depois.txt")
        .map_err(|_| "chamada stat")?;
    if depois.is_err() {
        grava(s, dir, region, object, "casa/depois.txt", &corpo(3))?;
        ostd::debug::print("fscli: relido igual");
    } else {
        confere(s, dir, region, object, "casa/depois.txt", &corpo(3))?;
        ostd::debug::print("fscli: duas épocas lidas");
    }
    Ok(())
}
