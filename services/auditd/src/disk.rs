//! O [`Backend`] do serviço: os segmentos são arquivos da pasta `/data/audit`
//! do `optfs`, e quem assina é o `keyd`. Todo pedido a eles tem prazo: um que
//! não responde não prende o `auditd`, que diz `Unavailable`.

use auditd::{Backend, Unavailable};
use ostd::kabi::{Handle, Rights};
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

use crate::fs_cliente::{DirectoryCliente, FileCliente, FsError};
use crate::hash;
use crate::keyd_cliente::KeyringCliente;

const REGION_VA: u64 = 0x30_0000_0000;
/// A região por onde os bytes passam: cabe qualquer item.
const REGION: u32 = 4096;
/// Quanto esperar o `optfs` e o `keyd` em cada chamada.
const CALL_NS: u64 = 5_000_000_000;
/// Quanto esperar o `svcmgr` dar o endpoint do `keyd`.
const CONNECT_NS: u64 = 500_000_000;
/// Bytes do nome de um segmento: `e` e doze dígitos.
const NAME: usize = 13;
/// Cabeça de uma entrada da listagem (`fs.oidl`).
const ENTRY_HEAD: usize = 10;

fn deadline() -> u64 {
    ostd::time::now_ns().saturating_add(CALL_NS)
}

fn name(mut segment: u64) -> [u8; NAME] {
    let mut name = [b'0'; NAME];
    name[0] = b'e';
    for digit in name[1..].iter_mut().rev() {
        *digit = b'0' + (segment % 10) as u8;
        segment /= 10;
    }
    name
}

/// O número de um nome de segmento; `None` para outro arquivo.
fn number(name: &[u8]) -> Option<u64> {
    let digits = name.strip_prefix(b"e").filter(|d| d.len() == NAME - 1)?;
    digits.iter().try_fold(0, |n, d| {
        d.is_ascii_digit().then(|| n * 10 + u64::from(d - b'0'))
    })
}

pub struct Disk {
    pub session: Session,
    dir: Handle,
    region: Mapping,
    /// A cópia da região que vai em cada `attach`.
    lend: Handle,
    /// O segmento aberto e o endpoint dele.
    file: Option<(u64, Handle)>,
    keyd: Option<Handle>,
    /// A pasta foi revogada: o `optfs` que a deu morreu, e só outra partida
    /// traz outra (T-862).
    pub gone: bool,
}

impl Disk {
    pub fn new(session: Session, dir: Handle, quota: Handle) -> Option<Self> {
        let object = ostd::cap::create(
            quota,
            ostd::kabi::ObjectType::MemoryObject,
            u64::from(REGION),
        )
        .ok()?;
        let flags = ostd::kabi::vm::WRITE;
        let region = Mapping::new(SELF, object, REGION_VA, u64::from(REGION), flags).ok()?;
        let rights = Rights::MAP | Rights::READ | Rights::WRITE;
        let lend = ostd::cap::mint(object, rights, 0, None).ok()?;
        Some(Self {
            session,
            dir,
            region,
            lend,
            file: None,
            keyd: None,
            gone: false,
        })
    }

    fn folder(&self) -> DirectoryCliente {
        DirectoryCliente {
            ep: self.dir,
            prazo: deadline(),
        }
    }

    /// Solta o arquivo aberto.
    pub fn close(&mut self) {
        if let Some((_, ep)) = self.file.take() {
            let file = FileCliente {
                ep,
                prazo: deadline(),
            };
            let _ = file.close(&mut self.session.buffer);
            let _ = ostd::cap::delete(ep);
        }
    }

    /// O segmento aberto, com a região ligada; `None` se não existe e
    /// `create` é falso.
    fn open(&mut self, segment: u64, create: bool) -> Result<Option<FileCliente>, Unavailable> {
        if let Some((open, ep)) = self.file
            && open == segment
        {
            return Ok(Some(FileCliente {
                ep,
                prazo: deadline(),
            }));
        }
        self.close();
        let name = name(segment);
        let path = core::str::from_utf8(&name).map_err(|_| Unavailable)?;
        let folder = self.folder();
        let mut open = folder.open(&mut self.session.buffer, path);
        if matches!(open, Ok(Err(FsError::NotFound))) {
            if !create {
                return Ok(None);
            }
            folder
                .create(&mut self.session.buffer, path)
                .map_err(|_| Unavailable)?
                .map_err(|_| Unavailable)?;
            open = folder.open(&mut self.session.buffer, path);
        }
        let ep = open.map_err(|_| Unavailable)?.map_err(|_| Unavailable)?;
        self.file = Some((segment, ep));
        let file = FileCliente {
            ep,
            prazo: deadline(),
        };
        let attached = file.attach(&mut self.session.buffer, self.lend, REGION);
        if !matches!(attached, Ok(Ok(()))) {
            self.close();
            return Err(Unavailable);
        }
        Ok(Some(file))
    }

    /// O resultado de uma chamada ao arquivo: num erro ele é solto, porque o
    /// `optfs` pode ter reiniciado.
    fn done<T>(
        &mut self,
        result: Result<Result<T, FsError>, ostd::kabi::Error>,
    ) -> Result<T, Unavailable> {
        if let Ok(Ok(v)) = result {
            return Ok(v);
        }
        self.close();
        Err(Unavailable)
    }

    /// O `keyd`, se está de pé. Uma tentativa só.
    fn keyring(&mut self) -> Option<KeyringCliente> {
        if self.keyd.is_none() {
            let until = ostd::time::now_ns().saturating_add(CONNECT_NS);
            let id = hash(b"optimus.keyd.Keyring@1");
            self.keyd = self.session.connect_svc_until(id, 2, until).ok()?.ok();
        }
        let ep = self.keyd?;
        Some(KeyringCliente {
            ep,
            prazo: deadline(),
        })
    }

    /// Solta o endpoint do `keyd` se a chamada não chegou a ele.
    fn answered<T>(&mut self, result: Result<T, ostd::kabi::Error>) -> Option<T> {
        if result.is_err()
            && let Some(old) = self.keyd.take()
        {
            let _ = ostd::cap::delete(old);
        }
        result.ok()
    }
}

impl Backend for Disk {
    fn newest(&mut self) -> Result<u64, Unavailable> {
        let folder = self.folder();
        let (mut start, mut newest) = (0, 0);
        loop {
            let page = folder
                .list(&mut self.session.buffer, "", start)
                .map_err(|e| {
                    // Sem pasta no descritor o handle é zero: partir de novo
                    // não a traria.
                    self.gone = e == ostd::kabi::Error::InvalidHandle && self.dir.raw() != 0;
                    Unavailable
                })?
                .map_err(|_| Unavailable)?;
            let mut rest = page.as_slice();
            if rest.is_empty() {
                return Ok(newest);
            }
            while let Some(head) = rest.get(..ENTRY_HEAD) {
                let end = ENTRY_HEAD + usize::from(head[9]);
                let entry = rest.get(ENTRY_HEAD..end).ok_or(Unavailable)?;
                newest = newest.max(number(entry).unwrap_or(0));
                rest = &rest[end..];
                start += 1;
            }
        }
    }

    fn read(
        &mut self,
        segment: u64,
        offset: u64,
        buf: &mut [u8],
    ) -> Result<Option<usize>, Unavailable> {
        let Some(file) = self.open(segment, false)? else {
            return Ok(None);
        };
        let mut got = 0;
        while got < buf.len() {
            let want = u32::try_from(buf.len() - got).map_or(REGION, |n| n.min(REGION));
            let read = file.read(&mut self.session.buffer, offset + got as u64, want);
            let n = self.done(read)? as usize;
            if n == 0 {
                break;
            }
            let part = self.region.bytes().get(..n).ok_or(Unavailable)?;
            buf.get_mut(got..got + n)
                .ok_or(Unavailable)?
                .copy_from_slice(part);
            got += n;
        }
        Ok(Some(got))
    }

    fn write(&mut self, segment: u64, offset: u64, data: &[u8]) -> Result<(), Unavailable> {
        let file = self.open(segment, true)?.ok_or(Unavailable)?;
        let region = self.region.bytes_mut().ok_or(Unavailable)?;
        region
            .get_mut(..data.len())
            .ok_or(Unavailable)?
            .copy_from_slice(data);
        let len = u32::try_from(data.len()).map_err(|_| Unavailable)?;
        let written = file.write(&mut self.session.buffer, offset, len);
        self.done(written)
    }

    fn truncate(&mut self, segment: u64, len: u64) -> Result<(), Unavailable> {
        let file = self.open(segment, false)?.ok_or(Unavailable)?;
        let cut = file.truncate(&mut self.session.buffer, len);
        self.done(cut)
    }

    fn public_key(&mut self) -> Option<[u8; 32]> {
        let keyd = self.keyring()?;
        let answer = keyd.audit_key(&mut self.session.buffer);
        self.answered(answer)?.ok()?.as_slice().try_into().ok()
    }

    fn sign(&mut self, epoch: u64, first: u64, last: u64, head: &[u8; 32]) -> Option<[u8; 64]> {
        let keyd = self.keyring()?;
        let answer = keyd.sign_audit(&mut self.session.buffer, epoch, first, last, head);
        self.answered(answer)?.ok()?.as_slice().try_into().ok()
    }
}
