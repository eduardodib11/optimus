//! A pasta `/data/policy` no `optfs` (ADR 0099), só de leitura. Os pedidos de
//! uma leitura têm um prazo só: um `optfs` que não responde não prende o
//! `policyd`, e o que não foi lido conta como ilegível.

use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};
use policyd::user::{Folder, Unreadable};

use crate::fs_cliente::{DirectoryCliente, FileCliente, FsError};

const REGION_VA: u64 = 0x30_0000_0000;
/// A região por onde os bytes passam.
const REGION: u32 = 4096;
/// Quanto esperar o `close`, mesmo com o prazo da leitura vencido: sem ele o
/// `optfs` fica com a vaga do arquivo.
const CLOSE_NS: u64 = 500_000_000;

pub struct PolicyDir {
    dir: Handle,
    region: Mapping,
    /// A cópia da região que vai em cada `attach`.
    lend: Handle,
    /// A pasta foi revogada: o `optfs` que a deu morreu, e só outra partida
    /// traz outra (T-862).
    pub gone: bool,
}

impl PolicyDir {
    pub fn new(dir: Handle, quota: Handle) -> Option<Self> {
        let size = u64::from(REGION);
        let object = ostd::cap::create(quota, ObjectType::MemoryObject, size).ok()?;
        let region = Mapping::new(SELF, object, REGION_VA, size, ostd::kabi::vm::WRITE).ok()?;
        let rights = Rights::MAP | Rights::READ | Rights::WRITE;
        let lend = ostd::cap::mint(object, rights, 0, None).ok()?;
        Some(Self {
            dir,
            region,
            lend,
            gone: false,
        })
    }

    /// A pasta, para ler até `until`.
    pub fn reading<'a>(&'a mut self, session: &'a mut Session, until: u64) -> Reading<'a> {
        Reading {
            dir: self,
            session,
            until,
        }
    }
}

pub struct Reading<'a> {
    dir: &'a mut PolicyDir,
    session: &'a mut Session,
    until: u64,
}

impl Reading<'_> {
    /// Copia o começo do arquivo aberto em `file` para `into`.
    fn copy(&mut self, file: &FileCliente, into: &mut [u8]) -> Result<usize, Unreadable> {
        let attached = file.attach(&mut self.session.buffer, self.dir.lend, REGION);
        if !matches!(attached, Ok(Ok(()))) {
            return Err(Unreadable);
        }
        let mut got = 0;
        while got < into.len() {
            let want = u32::try_from(into.len() - got).map_or(REGION, |n| n.min(REGION));
            let Ok(Ok(n)) = file.read(&mut self.session.buffer, got as u64, want) else {
                return Err(Unreadable);
            };
            let n = n as usize;
            if n == 0 {
                break;
            }
            let part = self.dir.region.bytes().get(..n).ok_or(Unreadable)?;
            into.get_mut(got..got + n)
                .ok_or(Unreadable)?
                .copy_from_slice(part);
            got += n;
        }
        Ok(got)
    }
}

impl Folder for Reading<'_> {
    fn read(&mut self, name: &str, into: &mut [u8]) -> Result<Option<usize>, Unreadable> {
        let dir = DirectoryCliente {
            ep: self.dir.dir,
            prazo: self.until,
        };
        let ep = match dir.open(&mut self.session.buffer, name) {
            Ok(Ok(ep)) => ep,
            Ok(Err(FsError::NotFound)) => return Ok(None),
            Err(e) => {
                self.dir.gone = e == ostd::kabi::Error::InvalidHandle;
                return Err(Unreadable);
            }
            Ok(Err(_)) => return Err(Unreadable),
        };
        let mut file = FileCliente {
            ep,
            prazo: self.until,
        };
        let copied = self.copy(&file, into);
        file.prazo = ostd::time::now_ns().saturating_add(CLOSE_NS);
        let _ = file.close(&mut self.session.buffer);
        let _ = ostd::cap::delete(ep);
        copied.map(Some)
    }
}
