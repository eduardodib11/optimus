//! A pasta `/data/policy` pelo lado de quem grava (ADR 0099): o `arquivista`
//! faz o papel do usuário, que na imagem de sempre ainda não tem onde escrever
//! as regras.

use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

use crate::fs_cliente::{DirectoryCliente, FileCliente, FsError};

const REGION_VA: u64 = 0x30_0000_0000;
const REGION: u32 = 4096;

pub struct Pasta {
    dir: DirectoryCliente,
    region: Mapping,
    lend: Handle,
}

impl Pasta {
    pub fn new(s: &Session) -> Option<Self> {
        let dir = s.boot.folder(crate::hash(b"/data/policy"))?;
        let quota = Handle::from_raw(s.boot.quota()?);
        let size = u64::from(REGION);
        let object = ostd::cap::create(quota, ObjectType::MemoryObject, size).ok()?;
        let region = Mapping::new(SELF, object, REGION_VA, size, ostd::kabi::vm::WRITE).ok()?;
        let rights = Rights::MAP | Rights::READ | Rights::WRITE;
        let lend = ostd::cap::mint(object, rights, 0, None).ok()?;
        Some(Self {
            dir: DirectoryCliente::new(Handle::from_raw(dir)),
            region,
            lend,
        })
    }

    /// Troca o conteúdo de `name`, criando-o.
    pub fn write(&mut self, s: &mut Session, name: &str, text: &str) -> bool {
        let made = self.dir.create(&mut s.buffer, name);
        if !matches!(made, Ok(Ok(()) | Err(FsError::Exists))) {
            return false;
        }
        let Ok(Ok(ep)) = self.dir.open(&mut s.buffer, name) else {
            return false;
        };
        let file = FileCliente::new(ep);
        let Ok(len) = u32::try_from(text.len()) else {
            return false;
        };
        let copied = self
            .region
            .bytes_mut()
            .and_then(|r| r.get_mut(..text.len()))
            .map(|r| r.copy_from_slice(text.as_bytes()));
        let ok = copied.is_some()
            && file.attach(&mut s.buffer, self.lend, REGION) == Ok(Ok(()))
            && file.truncate(&mut s.buffer, 0) == Ok(Ok(()))
            && file.write(&mut s.buffer, 0, len) == Ok(Ok(()));
        let _ = file.close(&mut s.buffer);
        let _ = ostd::cap::delete(ep);
        ok
    }

    pub fn remove(&mut self, s: &mut Session, name: &str) -> bool {
        self.dir.remove(&mut s.buffer, name) == Ok(Ok(()))
    }
}
