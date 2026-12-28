//! [`Disco`] sobre a pasta `/data/ai` do `optfs`: os segmentos são os arquivos
//! `seg-N`, a configuração é o arquivo `config`, o índice é o arquivo
//! `vetores`, e os bytes passam por uma região compartilhada.
//!
//! Sem o `optfs` (`PeerClosed`), ou com a pasta revogada porque ele reiniciou
//! (`InvalidHandle`, T-894), o processo sai, e o `svcmgr` o põe de volta com a
//! pasta nova.

use alloc::vec::Vec;

use ai_memory::{Disco, Falha};
use ostd::format;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::thread;
use ostd::vm::{Mapping, SELF};

use crate::fs_cliente::{DirectoryCliente, FileCliente, FsError};

const REGION_VA: u64 = 0x30_0000_0000;
/// Cabe um segmento inteiro (`MAX_SEGMENTO`) numa escrita.
const REGION: u32 = 64 * 1024;
/// O arquivo do índice de significado, ao lado dos segmentos.
const INDICE: &str = "vetores";

/// A pasta, com a sessão que fala com o `optfs`.
pub struct Pasta {
    pub sessao: Session,
    dir: DirectoryCliente,
    region: Mapping,
    object: Handle,
}

/// O erro do contrato; o do kernel é o `optfs` fora do ar.
fn chamada<T>(r: Result<Result<T, FsError>, Error>) -> Result<Result<T, FsError>, Falha> {
    match r {
        Ok(r) => Ok(r),
        Err(Error::PeerClosed | Error::InvalidHandle) => {
            ostd::debug::print("ai-memory: o optfs caiu, saindo");
            let _ = thread::exit_group(1);
            Err(Falha::Io)
        }
        Err(_) => Err(Falha::Io),
    }
}

const fn falha(e: FsError) -> Falha {
    match e {
        FsError::Locked => Falha::Trancado,
        FsError::NoSpace => Falha::Cheio,
        _ => Falha::Io,
    }
}

fn pronto<T>(r: Result<Result<T, FsError>, Error>) -> Result<T, Falha> {
    chamada(r)?.map_err(falha)
}

impl Pasta {
    /// A pasta `dir` do descritor de partida, com uma região de `quota`.
    pub fn nova(sessao: Session, dir: Handle, quota: Handle) -> Option<Self> {
        let object = ostd::cap::create(quota, ObjectType::MemoryObject, u64::from(REGION)).ok()?;
        let region = Mapping::new(
            SELF,
            object,
            REGION_VA,
            u64::from(REGION),
            ostd::kabi::vm::WRITE,
        )
        .ok()?;
        Some(Self {
            sessao,
            dir: DirectoryCliente::new(dir),
            region,
            object,
        })
    }

    /// Abre `name`, roda `f` com o arquivo ligado à região e o fecha.
    fn com_arquivo<R>(
        &mut self,
        name: &str,
        f: impl FnOnce(&mut Session, &FileCliente, &mut Mapping) -> Result<R, Falha>,
    ) -> Result<R, Falha> {
        let ep = pronto(self.dir.open(&mut self.sessao.buffer, name))?;
        let file = FileCliente::new(ep);
        let rights = Rights::MAP | Rights::READ | Rights::WRITE;
        let r = ostd::cap::mint(self.object, rights, 0, None)
            .map_err(|_| Falha::Io)
            .and_then(|copy| pronto(file.attach(&mut self.sessao.buffer, copy, REGION)))
            .and_then(|()| f(&mut self.sessao, &file, &mut self.region));
        let _ = chamada(file.close(&mut self.sessao.buffer));
        let _ = ostd::cap::delete(ep);
        r
    }

    /// Grava `dados` a partir de `em` no arquivo que já existe.
    fn escreve(&mut self, name: &str, em: u64, dados: &[u8]) -> Result<(), Falha> {
        let len = u32::try_from(dados.len()).map_err(|_| Falha::Io)?;
        if len > REGION {
            return Err(Falha::Io);
        }
        self.com_arquivo(name, |s, file, region| {
            let destino = region.bytes_mut().and_then(|b| b.get_mut(..dados.len()));
            destino.ok_or(Falha::Io)?.copy_from_slice(dados);
            pronto(file.write(&mut s.buffer, em, len))
        })
    }

    fn le_arquivo(&mut self, name: &str) -> Result<Vec<u8>, Falha> {
        self.com_arquivo(name, |s, file, region| {
            let mut tudo = Vec::new();
            loop {
                let em = tudo.len() as u64;
                let n = pronto(file.read(&mut s.buffer, em, REGION))?;
                if n == 0 {
                    return Ok(tudo);
                }
                let bytes = region.bytes().get(..n as usize).ok_or(Falha::Io)?;
                tudo.extend_from_slice(bytes);
                // Nenhum segmento passa da região: mais que isso não é nosso.
                if tudo.len() > REGION as usize {
                    return Ok(tudo);
                }
            }
        })
    }
}

impl Disco for Pasta {
    fn segmentos(&mut self) -> Result<Vec<u32>, Falha> {
        let mut numeros = Vec::new();
        let mut start = 0;
        loop {
            let list = pronto(self.dir.list(&mut self.sessao.buffer, "", start))?;
            let mut b = list.as_slice();
            if b.is_empty() {
                return Ok(numeros);
            }
            // Tipo, tamanho (u64), tamanho do nome e o nome (ver `fs.oidl`).
            while let Some(&[.., n]) = b.get(..10) {
                let fim = 10 + usize::from(n);
                let Some(nome) = b.get(10..fim) else { break };
                let seg = core::str::from_utf8(nome)
                    .ok()
                    .and_then(|n| n.strip_prefix("seg-"))
                    .and_then(|n| n.parse().ok());
                if let Some(seg) = seg {
                    numeros.push(seg);
                }
                start += 1;
                b = &b[fim..];
            }
        }
    }

    fn le(&mut self, n: u32) -> Result<Vec<u8>, Falha> {
        self.le_arquivo(&format!("seg-{n}"))
    }

    fn cria(&mut self, n: u32, dados: &[u8]) -> Result<(), Falha> {
        let nome = format!("seg-{n}");
        pronto(self.dir.create_labeled(
            &mut self.sessao.buffer,
            &nome,
            crate::fs_cliente::Origin::System,
        ))?;
        self.escreve(&nome, 0, dados)
    }

    fn acrescenta(&mut self, n: u32, em: usize, dados: &[u8]) -> Result<(), Falha> {
        self.escreve(&format!("seg-{n}"), em as u64, dados)
    }

    fn apaga(&mut self, n: u32) -> Result<(), Falha> {
        pronto(
            self.dir
                .remove(&mut self.sessao.buffer, &format!("seg-{n}")),
        )
    }

    fn le_config(&mut self) -> Result<Vec<u8>, Falha> {
        match chamada(self.dir.stat(&mut self.sessao.buffer, "config"))? {
            Ok(_) => self.le_arquivo("config"),
            Err(FsError::NotFound) => Ok(Vec::new()),
            Err(e) => Err(falha(e)),
        }
    }

    fn grava_config(&mut self, dados: &[u8]) -> Result<(), Falha> {
        match chamada(self.dir.create(&mut self.sessao.buffer, "config"))? {
            Ok(()) | Err(FsError::Exists) => self.escreve("config", 0, dados),
            Err(e) => Err(falha(e)),
        }
    }

    fn le_indice(&mut self, em: usize, max: usize) -> Result<Vec<u8>, Falha> {
        match chamada(self.dir.stat(&mut self.sessao.buffer, INDICE))? {
            Ok(_) => {}
            Err(FsError::NotFound) => return Ok(Vec::new()),
            Err(e) => return Err(falha(e)),
        }
        self.com_arquivo(INDICE, |s, file, region| {
            let mut tudo = Vec::new();
            while tudo.len() < max {
                let pede = u32::try_from(max - tudo.len())
                    .unwrap_or(REGION)
                    .min(REGION);
                let de = (em + tudo.len()) as u64;
                let n = pronto(file.read(&mut s.buffer, de, pede))? as usize;
                if n == 0 {
                    break;
                }
                let bytes = region.bytes().get(..n.min(max - tudo.len()));
                tudo.extend_from_slice(bytes.ok_or(Falha::Io)?);
            }
            Ok(tudo)
        })
    }

    fn grava_indice(&mut self, em: usize, dados: &[u8]) -> Result<(), Falha> {
        match chamada(self.dir.create(&mut self.sessao.buffer, INDICE))? {
            Ok(()) | Err(FsError::Exists) => self.escreve(INDICE, em as u64, dados),
            Err(e) => Err(falha(e)),
        }
    }

    fn apaga_indice(&mut self) -> Result<(), Falha> {
        match chamada(self.dir.remove(&mut self.sessao.buffer, INDICE))? {
            Ok(()) | Err(FsError::NotFound) => Ok(()),
            Err(e) => Err(falha(e)),
        }
    }

    fn descarta_snapshots(&mut self) -> Result<(), Falha> {
        pronto(self.dir.drop_ai_snapshots(&mut self.sessao.buffer))
    }
}
