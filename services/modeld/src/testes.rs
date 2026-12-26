//! A escolha e a conferência no host, sobre um volume `OptFS` na memória.

#![allow(clippy::cast_possible_truncation, reason = "tamanhos pequenos")]

use crate::{Lista, PAGINA, Recusa, com_volume};
use optcrypt::secret::Secret;
use optfs::{Allocator, BlockIo, Fs, IoError, Tx};
use optfs_format::{BLOCK_SIZE, BlockPtr, Integrity, SUPERBLOCKS, Sha256, Superblock};

struct Sha;

impl Sha256 for Sha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

struct Disco(Vec<u8>);

impl BlockIo for Disco {
    fn blocks(&self) -> u64 {
        (self.0.len() / BLOCK_SIZE) as u64
    }

    fn read(&mut self, block: u64, buf: &mut [u8; BLOCK_SIZE]) -> Result<(), IoError> {
        let at = usize::try_from(block).unwrap() * BLOCK_SIZE;
        buf.copy_from_slice(self.0.get(at..at + BLOCK_SIZE).ok_or(IoError::Io)?);
        Ok(())
    }

    fn write(&mut self, block: u64, buf: &[u8; BLOCK_SIZE]) -> Result<(), IoError> {
        let at = usize::try_from(block).unwrap() * BLOCK_SIZE;
        let fim = at + BLOCK_SIZE;
        self.0
            .get_mut(at..fim)
            .ok_or(IoError::Io)?
            .copy_from_slice(buf);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), IoError> {
        Ok(())
    }
}

fn volume(arquivos: &[(&str, &[u8])]) -> Disco {
    let blocos = 4096;
    let mut io = Disco(vec![0; blocos as usize * BLOCK_SIZE]);
    let vazio = Superblock {
        uuid: *b"optimus.models\0\0",
        txg: 1,
        integrity: Integrity::Hash,
        root: BlockPtr::null(),
        volume_blocks: blocos,
        epochs: 0,
        free_blocks: blocos,
    };
    BlockIo::write(&mut io, SUPERBLOCKS[1], &vazio.encode(&Sha)).unwrap();
    let mut al = Allocator::new(blocos);
    let mut tx = Tx::new(&mut io, &Sha, &mut al, 2, 1);
    let mut fs = Fs::create(&mut tx, omdl::FS_NAME_KEY).unwrap();
    for (nome, dados) in arquivos {
        let obj = fs.create_file(&mut tx, 1, nome).unwrap();
        fs.write(&mut tx, obj, 0, dados).unwrap();
    }
    let mut novo = vazio;
    novo.root = fs.root;
    novo.free_blocks = tx.free_blocks();
    tx.commit(&vazio, novo).unwrap();
    io
}

/// Chave de teste própria destes testes.
fn chave() -> Secret<32> {
    Secret::take(&mut [7; 32])
}

fn publica() -> [u8; 32] {
    optcrypt::ed25519::public_key(&chave())
}

fn pacote(nome: &str, gguf: &[u8], sk: &Secret<32>) -> Vec<u8> {
    pacote_de("granite", nome, gguf, sk)
}

fn pacote_de(arch: &str, nome: &str, gguf: &[u8], sk: &Secret<32>) -> Vec<u8> {
    let mut m = [0; omdl::MAX_MANIFEST];
    let n = omdl::Manifest {
        gguf_blake3: optcrypt::blake3::hash(gguf),
        gguf_len: gguf.len() as u64,
        min_ram_mib: 512,
        name: nome,
        arch,
        quant: "misto",
        license: "Apache-2.0",
        evals: "",
    }
    .encode(&mut m)
    .unwrap();
    let sig = omdl::sign(sk, &m[..n]).unwrap();
    let cab = omdl::Header::new(n, gguf.len() as u64, sig.len()).unwrap();
    let mut out = cab.encode().to_vec();
    out.extend_from_slice(&m[..n]);
    out.resize(usize::try_from(cab.gguf_off).unwrap(), 0);
    out.extend_from_slice(gguf);
    out.extend_from_slice(&sig);
    out
}

fn gguf(len: usize, semente: u8) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8 ^ semente).collect()
}

fn listar(disco: &mut Disco) -> Lista {
    com_volume(disco, &Sha, |v| v.listar(&[publica()])).unwrap()
}

#[test]
fn escolhe_o_maior_e_carrega_o_conteudo_conferido() {
    let (menor, maior) = (gguf(100_000, 1), gguf(300_000, 2));
    let a = pacote("menor", &menor, &chave());
    let b = pacote("maior", &maior, &chave());
    let mut disco = volume(&[("a.omdl", &a), ("b.omdl", &b), ("leia.txt", b"x")]);
    com_volume(&mut disco, &Sha, |v| {
        let lista = v.listar(&[publica()])?;
        assert!(lista.recusados.is_empty());
        let nomes: Vec<_> = lista.pacotes.iter().map(|p| p.nome.as_str()).collect();
        assert_eq!(nomes, ["maior", "menor"]);
        let p = &lista.pacotes[0];
        assert_eq!((p.gguf, p.objeto()), (300_000, PAGINA));
        let mut destino = vec![0; 400_000];
        v.carregar(p, &mut destino)?;
        assert_eq!(&destino[..300_000], &maior[..]);
        assert_eq!(v.carregar(p, &mut destino[..10]), Err(Recusa::Volume));
        Ok(())
    })
    .unwrap();
}

/// O codificador não disputa o lugar do decodificador, nem sendo maior.
#[test]
fn separa_o_codificador_do_decodificador() {
    let a = pacote("decodificador", &gguf(1_000, 1), &chave());
    let b = pacote_de(crate::CODIFICADOR, "embed", &gguf(2_000, 2), &chave());
    let mut disco = volume(&[("a.omdl", &a), ("b.omdl", &b)]);
    let lista = listar(&mut disco);
    let tipos: Vec<_> = lista
        .pacotes
        .iter()
        .map(crate::Pacote::codificador)
        .collect();
    assert_eq!(tipos, [true, false]);
}

#[test]
fn recusa_pacote_adulterado() {
    let dados = gguf(200_000, 3);
    let bom = pacote("m", &dados, &chave());

    // Um byte do GGUF trocado: a assinatura confere, o hash não.
    let mut conteudo = bom.clone();
    conteudo[usize::try_from(omdl::GGUF_ALIGN).unwrap() + 5] ^= 1;
    // Um byte do manifesto trocado.
    let mut manifesto = bom.clone();
    manifesto[omdl::HEADER_LEN] ^= 1;
    // Assinado por outra chave.
    let outra = pacote("m", &dados, &Secret::take(&mut [8; 32]));
    // Cortado.
    let cortado = bom[..bom.len() - 1].to_vec();

    for (arquivo, erro) in [
        (manifesto, Recusa::Pacote(omdl::Error::Signature)),
        (outra, Recusa::Pacote(omdl::Error::Signature)),
        (cortado, Recusa::Pacote(omdl::Error::Size)),
        (vec![0; 10], Recusa::Pacote(omdl::Error::Size)),
    ] {
        let lista = listar(&mut volume(&[("m.omdl", &arquivo)]));
        assert!(lista.pacotes.is_empty());
        assert_eq!(lista.recusados, [("m.omdl".into(), erro)]);
    }

    let mut disco = volume(&[("m.omdl", &conteudo)]);
    com_volume(&mut disco, &Sha, |v| {
        let lista = v.listar(&[publica()])?;
        let mut destino = vec![0; 200_000];
        let r = v.carregar(&lista.pacotes[0], &mut destino);
        assert_eq!(r, Err(Recusa::Conteudo));
        Ok(())
    })
    .unwrap();
}

#[test]
fn volume_que_nao_monta() {
    let mut disco = Disco(vec![0; 16 * BLOCK_SIZE]);
    let r = com_volume(&mut disco, &Sha, |v| v.listar(&[publica()]).map(drop));
    assert_eq!(r, Err(Recusa::Volume));
}
