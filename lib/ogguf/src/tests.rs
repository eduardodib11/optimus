//! Arquivos montados em memória e, a pedido, os modelos reais.

use super::*;

/// Monta um GGUF. `tensors` leva nome, dimensões e tipo; os dados saem
/// zerados e contíguos.
struct Build {
    kv: Vec<(String, Vec<u8>)>,
    tensors: Vec<(String, Vec<u64>, u32)>,
    alignment: usize,
}

fn string(s: &[u8]) -> Vec<u8> {
    [&(s.len() as u64).to_le_bytes()[..], s].concat()
}

fn value(kind: u32, body: &[u8]) -> Vec<u8> {
    [&kind.to_le_bytes()[..], body].concat()
}

fn array(kind: u32, len: u64, body: &[u8]) -> Vec<u8> {
    value(
        9,
        &[&kind.to_le_bytes()[..], &len.to_le_bytes(), body].concat(),
    )
}

fn size(dims: &[u64], kind: u32) -> usize {
    let n: u64 = dims.iter().product();
    let (len, bytes) = match kind {
        0 => (1, 4),
        1 | 30 => (1, 2),
        8 => (32, 34),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        _ => (1, 1),
    };
    usize::try_from(n / len * bytes).unwrap()
}

impl Build {
    fn new() -> Self {
        let mut b = Self {
            kv: Vec::new(),
            tensors: Vec::new(),
            alignment: 32,
        };
        b.kv("general.architecture", value(8, &string(b"granite")));
        b
    }

    fn kv(&mut self, key: &str, value: Vec<u8>) {
        self.kv.push((key.into(), value));
    }

    fn tensor(&mut self, name: &str, dims: &[u64], kind: u32) {
        self.tensors.push((name.into(), dims.to_vec(), kind));
    }

    fn file(&self) -> Vec<u8> {
        let mut f = b"GGUF".to_vec();
        f.extend(3u32.to_le_bytes());
        f.extend((self.tensors.len() as u64).to_le_bytes());
        f.extend((self.kv.len() as u64).to_le_bytes());
        for (k, v) in &self.kv {
            f.extend(string(k.as_bytes()));
            f.extend(v);
        }
        let mut offset = 0usize;
        for (name, dims, kind) in &self.tensors {
            f.extend(string(name.as_bytes()));
            f.extend(u32::try_from(dims.len()).unwrap().to_le_bytes());
            for d in dims {
                f.extend(d.to_le_bytes());
            }
            f.extend(kind.to_le_bytes());
            offset = offset.next_multiple_of(self.alignment);
            f.extend((offset as u64).to_le_bytes());
            offset += size(dims, *kind);
        }
        f.resize(f.len().next_multiple_of(self.alignment), 0);
        f.resize(f.len() + offset, 0);
        f
    }
}

fn sample() -> Build {
    let mut b = Build::new();
    b.kv("granite.block_count", value(4, &28u32.to_le_bytes()));
    b.kv("flag", value(7, &[1]));
    let words = [string(b"ola"), string("ção".as_bytes())].concat();
    b.kv("tokenizer.ggml.tokens", array(8, 2, &words));
    b.tensor("token_embd.weight", &[256, 2], 12);
    b.tensor("blk.0.a.weight", &[32], 8);
    b.tensor("blk.0.b.weight", &[3, 3], 1);
    b.tensor("blk.0.c.weight", &[5], 30);
    b.tensor("blk.0.d.weight", &[512], 13);
    b.tensor("blk.0.e.weight", &[256], 14);
    b.tensor("output_norm.weight", &[4], 0);
    b
}

fn err(b: &Build) -> Error {
    Gguf::parse(&b.file()).unwrap_err()
}

#[test]
fn reads_metadata_and_tensors() {
    let file = sample().file();
    let g = Gguf::parse(&file).unwrap();
    assert_eq!(g.architecture(), Architecture::Granite);
    assert_eq!(g.alignment(), 32);
    assert_eq!(g.get("granite.block_count").unwrap().as_u32(), Some(28));
    assert_eq!(g.get("flag").unwrap().as_bool(), Some(true));
    let tokens = g.get("tokenizer.ggml.tokens").unwrap().as_array().unwrap();
    assert_eq!(tokens.len(), 2);
    let tokens: Vec<_> = tokens.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(tokens, ["ola", "ção"]);
    let t = g.tensor("token_embd.weight").unwrap();
    assert_eq!((t.kind(), t.dims()), (TensorType::Q4K, &[256, 2][..]));
    assert_eq!(t.data().len(), 288);
    assert_eq!(g.tensor("blk.0.d.weight").unwrap().data().len(), 352);
    assert_eq!(g.tensors().len(), 7);
    assert_eq!(g.tensor("blk.0.e.weight").unwrap().data().len(), 210);
    assert_eq!(g.tensor("output_norm.weight").unwrap().data().len(), 16);
    assert!(g.tensor("nada").is_none());
}

#[test]
fn every_truncation_is_refused() {
    let file = sample().file();
    for n in 0..file.len() {
        assert!(Gguf::parse(&file[..n]).is_err(), "aceitou {n} bytes");
    }
}

#[test]
fn extra_bytes_are_refused() {
    let mut file = sample().file();
    file.extend([0; 64]);
    assert_eq!(Gguf::parse(&file).unwrap_err(), Error::BadOffset);
}

#[test]
fn no_byte_change_panics() {
    let file = sample().file();
    for i in 0..file.len() {
        for x in [0, 1, 0x7f, 0x80, 0xff, file[i].wrapping_add(1)] {
            let mut f = file.clone();
            f[i] = x;
            if let Ok(g) = Gguf::parse(&f) {
                for (_, v) in g.metadata() {
                    v.as_array().map(|a| a.iter().count());
                }
            }
        }
    }
}

#[test]
fn false_sizes_are_refused() {
    let file = sample().file();
    // Contagens de tensores e de chaves no cabeçalho.
    for at in [8, 16] {
        for n in [1u64 << 40, u64::MAX, 4096] {
            let mut f = file.clone();
            f[at..at + 8].copy_from_slice(&n.to_le_bytes());
            assert!(Gguf::parse(&f).is_err());
        }
    }
    let mut b = Build::new();
    b.kv("x", value(8, &u64::MAX.to_le_bytes()));
    assert_eq!(err(&b), Error::TooLarge);
    let mut b = Build::new();
    b.kv("x", array(4, u64::MAX, &[]));
    assert_eq!(err(&b), Error::TooLarge);
    let mut b = Build::new();
    b.kv("x", array(4, MAX_ARRAY_LEN, &[0; 8]));
    assert_eq!(err(&b), Error::Truncated);

    // Só o array de `u8` passa de `MAX_ARRAY_LEN`, e devolve os bytes.
    let len = MAX_ARRAY_LEN + 1;
    let body = vec![7; usize::try_from(len).unwrap()];
    let mut b = Build::new();
    b.kv("x", array(0, len, &body));
    let file = b.file();
    let x = Gguf::parse(&file).unwrap();
    let x = x.get("x").and_then(Value::as_array).unwrap();
    assert_eq!(x.as_bytes(), Some(&body[..]));
    let mut b = Build::new();
    b.kv("x", array(1, len, &body));
    assert_eq!(err(&b), Error::TooLarge);
    let mut b = Build::new();
    b.kv("x", array(0, MAX_BYTE_ARRAY_LEN, &[0; 8]));
    assert_eq!(err(&b), Error::Truncated);
    let mut b = Build::new();
    b.kv("x", array(0, MAX_BYTE_ARRAY_LEN + 1, &[0; 8]));
    assert_eq!(err(&b), Error::TooLarge);

    // Dimensões cujo produto estoura, e um tensor maior que o arquivo.
    let mut b = Build::new();
    b.tensor("a", &[1, 1], 1);
    let f = b.file();
    let name = string(b"a");
    // Depois do nome vêm o número de dimensões (`u32`) e as dimensões.
    let dims = f.windows(name.len()).position(|w| w == name).unwrap() + name.len() + 4;
    let with = |x: u64, y: u64| {
        let mut f = f.clone();
        f[dims..dims + 8].copy_from_slice(&x.to_le_bytes());
        f[dims + 8..dims + 16].copy_from_slice(&y.to_le_bytes());
        Gguf::parse(&f).unwrap_err()
    };
    // Estoura no produto das dimensões, no tamanho em bytes, ou só não cabe.
    assert_eq!(with(1 << 40, 1 << 40), Error::TooLarge);
    assert_eq!(with(1, u64::MAX), Error::TooLarge);
    assert_eq!(with(1, 1 << 40), Error::Truncated);
}

#[test]
fn bad_metadata_is_refused() {
    let cases = [
        (value(13, &[0; 8]), Error::BadValue),
        (value(7, &[2]), Error::BadValue),
        (value(8, &string(&[0xff])), Error::BadValue),
        (array(9, 0, &[]), Error::BadValue),
        (array(99, 0, &[]), Error::BadValue),
    ];
    for (v, e) in cases {
        let mut b = Build::new();
        b.kv("x", v);
        assert_eq!(err(&b), e);
    }
    let mut b = Build::new();
    b.kv("general.architecture", value(8, &string(b"granite")));
    assert_eq!(err(&b), Error::Duplicate);
    for a in [0u32, 4, 33, 1 << 20] {
        let mut b = Build::new();
        b.kv("general.alignment", value(4, &a.to_le_bytes()));
        assert_eq!(err(&b), Error::BadAlignment);
    }
    let mut b = Build::new();
    b.alignment = 64;
    b.kv("general.alignment", value(4, &64u32.to_le_bytes()));
    b.tensor("a", &[1], 1);
    b.tensor("b", &[1], 1);
    assert_eq!(Gguf::parse(&b.file()).unwrap().alignment(), 64);
}

#[test]
fn unknown_architecture_and_version() {
    let mut b = Build::new();
    b.kv = vec![(
        "general.architecture".into(),
        value(8, &string(b"granitehybrid")),
    )];
    assert_eq!(err(&b), Error::UnknownArchitecture);
    b.kv.clear();
    assert_eq!(err(&b), Error::MissingArchitecture);
    let mut f = sample().file();
    f[4] = 2;
    assert_eq!(Gguf::parse(&f).unwrap_err(), Error::UnsupportedVersion);
    f[0] = b'g';
    assert_eq!(Gguf::parse(&f).unwrap_err(), Error::BadMagic);
}

#[test]
fn bad_tensors_are_refused() {
    let one = |name: &str, dims: &[u64], kind: u32| {
        let mut b = Build::new();
        b.tensor(name, dims, kind);
        err(&b)
    };
    assert_eq!(one("a", &[32], 2), Error::UnsupportedType(2));
    // `F32` em matriz (ADR 0092).
    assert_eq!(one("a", &[4, 4], 0), Error::UnsupportedType(0));
    assert_eq!(one("a", &[255], 12), Error::BadShape);
    assert_eq!(one("a", &[0], 1), Error::BadShape);
    assert_eq!(one("a", &[], 1), Error::BadShape);
    assert_eq!(one("a", &[1; 5], 1), Error::BadShape);
    assert_eq!(one("", &[1], 1), Error::BadShape);
    assert_eq!(one(&"n".repeat(64), &[1], 1), Error::TooLarge);
    let mut b = Build::new();
    b.tensor(&"n".repeat(63), &[1], 1);
    assert!(Gguf::parse(&b.file()).is_ok());
    let mut b = Build::new();
    b.tensor("a", &[1], 1);
    b.tensor("a", &[1], 1);
    assert_eq!(err(&b), Error::Duplicate);
    // Deslocamento que não é o fim do anterior.
    let mut b = Build::new();
    b.tensor("a", &[64], 1);
    b.tensor("b", &[64], 1);
    let mut f = b.file();
    let at = f
        .windows(8)
        .rposition(|w| w == 128u64.to_le_bytes())
        .unwrap();
    f[at..at + 8].copy_from_slice(&0u64.to_le_bytes());
    assert_eq!(Gguf::parse(&f).unwrap_err(), Error::BadOffset);
}

/// Aceite da T-821 com os arquivos reais (fora do git, ADR 0088): rode com
/// `OGGUF_MODELOS=<pasta com os .gguf> cargo test -p ogguf`.
#[test]
fn real_models() {
    let Some(dir) = std::env::var_os("OGGUF_MODELOS") else {
        return;
    };
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "gguf") {
            continue;
        }
        let file = std::fs::read(&path).unwrap();
        let g = Gguf::parse(&file).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
        let tokens = g.get("tokenizer.ggml.tokens").unwrap().as_array().unwrap();
        assert_eq!(tokens.iter().count(), tokens.len());
        assert!(g.tensor("token_embd.weight").is_some());
        assert!(Gguf::parse(&file[..file.len() - 1]).is_err());
        seen += 1;
    }
    assert!(seen > 0, "nenhum .gguf na pasta");
}
