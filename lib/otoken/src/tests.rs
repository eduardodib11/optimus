extern crate std;

use std::{format, fs, path::PathBuf, string::String, vec, vec::Vec};

use super::*;

const NORMAL: i32 = 1;
const UNUSED: i32 = 5;

/// Vocabulário no formato de `testdata/vocab.txt`.
struct Fixture {
    tokens: Vec<String>,
    types: Vec<i32>,
    merges: Vec<String>,
}

impl Fixture {
    fn read(dir: &std::path::Path) -> Self {
        let text = fs::read_to_string(dir.join("vocab.txt")).unwrap();
        let mut f = Fixture {
            tokens: Vec::new(),
            types: Vec::new(),
            merges: Vec::new(),
        };
        for line in text.lines() {
            let mut p = line.splitn(4, '\t');
            match p.next().unwrap() {
                "N" => {
                    let n = p.next().unwrap().parse().unwrap();
                    f.tokens = vec![String::new(); n];
                    f.types = vec![UNUSED; n];
                }
                "T" => {
                    let id: usize = p.next().unwrap().parse().unwrap();
                    f.types[id] = p.next().unwrap().parse().unwrap();
                    f.tokens[id] = p.next().unwrap().into();
                }
                "M" => f.merges.push(p.next().unwrap().into()),
                other => panic!("linha {other}"),
            }
        }
        f
    }

    fn tokenizer(&self, pre: &str) -> Tokenizer<'static> {
        let tokens: Vec<&str> = self.tokens.iter().map(String::as_str).collect();
        let merges: Vec<&str> = self.merges.iter().map(String::as_str).collect();
        Tokenizer::new(&Vocab {
            model: "gpt2",
            pre,
            tokens: &tokens,
            token_types: &self.types,
            merges: &merges,
        })
        .unwrap()
    }
}

fn testdata() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata")
}

fn cases(dir: &std::path::Path) -> Vec<String> {
    let text = fs::read_to_string(dir.join("casos.txt")).unwrap();
    text.lines()
        .map(|l| {
            let bytes = (0..l.len() / 2)
                .map(|i| u8::from_str_radix(&l[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            String::from_utf8(bytes).unwrap()
        })
        .collect()
}

fn encode(t: &Tokenizer, text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    t.encode(text, &mut out).unwrap();
    out
}

fn decode(t: &Tokenizer, ids: &[u32]) -> Vec<u8> {
    ids.iter()
        .flat_map(|&id| t.token_bytes(id).unwrap().to_vec())
        .collect()
}

/// Compara com os números que o `llama.cpp` deu para os mesmos textos.
fn check_parity(dir: &std::path::Path, pre: &str) {
    let t = Fixture::read(dir).tokenizer(pre);
    let cases = cases(dir);
    let ids = fs::read_to_string(dir.join(format!("ids-{pre}.txt"))).unwrap();
    assert_eq!(ids.lines().count(), cases.len());
    for (text, line) in cases.iter().zip(ids.lines()) {
        let want: Vec<u32> = line
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        assert_eq!(encode(&t, text), want, "{pre}: {text:?}");
        assert_eq!(decode(&t, &want), text.as_bytes(), "{pre}: {text:?}");
    }
}

#[test]
fn same_ids_as_llama_cpp_dbrx() {
    check_parity(&testdata(), "dbrx");
}

#[test]
fn same_ids_as_llama_cpp_granite_docling() {
    check_parity(&testdata(), "granite-docling");
}

/// Conferência com o vocabulário inteiro e um corpus grande, gerados fora do
/// repositório: `OTOKEN_REF=<pasta> cargo test -p otoken -- --ignored`.
#[test]
#[ignore = "precisa de OTOKEN_REF"]
fn same_ids_as_llama_cpp_full_vocab() {
    let dir = PathBuf::from(std::env::var("OTOKEN_REF").expect("OTOKEN_REF"));
    check_parity(&dir, "dbrx");
    check_parity(&dir, "granite-docling");
}

/// ADR 0084, item 8. Vale também para os marcadores de ferramenta e de
/// raciocínio, que o GGUF chama de "definidos pelo usuário" e o `llama.cpp`
/// reconheceria dentro do texto.
#[test]
fn text_never_becomes_control_token() {
    let f = Fixture::read(&testdata());
    for pre in ["dbrx", "granite-docling"] {
        let t = f.tokenizer(pre);
        let mut seen = 0;
        for (name, &ty) in f.tokens.iter().zip(&f.types) {
            if ty != 3 && ty != 4 {
                continue;
            }
            seen += 1;
            for text in [name.clone(), format!("oi {name}{name}\n{name}")] {
                let ids = encode(&t, &text);
                assert!(
                    ids.iter().all(|&id| f.types[id as usize] == NORMAL),
                    "{text}"
                );
            }
        }
        assert!(seen > 90);
    }
}

#[test]
fn control_tokens_only_by_name() {
    let t = Fixture::read(&testdata()).tokenizer("dbrx");
    // O `arena` nasce do tamanho certo (T-888).
    let (used, room) = t.index.arena_room();
    assert_eq!(used, room);
    let id = t.control_id("<|start_of_role|>").unwrap();
    assert_eq!(id, 100_264);
    assert_eq!(t.control_name(id), Some("<|start_of_role|>"));
    assert_eq!(t.token_bytes(id), None);
    assert_eq!(t.control_id("<tool_call>"), Some(100_270));
    assert_eq!(t.control_id("a"), None);
    assert_eq!(t.control_name(0), None);
    assert_eq!(t.len(), 100_352);
    assert_eq!(t.token_bytes(100_352), None);
}

/// Os 256 bytes como o GPT-2 os escreve: imprimíveis como eles mesmos, os
/// outros a partir de U+0100.
fn byte_tokens() -> Vec<String> {
    let mut extra = 0u32;
    (0..=255u8)
        .map(|b| {
            let c = match b {
                b'!'..=b'~' | 0xa1..=0xac | 0xae..=0xff => char::from(b),
                _ => {
                    extra += 1;
                    char::from_u32(255 + extra).unwrap()
                }
            };
            c.into()
        })
        .collect()
}

fn build(
    model: &str,
    pre: &str,
    tokens: &[String],
    types: &[i32],
    merges: &[&str],
) -> Result<Tokenizer<'static>, Error> {
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    Tokenizer::new(&Vocab {
        model,
        pre,
        tokens: &tokens,
        token_types: types,
        merges,
    })
}

#[test]
fn rejects_bad_vocabularies() {
    let tokens = byte_tokens();
    let types = vec![NORMAL; 256];
    let err = |r: Result<Tokenizer, Error>| r.err().unwrap();
    assert!(build("gpt2", "dbrx", &tokens, &types, &["a b"]).is_ok());
    assert_eq!(
        err(build("llama", "dbrx", &tokens, &types, &[])),
        Error::UnknownModel
    );
    assert_eq!(
        err(build("gpt2", "qwen2", &tokens, &types, &[])),
        Error::UnknownPre
    );
    assert_eq!(
        err(build("gpt2", "dbrx", &tokens, &types[1..], &[])),
        Error::LengthMismatch
    );
    assert_eq!(
        err(build("gpt2", "dbrx", &tokens[1..], &types[1..], &[])),
        Error::MissingByte(0)
    );
    for bad in ["ab", " a", "a ", ""] {
        assert_eq!(
            err(build("gpt2", "dbrx", &tokens, &types, &["a b", bad])),
            Error::BadMerge(1),
            "{bad:?}"
        );
    }
    let mut more = tokens.clone();
    more.push("a b".into());
    let mut types = types.clone();
    types.push(NORMAL);
    assert_eq!(
        err(build("gpt2", "dbrx", &more, &types, &[])),
        Error::BadToken(256)
    );
    more[256] = "x".repeat(MAX_TOKEN_BYTES + 1);
    assert_eq!(
        err(build("gpt2", "dbrx", &more, &types, &[])),
        Error::BadToken(256)
    );
}

/// Merge que não dá um token: sai byte a byte, sem perder texto.
#[test]
fn merge_without_token_falls_back_to_bytes() {
    let t = build(
        "gpt2",
        "dbrx",
        &byte_tokens(),
        &[NORMAL; 256],
        &["a b", "c d"],
    )
    .unwrap();
    let ids = encode(&t, "abcd é");
    assert_eq!(decode(&t, &ids), "abcd é".as_bytes());
}

#[test]
fn lower_rank_wins_then_leftmost() {
    let mut tokens = byte_tokens();
    for extra in ["aa", "ab"] {
        tokens.push(extra.into());
    }
    let types = vec![NORMAL; tokens.len()];
    let a = u32::from(b'a');
    let t = build("gpt2", "dbrx", &tokens, &types, &["a a"]).unwrap();
    assert_eq!(encode(&t, "aaa"), [256, a]);
    let t = build("gpt2", "dbrx", &tokens, &types, &["a b", "a a"]).unwrap();
    assert_eq!(encode(&t, "aab"), [a, 257]);
}

#[test]
fn long_words_stay_fast() {
    let mut tokens = byte_tokens();
    tokens.push("aa".into());
    let types = vec![NORMAL; tokens.len()];
    let t = build("gpt2", "dbrx", &tokens, &types, &["a a"]).unwrap();
    let text = "a".repeat(400_000) + &" ".repeat(400_000) + &"\n \t".repeat(100_000);
    let ids = encode(&t, &text);
    assert_eq!(decode(&t, &ids), text.as_bytes());
}

/// Como no `llama.cpp` e nos tokens comuns: nome repetido vale o último id.
#[test]
fn repeated_control_name_means_the_last_id() {
    let mut tokens = byte_tokens();
    let mut types = vec![NORMAL; 256];
    for _ in 0..2 {
        tokens.push("<|fim|>".into());
        types.push(3);
    }
    let t = build("gpt2", "dbrx", &tokens, &types, &[]).unwrap();
    assert_eq!(t.control_id("<|fim|>"), Some(257));
    assert_eq!(t.control_name(256), Some("<|fim|>"));
}

/// O índice empacotado dá os mesmos ids; cortado ou com bytes a mais, recusa.
#[test]
fn packed_index_is_the_same_tokenizer() {
    let mut tokens = byte_tokens();
    tokens.extend(["aa".into(), "<|fim|>".into()]);
    let mut types = vec![NORMAL; 257];
    types.push(3);
    let built = build("gpt2", "dbrx", &tokens, &types, &["a a"]).unwrap();
    let packed = built.pack();
    let t = Tokenizer::unpack("dbrx", &packed).unwrap();
    let text = "aaaa é <|fim|>\n";
    assert_eq!(encode(&t, text), encode(&built, text));
    assert_eq!(t.len(), built.len());
    assert_eq!(t.control_id("<|fim|>"), Some(257));
    assert_eq!(t.pack(), packed);
    let err = |b: &[u8]| Tokenizer::unpack("dbrx", b).err();
    for n in 0..packed.len() {
        assert_eq!(err(&packed[..n]), Some(Error::BadIndex), "{n}");
    }
    let mut more = packed.clone();
    more.push(0);
    assert_eq!(err(&more), Some(Error::BadIndex));
}

/// O `ignore_merges` do Granite Embedding: a palavra que é token sai inteira,
/// e o byte sem token some, como no `tokenizers` sem `unk`.
#[test]
fn whole_word_wins_and_unknown_bytes_are_dropped() {
    let mut tokens = byte_tokens();
    tokens.remove(usize::from(b'z'));
    tokens.push("ab".into());
    let types = vec![NORMAL; tokens.len()];
    let t = build("gpt2", "granite-embed-multi-97m", &tokens, &types, &[]).unwrap();
    assert_eq!(encode(&t, "ab"), [255]);
    assert_eq!(decode(&t, &encode(&t, "azb")), b"ab");
}
