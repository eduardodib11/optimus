//! Os arquivos temporários com o texto das páginas, na pasta `web`: os mais
//! antigos saem quando passam de [`GUARDADOS`], e os de uma instância anterior,
//! na primeira gravação.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use fetchd::web_servidor::WebError;
use ostd::kabi::{Handle, Rights};
use ostd::svc::Session;
use ostd::vm::Mapping;

use crate::fs_cliente::{DirectoryCliente, FileCliente};

/// Quantas páginas ficam na pasta.
const GUARDADOS: usize = 16;
/// Prefixo dos arquivos que o `fetchd` cria, e só eles apaga.
const PREFIXO: &str = "pagina-";
/// Quanto esperar o `optfs`.
const FS_NS: u64 = 5_000_000_000;

fn prazo() -> u64 {
    ostd::time::now_ns().saturating_add(FS_NS)
}

/// Os nomes de uma listagem empacotada (`fs.oidl`).
fn nomes(mut b: &[u8]) -> Vec<(usize, &str)> {
    let mut v = Vec::new();
    while let Some(cabeca) = b.get(..10) {
        let fim = 10 + usize::from(cabeca[9]);
        let Some(nome) = b.get(10..fim) else { break };
        v.push((fim, core::str::from_utf8(nome).unwrap_or("")));
        b = &b[fim..];
    }
    v
}

pub struct Pasta {
    dir: Handle,
    /// O objeto do texto, que vai ao `optfs` por `attach`.
    objeto: Handle,
    criados: VecDeque<String>,
    limpa: bool,
    /// A pasta foi revogada: o `optfs` que a deu morreu, e só outra partida
    /// traz outra (T-894).
    pub gone: bool,
}

impl Pasta {
    pub const fn new(dir: Handle, objeto: Handle) -> Self {
        Self {
            dir,
            objeto,
            criados: VecDeque::new(),
            limpa: false,
            gone: false,
        }
    }

    const fn cliente(&self, ate: u64) -> DirectoryCliente {
        DirectoryCliente {
            ep: self.dir,
            prazo: ate,
        }
    }

    /// Apaga o que uma instância anterior deixou. Com o volume trancado, fica
    /// para a próxima.
    fn limpa(&mut self, s: &mut Session) {
        let dir = self.cliente(prazo());
        let mut antigos = Vec::new();
        let mut at = 0;
        loop {
            let Ok(Ok(pagina)) = dir.list(&mut s.buffer, "", at) else {
                return;
            };
            let lidos = nomes(pagina.as_slice());
            if lidos.is_empty() {
                break;
            }
            at += u32::try_from(lidos.len()).unwrap_or(u32::MAX);
            antigos.extend(
                lidos
                    .iter()
                    .filter(|(_, n)| n.starts_with(PREFIXO))
                    .map(|(_, n)| n.to_string()),
            );
        }
        for nome in antigos {
            let _ = dir.remove(&mut s.buffer, &nome);
        }
        self.limpa = true;
    }

    /// Grava os `len` primeiros bytes do texto num arquivo novo e devolve o
    /// caminho dele na pasta do usuário.
    pub fn grava(
        &mut self,
        s: &mut Session,
        texto: &mut Mapping,
        len: usize,
    ) -> Result<String, WebError> {
        if !self.limpa {
            self.limpa(s);
        }
        while self.criados.len() >= GUARDADOS {
            if let Some(velho) = self.criados.pop_front() {
                let _ = self.cliente(prazo()).remove(&mut s.buffer, &velho);
            }
        }
        let mut sorteio = [0; 8];
        ostd::rand::secure_fill(&mut sorteio).map_err(|_| WebError::Storage)?;
        let nome = format!("{PREFIXO}{:016x}.txt", u64::from_le_bytes(sorteio));
        let dir = self.cliente(prazo());
        dir.create(&mut s.buffer, &nome)
            .map_err(|e| {
                self.gone = e == ostd::kabi::Error::InvalidHandle;
                WebError::Storage
            })?
            .map_err(|_| WebError::Storage)?;
        self.criados.push_back(nome.clone());
        let ep = dir
            .open(&mut s.buffer, &nome)
            .map_err(|_| WebError::Storage)?
            .map_err(|_| WebError::Storage)?;
        let r = self.escreve(s, ep, texto, len);
        let _ = ostd::cap::delete(ep);
        r.map(|()| format!("web/{nome}"))
    }

    fn escreve(
        &self,
        s: &mut Session,
        ep: Handle,
        texto: &Mapping,
        len: usize,
    ) -> Result<(), WebError> {
        let arquivo = FileCliente { ep, prazo: prazo() };
        let direitos = Rights::MAP | Rights::READ | Rights::WRITE;
        let copia =
            ostd::cap::mint(self.objeto, direitos, 0, None).map_err(|_| WebError::Storage)?;
        let regiao = u32::try_from(texto.bytes().len()).map_err(|_| WebError::Storage)?;
        let len = u32::try_from(len).map_err(|_| WebError::Storage)?;
        arquivo
            .attach(&mut s.buffer, copia, regiao)
            .map_err(|_| WebError::Storage)?
            .map_err(|_| WebError::Storage)?;
        let gravou = arquivo.write(&mut s.buffer, 0, len);
        let _ = arquivo.close(&mut s.buffer);
        match gravou {
            Ok(Ok(())) => Ok(()),
            _ => Err(WebError::Storage),
        }
    }
}
