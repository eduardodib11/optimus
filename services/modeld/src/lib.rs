//! `modeld` (T-827; ADR 0081, item 2, e ADR 0084, item 7): a escolha e a
//! conferência dos pacotes `.omdl` do volume `models`. Aqui fica tudo o que
//! não toca no kernel, testado no host.
//!
//! O volume é público e só de leitura (ADR 0083, item 8), mas o conteúdo não
//! é confiável: a assinatura cobre o manifesto, e o manifesto leva o BLAKE3
//! do GGUF. A assinatura é conferida antes de gastar páginas grandes, e o
//! hash, já na memória final, que ninguém mais escreve.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use optfs::{Allocator, BlockIo, Fs, ObjKind, Tx};
use optfs_format::{Integrity, Sha256};

#[cfg(test)]
mod testes;

/// Tamanho de uma página grande (ADR 0082).
pub const PAGINA: u64 = 2 << 20;
/// A arquitetura do codificador de embeddings no manifesto (ADR 0088).
pub const CODIFICADOR: &str = "modern-bert";
/// Maior nome de modelo, o de `Model.nome`.
pub const NOME: usize = 64;
/// Bytes lidos de cada vez.
const PEDACO: usize = 64 << 10;
/// Diretório raiz do volume.
const RAIZ: u64 = 1;

/// Por que um volume ou um pacote não serve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recusa {
    /// O volume não monta, não é o de modelos ou a leitura falhou.
    Volume,
    /// Cabeçalho, manifesto ou assinatura recusados.
    Pacote(omdl::Error),
    /// O GGUF não é o que o manifesto assinado diz.
    Conteudo,
}

impl fmt::Display for Recusa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Volume => f.write_str("volume ilegível"),
            Self::Pacote(e) => write!(f, "pacote {e:?}"),
            Self::Conteudo => f.write_str("hash diferente do manifesto"),
        }
    }
}

/// Se o nome é o de um pacote: a extensão exata, como o `xtask` grava.
fn e_pacote(nome: &str) -> bool {
    nome.rsplit_once('.').is_some_and(|(_, ext)| ext == "omdl")
}

/// Um pacote com a assinatura conferida. O conteúdo ainda não foi.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pacote {
    obj: u64,
    off: u64,
    blake3: [u8; 32],
    /// O nome do manifesto.
    pub nome: String,
    /// A arquitetura do manifesto.
    pub arquitetura: String,
    /// Tamanho do GGUF.
    pub gguf: u64,
}

impl Pacote {
    /// Tamanho do objeto de páginas grandes que recebe o GGUF.
    #[must_use]
    pub fn objeto(&self) -> u64 {
        self.gguf.div_ceil(PAGINA).saturating_mul(PAGINA)
    }

    /// Se é o codificador de embeddings, e não um decodificador.
    #[must_use]
    pub fn codificador(&self) -> bool {
        self.arquitetura == CODIFICADOR
    }
}

/// Os pacotes de um volume.
#[derive(Debug, Default)]
pub struct Lista {
    /// Os de assinatura válida, o maior primeiro: é o perfil mais alto que a
    /// máquina pode levar.
    pub pacotes: Vec<Pacote>,
    /// Os recusados, para o log.
    pub recusados: Vec<(String, Recusa)>,
}

/// O volume `models` aberto para leitura.
pub struct Volume<'a, IO: BlockIo, H: Sha256> {
    tx: Tx<'a, IO, H>,
    fs: Fs,
}

/// Monta o volume de `io` e chama `f` com ele.
///
/// # Errors
/// [`Recusa::Volume`] se não há um superbloco válido do modo de integridade
/// por hash, que é o do volume público; o resto é o de `f`.
pub fn com_volume<IO: BlockIo, H: Sha256, T>(
    io: &mut IO,
    h: &H,
    f: impl FnOnce(&mut Volume<'_, IO, H>) -> Result<T, Recusa>,
) -> Result<T, Recusa> {
    let montado = optfs::mount(io, h).map_err(|_| Recusa::Volume)?;
    let sb = montado.sb;
    if sb.integrity != Integrity::Hash {
        return Err(Recusa::Volume);
    }
    let mut alloc = Allocator::new(io.blocks());
    let fs = Fs::from_root(sb.root, omdl::FS_NAME_KEY);
    let tx = Tx::new(io, h, &mut alloc, sb.txg.saturating_add(1), 1);
    f(&mut Volume { tx, fs })
}

impl<IO: BlockIo, H: Sha256> Volume<'_, IO, H> {
    /// Exatamente `len` bytes de `obj` a partir de `off`.
    fn ler(&mut self, obj: u64, off: u64, len: usize) -> Result<Vec<u8>, Recusa> {
        let lido = self.fs.read(&mut self.tx, obj, off, len);
        match lido {
            Ok(v) if v.len() == len => Ok(v),
            _ => Err(Recusa::Volume),
        }
    }

    /// Confere o cabeçalho, o manifesto e a assinatura de um arquivo.
    fn conferir(&mut self, obj: u64, chaves: &[[u8; 32]]) -> Result<Pacote, Recusa> {
        let formato = Recusa::Pacote;
        let tamanho = self
            .fs
            .stat(&mut self.tx, obj)
            .map_err(|_| Recusa::Volume)?;
        let tamanho = tamanho.size;
        if tamanho < omdl::HEADER_LEN as u64 {
            return Err(formato(omdl::Error::Size));
        }
        let cab = self.ler(obj, 0, omdl::HEADER_LEN)?;
        let cab = cab.first_chunk().ok_or(Recusa::Volume)?;
        let cab = omdl::Header::parse(cab, tamanho).map_err(formato)?;
        let manifesto = self.ler(obj, omdl::HEADER_LEN as u64, cab.manifest_len as usize)?;
        let assinaturas = self.ler(obj, cab.sig_off(), cab.sig_len as usize)?;
        let policy = omdl::Policy::Development;
        omdl::verify(&manifesto, &assinaturas, chaves, policy).map_err(formato)?;
        let m = omdl::Manifest::parse(&manifesto).map_err(formato)?;
        if m.gguf_len != cab.gguf_len {
            return Err(formato(omdl::Error::Size));
        }
        if m.name.is_empty() || m.name.len() > NOME {
            return Err(formato(omdl::Error::Manifest));
        }
        Ok(Pacote {
            obj,
            off: cab.gguf_off,
            blake3: m.gguf_blake3,
            nome: m.name.to_string(),
            arquitetura: m.arch.to_string(),
            gguf: cab.gguf_len,
        })
    }

    /// Os arquivos `.omdl` da raiz, conferidos contra `chaves`.
    ///
    /// # Errors
    /// [`Recusa::Volume`] se a raiz não pode ser lida.
    pub fn listar(&mut self, chaves: &[[u8; 32]]) -> Result<Lista, Recusa> {
        let entradas = self.fs.readdir(&mut self.tx, RAIZ);
        let mut lista = Lista::default();
        for (nome, obj, kind) in entradas.map_err(|_| Recusa::Volume)? {
            if kind != ObjKind::File || !e_pacote(&nome) {
                continue;
            }
            match self.conferir(obj, chaves) {
                Ok(p) => lista.pacotes.push(p),
                Err(e) => lista.recusados.push((nome, e)),
            }
        }
        lista
            .pacotes
            .sort_by(|a, b| b.gguf.cmp(&a.gguf).then_with(|| a.nome.cmp(&b.nome)));
        Ok(lista)
    }

    /// Copia o GGUF de `p` para o começo de `destino` e confere o BLAKE3 sobre
    /// o que ficou lá.
    ///
    /// # Errors
    /// [`Recusa::Conteudo`] se o hash não é o assinado, [`Recusa::Volume`] se
    /// a leitura falha ou `destino` é pequeno.
    pub fn carregar(&mut self, p: &Pacote, destino: &mut [u8]) -> Result<(), Recusa> {
        let len = usize::try_from(p.gguf).map_err(|_| Recusa::Volume)?;
        let destino = destino.get_mut(..len).ok_or(Recusa::Volume)?;
        for (i, pedaco) in destino.chunks_mut(PEDACO).enumerate() {
            let off = p.off + (i * PEDACO) as u64;
            pedaco.copy_from_slice(&self.ler(p.obj, off, pedaco.len())?);
        }
        if optcrypt::blake3::hash(destino) == p.blake3 {
            Ok(())
        } else {
            Err(Recusa::Conteudo)
        }
    }
}
