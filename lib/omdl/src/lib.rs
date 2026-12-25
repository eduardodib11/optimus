//! Pacote de modelo `.omdl` (ADR 0084, item 6).
//!
//! ```text
//! cabeçalho (64 bytes) | manifesto | zeros | GGUF | assinaturas
//! ```
//!
//! O GGUF começa em múltiplo de 2 MiB, para o `modeld` o entregar em páginas
//! grandes. O manifesto leva o BLAKE3 do GGUF, e a assinatura cobre o
//! manifesto. Inteiros em little-endian.
//!
//! **Cabeçalho:** `OMDL`, versão `u16`, reservado `u16`, tamanho do manifesto
//! `u32`, tamanho das assinaturas `u32`, deslocamento e tamanho do GGUF
//! (`u64`), deslocamento das assinaturas `u64`, 24 bytes de zeros.
//!
//! **Manifesto:** BLAKE3 (32), tamanho do GGUF `u64`, RAM mínima em MiB `u32`
//! e os textos nome, arquitetura, quantização, licença e avaliações, cada um
//! com o tamanho em `u16` à frente.
//!
//! **Assinaturas:** por entrada, algoritmo `u16` (1: Ed25519; 2: reservado
//! para ML-DSA-65), tamanho `u16` e os bytes.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use optcrypt::{ed25519, secret::Secret};

#[cfg(test)]
mod tests;

/// Tamanho do cabeçalho.
pub const HEADER_LEN: usize = 64;
/// Alinhamento do GGUF no arquivo.
pub const GGUF_ALIGN: u64 = 2 << 20;
/// Maior manifesto aceito.
pub const MAX_MANIFEST: usize = 4096;
/// Maior bloco de assinaturas aceito (cabe a híbrida do M10).
pub const MAX_SIGS: usize = 8192;
/// Tamanho do bloco com só a assinatura Ed25519.
pub const SIG_ED25519_LEN: usize = 4 + ed25519::SIG_LEN;
/// Chave pública **de teste**, cuja semente está no `xtask`. Não vale para
/// release.
pub const TEST_PUBLIC_KEY: [u8; ed25519::PUBLIC_LEN] = [
    0xa0, 0x7c, 0xaf, 0x3c, 0x5d, 0x09, 0x13, 0x44, 0x8b, 0x1a, 0xd6, 0x93, 0x0c, 0x7b, 0xca, 0xb5,
    0xd7, 0x4d, 0x97, 0xdb, 0x0a, 0xd6, 0xbd, 0xac, 0x2d, 0x8a, 0x27, 0xb1, 0xd6, 0xaf, 0x22, 0xf6,
];
/// Chave do hash de nomes do volume `models`: o volume é público (ADR 0083,
/// item 8), então ela também é.
pub const FS_NAME_KEY: [u8; 32] = *b"optimus.models: volume publico\0\0";

const MAGIC: [u8; 4] = *b"OMDL";
const VERSION: u16 = 1;
const ALG_ED25519: u16 = 1;
const _: () = assert!(ed25519::SIG_LEN == 64);
const DOMAIN: &[u8] = b"optimus.omdl.v1\0";

/// Por que um pacote foi recusado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Não é um `.omdl` desta versão, ou um campo reservado não é zero.
    Format,
    /// Tamanho ou deslocamento que não confere com o arquivo.
    Size,
    /// Manifesto cortado, com sobra ou com texto inválido.
    Manifest,
    /// Sem assinatura válida de uma chave aceita.
    Signature,
    /// Release exige a assinatura híbrida (ADR 0018), que chega no M10.
    HybridRequired,
}

/// Para que o pacote vai ser usado.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    /// Aceita só Ed25519.
    Development,
    /// Exige a híbrida; hoje recusa tudo.
    Release,
}

/// Cabeçalho do pacote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    /// Tamanho do manifesto, que começa em [`HEADER_LEN`].
    pub manifest_len: u32,
    /// Onde o GGUF começa.
    pub gguf_off: u64,
    /// Tamanho do GGUF.
    pub gguf_len: u64,
    /// Tamanho do bloco de assinaturas, logo depois do GGUF.
    pub sig_len: u32,
}

impl Header {
    /// Cabeçalho de um pacote com as partes destes tamanhos.
    ///
    /// # Errors
    /// [`Error::Size`] se uma parte é vazia ou grande demais.
    pub fn new(manifest_len: usize, gguf_len: u64, sig_len: usize) -> Result<Self, Error> {
        if manifest_len == 0
            || manifest_len > MAX_MANIFEST
            || sig_len == 0
            || sig_len > MAX_SIGS
            || gguf_len == 0
            || gguf_len > u64::MAX / 2
        {
            return Err(Error::Size);
        }
        Ok(Self {
            manifest_len: u32::try_from(manifest_len).map_err(|_| Error::Size)?,
            gguf_off: GGUF_ALIGN,
            gguf_len,
            sig_len: u32::try_from(sig_len).map_err(|_| Error::Size)?,
        })
    }

    /// Onde as assinaturas começam.
    #[must_use]
    pub const fn sig_off(&self) -> u64 {
        self.gguf_off + self.gguf_len
    }

    /// Tamanho do arquivo inteiro.
    #[must_use]
    pub const fn file_len(&self) -> u64 {
        self.sig_off() + self.sig_len as u64
    }

    /// Os bytes do cabeçalho.
    #[must_use]
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut b = [0; HEADER_LEN];
        b[..4].copy_from_slice(&MAGIC);
        b[4..6].copy_from_slice(&VERSION.to_le_bytes());
        b[8..12].copy_from_slice(&self.manifest_len.to_le_bytes());
        b[12..16].copy_from_slice(&self.sig_len.to_le_bytes());
        b[16..24].copy_from_slice(&self.gguf_off.to_le_bytes());
        b[24..32].copy_from_slice(&self.gguf_len.to_le_bytes());
        b[32..40].copy_from_slice(&self.sig_off().to_le_bytes());
        b
    }

    /// Lê o cabeçalho de um arquivo de `file_len` bytes.
    ///
    /// # Errors
    /// [`Error::Format`] ou [`Error::Size`].
    pub fn parse(b: &[u8; HEADER_LEN], file_len: u64) -> Result<Self, Error> {
        let mut r = Reader(b);
        if r.take(4)? != MAGIC || r.u16()? != VERSION || r.u16()? != 0 {
            return Err(Error::Format);
        }
        let manifest_len = r.u32()? as usize;
        let sig_len = r.u32()? as usize;
        let gguf_off = r.u64()?;
        let h = Self::new(manifest_len, r.u64()?, sig_len)?;
        if gguf_off != GGUF_ALIGN || r.u64()? != h.sig_off() || h.file_len() != file_len {
            return Err(Error::Size);
        }
        if r.0.iter().any(|b| *b != 0) {
            return Err(Error::Format);
        }
        Ok(h)
    }
}

/// Manifesto do pacote. Só vale depois de [`verify`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manifest<'a> {
    /// BLAKE3 do GGUF, a conferir já na memória final (ADR 0084, item 7).
    pub gguf_blake3: [u8; 32],
    /// Tamanho do GGUF; tem de ser o do cabeçalho.
    pub gguf_len: u64,
    /// RAM mínima da máquina, em MiB.
    pub min_ram_mib: u32,
    /// Nome do modelo.
    pub name: &'a str,
    /// Arquitetura (`granite`...).
    pub arch: &'a str,
    /// Quantização.
    pub quant: &'a str,
    /// Licença (SPDX).
    pub license: &'a str,
    /// Avaliações, em texto livre.
    pub evals: &'a str,
}

impl<'a> Manifest<'a> {
    /// Escreve o manifesto em `out` e devolve o tamanho.
    ///
    /// # Errors
    /// [`Error::Manifest`] se não cabe.
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, Error> {
        let mut n = 0;
        let mut put = |b: &[u8]| {
            out.get_mut(n..n + b.len())
                .ok_or(Error::Manifest)?
                .copy_from_slice(b);
            n += b.len();
            Ok::<(), Error>(())
        };
        put(&self.gguf_blake3)?;
        put(&self.gguf_len.to_le_bytes())?;
        put(&self.min_ram_mib.to_le_bytes())?;
        for s in [self.name, self.arch, self.quant, self.license, self.evals] {
            let len = u16::try_from(s.len()).map_err(|_| Error::Manifest)?;
            put(&len.to_le_bytes())?;
            put(s.as_bytes())?;
        }
        Ok(n)
    }

    /// Lê um manifesto que ocupa `b` inteiro.
    ///
    /// # Errors
    /// [`Error::Manifest`].
    pub fn parse(b: &'a [u8]) -> Result<Self, Error> {
        let mut r = Reader(b);
        let mut read = || {
            let gguf_blake3 = r.take(32)?.try_into().map_err(|_| Error::Manifest)?;
            let gguf_len = r.u64()?;
            let min_ram_mib = r.u32()?;
            let mut text = || {
                let n = usize::from(r.u16()?);
                core::str::from_utf8(r.take(n)?).map_err(|_| Error::Manifest)
            };
            let m = Self {
                gguf_blake3,
                gguf_len,
                min_ram_mib,
                name: text()?,
                arch: text()?,
                quant: text()?,
                license: text()?,
                evals: text()?,
            };
            if r.0.is_empty() {
                Ok(m)
            } else {
                Err(Error::Manifest)
            }
        };
        read().map_err(|_: Error| Error::Manifest)
    }
}

/// Mensagem assinada: o domínio e o manifesto.
fn message<'a>(manifest: &[u8], buf: &'a mut [u8]) -> Result<&'a [u8], Error> {
    let n = DOMAIN.len() + manifest.len();
    let out = buf.get_mut(..n).ok_or(Error::Manifest)?;
    out[..DOMAIN.len()].copy_from_slice(DOMAIN);
    out[DOMAIN.len()..].copy_from_slice(manifest);
    Ok(out)
}

/// Bloco de assinaturas com a Ed25519 de `manifest` (usado pelo empacotador).
///
/// # Errors
/// [`Error::Manifest`] se o manifesto passa de [`MAX_MANIFEST`].
pub fn sign(
    sk: &Secret<{ ed25519::SECRET_LEN }>,
    manifest: &[u8],
) -> Result<[u8; SIG_ED25519_LEN], Error> {
    let mut buf = [0; DOMAIN.len() + MAX_MANIFEST];
    let sig = ed25519::sign(sk, message(manifest, &mut buf)?);
    let mut out = [0; SIG_ED25519_LEN];
    out[..2].copy_from_slice(&ALG_ED25519.to_le_bytes());
    out[2..4].copy_from_slice(&64u16.to_le_bytes());
    out[4..].copy_from_slice(&sig);
    Ok(out)
}

/// Confere que `manifest` tem assinatura de uma das chaves `trusted`.
///
/// # Errors
/// [`Error::Signature`], [`Error::HybridRequired`] ou [`Error::Manifest`].
pub fn verify(
    manifest: &[u8],
    sigs: &[u8],
    trusted: &[[u8; ed25519::PUBLIC_LEN]],
    policy: Policy,
) -> Result<(), Error> {
    if policy == Policy::Release {
        return Err(Error::HybridRequired);
    }
    let mut buf = [0; DOMAIN.len() + MAX_MANIFEST];
    let msg = message(manifest, &mut buf)?;
    let mut r = Reader(sigs);
    while !r.0.is_empty() {
        let alg = r.u16().map_err(|_| Error::Signature)?;
        let n = usize::from(r.u16().map_err(|_| Error::Signature)?);
        let sig = r.take(n).map_err(|_| Error::Signature)?;
        if alg != ALG_ED25519 {
            continue;
        }
        let sig = sig.try_into().map_err(|_| Error::Signature)?;
        if trusted.iter().any(|pk| ed25519::verify(pk, msg, sig)) {
            return Ok(());
        }
    }
    Err(Error::Signature)
}

/// Leitor com todo acesso conferido.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self.0.split_at_checked(n).ok_or(Error::Size)?;
        self.0 = tail;
        Ok(head)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?.try_into().map_err(|_| Error::Size)?;
        Ok(u16::from_le_bytes(b))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?.try_into().map_err(|_| Error::Size)?;
        Ok(u32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Result<u64, Error> {
        let b = self.take(8)?.try_into().map_err(|_| Error::Size)?;
        Ok(u64::from_le_bytes(b))
    }
}
