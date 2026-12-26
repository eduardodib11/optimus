//! `cargo xtask modelos` (T-820; ADRs 0083, item 8, 0084, item 6, e 0088,
//! item 3): baixa os modelos de `data/models/modelos.toml`, confere o
//! SHA-256 e empacota em `.omdl`. Também monta o volume `OptFS` da partição
//! `models` do disco de teste, com o modelo sintético.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;

use optcrypt::{blake3, secret::Secret, sha256::Sha256};
use optfs_format::{BlockPtr, Integrity, SUPERBLOCKS, Superblock};

use crate::{HostSha, Result, converter, root, sintetico, status};

/// Semente da chave **de teste** que assina os pacotes (ADR 0084, item 6). A
/// pública é `omdl::TEST_PUBLIC_KEY`.
const SEMENTE_DA_CHAVE: [u8; 32] = *b"optimus.omdl: chave de teste 001";

/// Nome do modelo sintético e do arquivo dele.
pub const SINTETICO: &str = "sintetico";

/// Uma entrada de `modelos.toml`.
#[derive(Debug, PartialEq, Eq)]
pub struct Modelo {
    pub nome: String,
    pub url: String,
    pub sha256: [u8; 32],
    pub licenca: String,
    pub arquitetura: String,
    pub quantizacao: String,
    pub ram_minima_mib: u32,
    /// Para o que não vem em GGUF: `url` e `sha256` são os do
    /// `model.safetensors`, e estes, os arquivos que a conversão pede.
    pub conversao: Option<Conversao>,
}

/// Os arquivos além dos pesos que a conversão de um modelo `ModernBERT` pede.
#[derive(Debug, PartialEq, Eq)]
pub struct Conversao {
    pub tokenizador: (String, [u8; 32]),
    pub config: (String, [u8; 32]),
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// Lê o subconjunto de TOML do arquivo: tabelas `[[modelo]]` com textos entre
/// aspas e inteiros, e comentários em linha própria.
pub fn ler_lista(texto: &str) -> Result<Vec<Modelo>> {
    let mut tabelas: Vec<Vec<(&str, &str)>> = Vec::new();
    for (n, linha) in texto.lines().enumerate() {
        let linha = linha.trim();
        let erro = || format!("modelos.toml, linha {}: {linha}", n + 1);
        if linha.is_empty() || linha.starts_with('#') {
        } else if linha == "[[modelo]]" {
            tabelas.push(Vec::new());
        } else {
            let (k, v) = linha.split_once('=').ok_or_else(erro)?;
            tabelas
                .last_mut()
                .ok_or_else(erro)?
                .push((k.trim(), v.trim().trim_matches('"')));
        }
    }
    let mut vistos = Vec::new();
    tabelas
        .iter()
        .map(|t| {
            let campo = |k: &str| {
                t.iter()
                    .find(|c| c.0 == k)
                    .map(|c| c.1.to_string())
                    .ok_or_else(|| format!("modelos.toml: falta {k}"))
            };
            let nome = campo("nome")?;
            // O nome vira nome de arquivo.
            if !nome
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-._".contains(c))
                || nome.starts_with('.')
                || nome.is_empty()
                || nome == SINTETICO
                || vistos.contains(&nome)
            {
                return Err(format!("modelos.toml: nome inválido ou repetido: {nome:?}"));
            }
            vistos.push(nome.clone());
            let arquivo = |prefixo: &str| -> Result<(String, [u8; 32])> {
                let sha = campo(&format!("{prefixo}_sha256"))?;
                let sha = hex32(&sha)
                    .ok_or_else(|| format!("modelos.toml: sha256 inválido em {nome}"))?;
                Ok((campo(&format!("{prefixo}_url"))?, sha))
            };
            let conversao = match campo("conversao").ok().as_deref() {
                None => None,
                Some("modern-bert") => Some(Conversao {
                    tokenizador: arquivo("tokenizador")?,
                    config: arquivo("config")?,
                }),
                Some(c) => return Err(format!("modelos.toml: conversão desconhecida {c:?}")),
            };
            Ok(Modelo {
                conversao,
                url: campo("url")?,
                sha256: hex32(&campo("sha256")?)
                    .ok_or_else(|| format!("modelos.toml: sha256 inválido em {nome}"))?,
                licenca: campo("licenca")?,
                arquitetura: campo("arquitetura")?,
                quantizacao: campo("quantizacao")?,
                ram_minima_mib: campo("ram_minima_mib")?
                    .parse()
                    .map_err(|_| format!("modelos.toml: ram_minima_mib inválida em {nome}"))?,
                nome,
            })
        })
        .collect()
}

fn em_pedacos(entrada: &mut impl Read, mut f: impl FnMut(&[u8]) -> Result) -> Result<u64> {
    let mut buf = vec![0; 1 << 20];
    let mut total = 0;
    loop {
        let n = entrada.read(&mut buf).map_err(|e| format!("lendo: {e}"))?;
        if n == 0 {
            return Ok(total);
        }
        total += n as u64;
        f(&buf[..n])?;
    }
}

/// Tamanho e BLAKE3 de um GGUF cujo SHA-256 confere.
pub struct Conferido {
    len: u64,
    blake3: [u8; 32],
}

/// Confere o SHA-256 de `entrada` contra o da lista.
pub fn conferir(entrada: &mut impl Read, sha256: Option<&[u8; 32]>) -> Result<Conferido> {
    let mut sha = Sha256::new();
    let mut b3 = blake3::Hasher::new();
    let len = em_pedacos(entrada, |p| {
        sha.update(p);
        b3.update(p);
        Ok(())
    })?;
    if sha256.is_some_and(|s| *s != sha.finalize()) {
        return Err("SHA-256 não confere".into());
    }
    Ok(Conferido {
        len,
        blake3: b3.finalize(),
    })
}

/// Os campos do manifesto que não saem do GGUF.
pub struct Ficha<'a> {
    pub nome: &'a str,
    pub arquitetura: &'a str,
    pub quantizacao: &'a str,
    pub licenca: &'a str,
    pub ram_minima_mib: u32,
}

/// Escreve o `.omdl` de `gguf` em `saida`, assinado com a chave de teste.
pub fn empacotar(
    ficha: &Ficha<'_>,
    conferido: &Conferido,
    gguf: &mut impl Read,
    saida: &mut impl Write,
) -> Result {
    let erro = |e: omdl::Error| format!("montando o pacote de {}: {e:?}", ficha.nome);
    let mut manifesto = [0; omdl::MAX_MANIFEST];
    let n = omdl::Manifest {
        gguf_blake3: conferido.blake3,
        gguf_len: conferido.len,
        min_ram_mib: ficha.ram_minima_mib,
        name: ficha.nome,
        arch: ficha.arquitetura,
        quant: ficha.quantizacao,
        license: ficha.licenca,
        evals: "",
    }
    .encode(&mut manifesto)
    .map_err(erro)?;
    let manifesto = &manifesto[..n];
    let chave = Secret::take(&mut { SEMENTE_DA_CHAVE });
    let assinatura = omdl::sign(&chave, manifesto).map_err(erro)?;
    let cab = omdl::Header::new(n, conferido.len, assinatura.len()).map_err(erro)?;

    let mut grava = |b: &[u8]| {
        saida
            .write_all(b)
            .map_err(|e| format!("gravando o pacote: {e}"))
    };
    grava(&cab.encode())?;
    grava(manifesto)?;
    let zeros = usize::try_from(cab.gguf_off).map_err(|e| e.to_string())? - omdl::HEADER_LEN - n;
    grava(&vec![0; zeros])?;
    // O arquivo pode ter mudado depois de conferido: o hash é refeito.
    let mut b3 = blake3::Hasher::new();
    let lidos = em_pedacos(gguf, |p| {
        b3.update(p);
        grava(p)
    })?;
    if lidos != conferido.len || b3.finalize() != conferido.blake3 {
        return Err("o GGUF mudou durante o empacotamento".into());
    }
    grava(&assinatura)
}

/// O `.omdl` do decodificador sintético.
pub fn pacote_sintetico() -> Result<Vec<u8>> {
    let gguf = sintetico::gguf(sintetico::SEMENTE);
    pacote_de_teste(SINTETICO, "granite", &gguf)
}

/// O `.omdl` do codificador de embeddings sintético.
pub fn pacote_sintetico_embed() -> Result<Vec<u8>> {
    let gguf = sintetico::gguf_embed(sintetico::SEMENTE);
    pacote_de_teste("sintetico-embed", "modern-bert", &gguf)
}

fn pacote_de_teste(nome: &str, arquitetura: &str, mut gguf: &[u8]) -> Result<Vec<u8>> {
    let ficha = Ficha {
        nome,
        arquitetura,
        quantizacao: "misto",
        licenca: "Apache-2.0",
        ram_minima_mib: 512,
    };
    let mut saida = Vec::new();
    let conferido = conferir(&mut &*gguf, None)?;
    empacotar(&ficha, &conferido, &mut gguf, &mut saida)?;
    Ok(saida)
}

/// Volume de blocos de 4 KiB na memória.
pub struct Memoria(pub Vec<u8>);

impl optfs::BlockIo for Memoria {
    fn blocks(&self) -> u64 {
        (self.0.len() / 4096) as u64
    }

    fn read(
        &mut self,
        block: u64,
        buf: &mut [u8; 4096],
    ) -> std::result::Result<(), optfs::IoError> {
        let at = usize::try_from(block).map_err(|_| optfs::IoError::Io)? * 4096;
        buf.copy_from_slice(self.0.get(at..at + 4096).ok_or(optfs::IoError::Io)?);
        Ok(())
    }

    fn write(&mut self, block: u64, buf: &[u8; 4096]) -> std::result::Result<(), optfs::IoError> {
        let at = usize::try_from(block).map_err(|_| optfs::IoError::Io)? * 4096;
        self.0
            .get_mut(at..at + 4096)
            .ok_or(optfs::IoError::Io)?
            .copy_from_slice(buf);
        Ok(())
    }

    fn flush(&mut self) -> std::result::Result<(), optfs::IoError> {
        Ok(())
    }
}

/// Volume `models` (ADR 0083, item 8): `OptFS` no modo de integridade por
/// hash, com os `arquivos` na raiz.
pub fn volume(blocos: u64, arquivos: &[(&str, &[u8])]) -> Result<Vec<u8>> {
    let erro = |e: &dyn std::fmt::Debug| format!("montando o volume models: {e:?}");
    let tamanho = usize::try_from(blocos * 4096).map_err(|e| erro(&e))?;
    let mut io = Memoria(vec![0; tamanho]);
    let vazio = Superblock {
        uuid: *b"optimus.models\0\0",
        txg: 1,
        integrity: Integrity::Hash,
        root: BlockPtr::null(),
        volume_blocks: blocos,
        epochs: 0,
        free_blocks: blocos,
    };
    optfs::BlockIo::write(&mut io, SUPERBLOCKS[1], &vazio.encode(&HostSha))
        .map_err(|e| erro(&e))?;
    let mut al = optfs::Allocator::new(blocos);
    let mut tx = optfs::Tx::new(&mut io, &HostSha, &mut al, 2, 1);
    let mut fs = optfs::Fs::create(&mut tx, omdl::FS_NAME_KEY).map_err(|e| erro(&e))?;
    for (nome, dados) in arquivos {
        let obj = fs.create_file(&mut tx, 1, nome).map_err(|e| erro(&e))?;
        fs.write(&mut tx, obj, 0, dados).map_err(|e| erro(&e))?;
    }
    let mut novo = vazio;
    novo.root = fs.root;
    novo.free_blocks = tx.free_blocks();
    tx.commit(&vazio, novo).map_err(|e| erro(&e))?;
    Ok(io.0)
}

/// Baixa `url` para `destino`, se ainda não está lá, e confere.
fn baixar(nome: &str, url: &str, sha256: &[u8; 32], destino: &Path) -> Result<Conferido> {
    let abrir = |p: &Path| File::open(p).map_err(|e| format!("abrindo {}: {e}", p.display()));
    if destino.is_file()
        && let Ok(c) = conferir(&mut abrir(destino)?, Some(sha256))
    {
        return Ok(c);
    }
    let parte = destino.with_extension("parte");
    println!("xtask: baixando {url}");
    status(
        Command::new("curl")
            .args(["--fail", "--location", "--retry", "3", "-C", "-", "-o"])
            .arg(&parte)
            .arg(url),
    )?;
    let conferido = conferir(&mut abrir(&parte)?, Some(sha256)).map_err(|e| {
        // Sem apagar, a próxima rodada retomaria o arquivo errado.
        let _ = fs::remove_file(&parte);
        format!("{nome}: {e}")
    })?;
    fs::rename(&parte, destino).map_err(|e| format!("gravando {}: {e}", destino.display()))?;
    Ok(conferido)
}

/// O GGUF de `m` em `destino`: o baixado ou, com `conversao`, o convertido dos
/// arquivos baixados.
fn obter(m: &Modelo, cache: &Path, destino: &Path) -> Result<Conferido> {
    let Some(c) = &m.conversao else {
        return baixar(&m.nome, &m.url, &m.sha256, destino);
    };
    let arquivo = |sufixo: &str, url: &str, sha: &[u8; 32]| -> Result<Vec<u8>> {
        let caminho = cache.join(format!("{}.{sufixo}", m.nome));
        baixar(&m.nome, url, sha, &caminho)?;
        fs::read(&caminho).map_err(|e| format!("lendo {}: {e}", caminho.display()))
    };
    let pesos = arquivo("safetensors", &m.url, &m.sha256)?;
    let tokenizador = arquivo("tokenizer.json", &c.tokenizador.0, &c.tokenizador.1)?;
    let config = arquivo("config.json", &c.config.0, &c.config.1)?;
    let gguf = converter::modern_bert(&converter::Origem {
        pesos: &pesos,
        tokenizador: &tokenizador,
        config: &config,
    })?;
    fs::write(destino, &gguf).map_err(|e| format!("gravando {}: {e}", destino.display()))?;
    conferir(&mut gguf.as_slice(), None)
}

/// `cargo xtask modelos [--modelo <nome>]...`: sem nomes, todos os da lista e
/// o sintético.
pub fn modelos(nomes: &[String]) -> Result {
    let lista = root().join("data/models/modelos.toml");
    let lista =
        fs::read_to_string(&lista).map_err(|e| format!("lendo {}: {e}", lista.display()))?;
    let lista = ler_lista(&lista)?;
    if let Some(n) = nomes
        .iter()
        .find(|n| *n != SINTETICO && !lista.iter().any(|m| m.nome == **n))
    {
        return Err(format!("modelo desconhecido: {n}"));
    }
    let quer = |nome: &str| nomes.is_empty() || nomes.iter().any(|n| n == nome);
    let dir = root().join("target/modelos");
    let cache = dir.join("cache");
    fs::create_dir_all(&cache).map_err(|e| format!("criando {}: {e}", cache.display()))?;
    let grava =
        |p: &Path, b: &[u8]| fs::write(p, b).map_err(|e| format!("gravando {}: {e}", p.display()));
    if quer(SINTETICO) {
        grava(
            &dir.join("sintetico.gguf"),
            &sintetico::gguf(sintetico::SEMENTE),
        )?;
        grava(&dir.join("sintetico.omdl"), &pacote_sintetico()?)?;
        println!("xtask: {}", dir.join("sintetico.omdl").display());
    }
    for m in lista.iter().filter(|m| quer(&m.nome)) {
        let gguf = cache.join(format!("{}.gguf", m.nome));
        let conferido = obter(m, &cache, &gguf)?;
        let destino = dir.join(format!("{}.omdl", m.nome));
        let ficha = Ficha {
            nome: &m.nome,
            arquitetura: &m.arquitetura,
            quantizacao: &m.quantizacao,
            licenca: &m.licenca,
            ram_minima_mib: m.ram_minima_mib,
        };
        let mut entrada = File::open(&gguf).map_err(|e| format!("abrindo: {e}"))?;
        // Só ganha o nome final um pacote inteiro.
        let parte = destino.with_extension("omdl-parte");
        let mut saida =
            File::create(&parte).map_err(|e| format!("criando {}: {e}", parte.display()))?;
        empacotar(&ficha, &conferido, &mut entrada, &mut saida)?;
        fs::rename(&parte, &destino).map_err(|e| format!("gravando {}: {e}", destino.display()))?;
        println!("xtask: {}", destino.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O pacote lido como o `modeld` vai ler.
    fn abrir(p: &[u8]) -> (omdl::Manifest<'_>, &[u8]) {
        let cab = omdl::Header::parse(p[..64].try_into().unwrap(), p.len() as u64).unwrap();
        let man = &p[64..64 + cab.manifest_len as usize];
        let ass = &p[usize::try_from(cab.sig_off()).unwrap()..];
        omdl::verify(
            man,
            ass,
            &[omdl::TEST_PUBLIC_KEY],
            omdl::Policy::Development,
        )
        .unwrap();
        let gguf =
            &p[usize::try_from(cab.gguf_off).unwrap()..usize::try_from(cab.sig_off()).unwrap()];
        let man = omdl::Manifest::parse(man).unwrap();
        assert_eq!(man.gguf_len, cab.gguf_len);
        assert_eq!(man.gguf_blake3, blake3::hash(gguf));
        (man, gguf)
    }

    #[test]
    fn pacote_sintetico_confere_e_sai_igual() {
        let p = pacote_sintetico().unwrap();
        let (man, gguf) = abrir(&p);
        assert_eq!(man.name, SINTETICO);
        assert_eq!(gguf, sintetico::gguf(sintetico::SEMENTE));
        assert_eq!(p, pacote_sintetico().unwrap());
        assert!(gguf.len() < 1 << 20, "{}", gguf.len());
        assert_ne!(sintetico::gguf(1), sintetico::gguf(2));
    }

    #[test]
    fn sha256_errado_recusa() {
        let certo = optcrypt::sha256::hash(b"gguf");
        assert!(conferir(&mut &b"gguf"[..], Some(&certo)).is_ok());
        let e = conferir(&mut &b"gguG"[..], Some(&certo));
        assert_eq!(e.err().as_deref(), Some("SHA-256 não confere"));
    }

    #[test]
    fn gguf_trocado_depois_de_conferido_recusa() {
        let c = conferir(&mut &b"gguf"[..], None).unwrap();
        let ficha = Ficha {
            nome: "x",
            arquitetura: "granite",
            quantizacao: "F16",
            licenca: "MIT",
            ram_minima_mib: 1,
        };
        assert!(empacotar(&ficha, &c, &mut &b"gguG"[..], &mut Vec::new()).is_err());
    }

    #[test]
    fn lista_do_repositorio_e_valida() {
        let texto = include_str!("../../data/models/modelos.toml");
        let lista = ler_lista(texto).unwrap();
        let nomes: Vec<&str> = lista.iter().map(|m| m.nome.as_str()).collect();
        assert_eq!(
            nomes,
            [
                "granite-4.0-350m",
                "granite-4.0-1b",
                "granite-4.2-3b",
                "granite-embedding-97m"
            ]
        );
        // Revisão fixa: nada de `main`.
        assert!(lista.iter().all(|m| !m.url.contains("/resolve/main/")));
        assert!(ler_lista("[[modelo]]\nnome = \"../x\"").is_err());
        assert!(ler_lista("nome = \"x\"").is_err());
        // Nomes vazio, repetido ou o do sintético disputariam o mesmo arquivo.
        let entrada = |nome: &str| {
            format!(
                "[[modelo]]\nnome = \"{nome}\"\nurl = \"u\"\nsha256 = \"{}\"\n\
                 licenca = \"MIT\"\narquitetura = \"a\"\nquantizacao = \"q\"\n\
                 ram_minima_mib = 1\n",
                "0".repeat(64)
            )
        };
        assert!(ler_lista(&entrada("x")).is_ok());
        assert!(ler_lista(&entrada("")).is_err());
        assert!(ler_lista(&entrada(SINTETICO)).is_err());
        assert!(ler_lista(&(entrada("x") + &entrada("x"))).is_err());
    }

    #[test]
    fn volume_monta_e_devolve_o_pacote() {
        let p = pacote_sintetico().unwrap();
        let mut io = Memoria(volume(2048, &[("sintetico.omdl", &p)]).unwrap());
        let m = optfs::mount(&mut io, &HostSha).unwrap();
        let mut al = optfs::Allocator::new(2048);
        let mut tx = optfs::Tx::new(&mut io, &HostSha, &mut al, m.sb.txg + 1, 1);
        tx.mark_reachable(&[m.sb.root]).unwrap();
        let fs = optfs::Fs::from_root(m.sb.root, omdl::FS_NAME_KEY);
        let (f, _) = fs.lookup(&mut tx, 1, "sintetico.omdl").unwrap().unwrap();
        assert_eq!(fs.read(&mut tx, f, 0, p.len() + 1).unwrap(), p);
    }
}
