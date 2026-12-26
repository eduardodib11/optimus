#![allow(clippy::cast_possible_truncation)]

use std::collections::BTreeMap;
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;

use optcrypt::secret::Secret;
use optfs_format::{BLOCK_SIZE, HeaderAead, KEYSLOT_LEN, MAX_KEYSLOTS, Sha256, VolumeHeader};

use super::{Store, StoreError, format_volume, is_blank};
use crate::sim::Sim;
use crate::{
    BlockIo, FsError, IoError, ObjKind, ROOT_DIR, VolumeKeys, create, mkdir, mount_volume, remove,
    rename, resolve, restore, trash,
};

pub(super) struct Sha;
impl Sha256 for Sha {
    fn sha256(&self, data: &[u8]) -> [u8; 32] {
        optcrypt::sha256::hash(data)
    }
}

const UUID: [u8; 16] = [3; 16];
const NAME: [u8; 32] = [4; 32];

fn keys() -> VolumeKeys {
    VolumeKeys {
        header: Secret::take(&mut [1; 32]),
        meta: Secret::take(&mut [2; 32]),
        data: Secret::take(&mut [5; 32]),
    }
}

/// Sal diferente a cada chamada, como o do gerador do sistema.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn salt() -> Option<[u8; 32]> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(1);
    let mut s = [9; 32];
    s[..4].copy_from_slice(&N.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    Some(s)
}

fn header() -> VolumeHeader {
    VolumeHeader {
        aead: HeaderAead::ChaCha20Poly1305,
        uuid: UUID,
        keyslots: [[0; KEYSLOT_LEN]; MAX_KEYSLOTS],
        used: 1,
    }
}

pub(super) fn formatted(blocks: usize) -> Sim {
    let mut d = Sim::new(blocks);
    format_volume(&mut d, &Sha, &header(), keys(), NAME, 0, &salt().unwrap()).unwrap();
    d
}

pub(super) fn mount(d: Sim) -> Store<Sim, Sha> {
    let mut d = d;
    let v = mount_volume(&mut d, &Sha, UUID, 0, keys()).unwrap();
    Store::new(d, Sha, v, NAME)
}

pub(super) fn change<R>(
    s: &mut Store<Sim, Sha>,
    f: impl FnOnce(&mut crate::Fs, &mut crate::Tx<'_, Sim, Sha>) -> Result<R, FsError>,
) -> Result<R, StoreError> {
    s.write(salt, f)
}

fn put(s: &mut Store<Sim, Sha>, path: &str, at: u64, data: &[u8]) -> Result<(), StoreError> {
    change(s, |fs, tx| {
        let obj = match resolve(fs, tx, ROOT_DIR, path) {
            Ok((obj, _)) => obj,
            Err(FsError::NotFound) => create(fs, tx, ROOT_DIR, path, 0)?,
            Err(e) => return Err(e),
        };
        fs.write(tx, obj, at, data)
    })
}

fn get(s: &mut Store<Sim, Sha>, path: &str) -> Result<Vec<u8>, FsError> {
    s.read(|fs, tx| {
        let (obj, _) = resolve(fs, tx, ROOT_DIR, path)?;
        let size = fs.stat(tx, obj)?.size;
        fs.read(tx, obj, 0, size as usize)
    })
}

/// Todos os caminhos com o conteúdo (pasta: `None`).
fn tree(s: &mut Store<Sim, Sha>) -> BTreeMap<String, Option<Vec<u8>>> {
    s.read(|fs, tx| {
        let mut out = BTreeMap::new();
        let mut todo = vec![(ROOT_DIR, String::new())];
        while let Some((dir, at)) = todo.pop() {
            for (name, obj, kind) in fs.readdir(tx, dir)? {
                let path = format!("{at}{name}");
                if kind == ObjKind::Dir {
                    todo.push((obj, format!("{path}/")));
                    out.insert(path, None);
                } else {
                    let size = fs.stat(tx, obj)?.size;
                    out.insert(path, Some(fs.read(tx, obj, 0, size as usize)?));
                }
            }
        }
        Ok(out)
    })
    .unwrap()
}

fn pattern(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i % 253) as u8 ^ seed).collect()
}

#[test]
fn grava_e_volta_igual_depois_de_remontar_em_outra_epoca() {
    let mut s = mount(formatted(512));
    put(&mut s, "a.txt", 0, b"um").unwrap();
    change(&mut s, |fs, tx| mkdir(fs, tx, ROOT_DIR, "d", 0)).unwrap();
    put(&mut s, "d/grande", 0, &pattern(20_000, 1)).unwrap();
    let before = tree(&mut s);
    let mut s = mount(s.into_io());
    assert_eq!(tree(&mut s), before);
    put(&mut s, "a.txt", 2, b"dois").unwrap();
    let mut s = mount(s.into_io());
    assert_eq!(get(&mut s, "a.txt").unwrap(), b"umdois");
    assert_eq!(get(&mut s, "d/grande").unwrap(), pattern(20_000, 1));
    assert_eq!(s.sb.epochs, 3);
}

/// O item de um arquivo de 1023 ou 1024 bytes não cabe mais embutido.
#[test]
fn tamanhos_em_volta_do_limite_do_conteudo_embutido() {
    let mut s = mount(formatted(512));
    for n in [1022, 1023, 1024, 1025, 4095, 4096, 4097] {
        let name = n.to_string();
        put(&mut s, &name, 0, &pattern(n, 7)).unwrap();
        assert_eq!(get(&mut s, &name).unwrap(), pattern(n, 7), "{n}");
    }
}

#[test]
fn truncate_descarta_o_fim_e_crescer_le_zeros() {
    let mut s = mount(formatted(512));
    let sizes = [0usize, 10, 1023, 1024, 4096, 6000, 12_288, 20_000];
    for from in sizes {
        for to in sizes {
            put(&mut s, "f", 0, &pattern(from, 3)).unwrap();
            let cut = |s: &mut Store<Sim, Sha>, n: usize| {
                change(s, |fs, tx| {
                    let (obj, _) = resolve(fs, tx, ROOT_DIR, "f")?;
                    fs.truncate(tx, obj, n as u64)
                })
                .unwrap();
            };
            cut(&mut s, to);
            let mut want = pattern(from, 3);
            want.resize(to, 0);
            assert_eq!(get(&mut s, "f").unwrap(), want, "{from} -> {to}");
            // O que foi cortado não volta.
            cut(&mut s, 25_000);
            want.resize(25_000, 0);
            assert_eq!(get(&mut s, "f").unwrap(), want, "{from} -> {to} -> 25000");
            change(&mut s, |fs, tx| remove(fs, tx, ROOT_DIR, "f")).unwrap();
        }
    }
}

/// Um deslocamento hostil não estoura as contas de bloco.
#[test]
fn deslocamento_no_fim_do_u64_e_recusado() {
    let mut s = mount(formatted(64));
    put(&mut s, "a", 0, b"um").unwrap();
    let want = Err(StoreError::Fs(FsError::Io(IoError::BadRequest)));
    for at in [u64::MAX - 100, u64::MAX - 1, 1 << 49] {
        assert_eq!(put(&mut s, "a", at, b"x"), want);
        let r = change(&mut s, |fs, tx| {
            let (obj, _) = resolve(fs, tx, ROOT_DIR, "a")?;
            fs.truncate(tx, obj, at)
        });
        assert_eq!(r, want);
    }
    assert_eq!(get(&mut s, "a").unwrap(), b"um");
}

#[test]
fn truncate_e_remove_devolvem_os_blocos() {
    let mut s = mount(formatted(256));
    // Bem mais que o volume, se algum bloco ficasse preso.
    for i in 0..60 {
        put(&mut s, "f", 0, &pattern(100_000, i)).unwrap();
        change(&mut s, |fs, tx| {
            let (obj, _) = resolve(fs, tx, ROOT_DIR, "f")?;
            fs.truncate(tx, obj, 500)
        })
        .unwrap();
        put(&mut s, "f", 0, &pattern(100_000, i)).unwrap();
        change(&mut s, |fs, tx| remove(fs, tx, ROOT_DIR, "f")).unwrap();
    }
}

#[test]
fn sem_espaco_nao_muda_nada_e_nao_perde_blocos() {
    let mut s = mount(formatted(64));
    put(&mut s, "fica", 0, &pattern(8000, 2)).unwrap();
    let before = tree(&mut s);
    for _ in 0..50 {
        let r = put(&mut s, "cheio", 0, &pattern(400_000, 1));
        assert_eq!(r, Err(StoreError::Fs(FsError::Io(IoError::Full))));
    }
    assert_eq!(tree(&mut s), before);
    put(&mut s, "cabe", 0, &pattern(100_000, 1)).unwrap();
    assert_eq!(tree(&mut mount(s.into_io())).len(), 2);
}

#[test]
fn caminhos_e_regras_do_rename_e_do_remove() {
    let mut s = mount(formatted(512));
    change(&mut s, |fs, tx| {
        mkdir(fs, tx, ROOT_DIR, "d", 0)?;
        mkdir(fs, tx, ROOT_DIR, "d/e", 0)?;
        create(fs, tx, ROOT_DIR, "d/a", 0)?;
        create(fs, tx, ROOT_DIR, "b", 0)
    })
    .unwrap();
    let before = tree(&mut s);
    let err = |s: &mut Store<Sim, Sha>, from: &str, to: &str| {
        change(s, |fs, tx| rename(fs, tx, ROOT_DIR, from, to))
    };
    for (from, to, want) in [
        ("d", "d/e/d", FsError::BadName),
        ("", "x", FsError::BadName),
        ("b", "", FsError::BadName),
        ("b", "/x", FsError::BadName),
        ("b", "../x", FsError::BadName),
        ("b", "d/..", FsError::BadName),
        ("b", "d/a", FsError::Exists),
        ("b", "b", FsError::Exists),
        ("b", "nada/x", FsError::NotFound),
        ("nada", "x", FsError::NotFound),
        ("d/a", "b/x", FsError::NotDir),
    ] {
        assert_eq!(err(&mut s, from, to), Err(want.into()), "{from} -> {to}");
    }
    assert_eq!(
        change(&mut s, |fs, tx| remove(fs, tx, ROOT_DIR, "d")),
        Err(FsError::NotEmpty.into())
    );
    assert_eq!(tree(&mut s), before);
    // Uma pasta vai com o conteúdo; `dx` não está dentro de `d`.
    err(&mut s, "d", "dx").unwrap();
    assert!(tree(&mut s).contains_key("dx/a"));
}

#[test]
fn lixeira_guarda_o_caminho_antigo_e_restaura() {
    let mut s = mount(formatted(512));
    change(&mut s, |fs, tx| mkdir(fs, tx, ROOT_DIR, "docs", 0)).unwrap();
    let bin = |s: &mut Store<Sim, Sha>, p: &str| change(s, |fs, tx| trash(fs, tx, ROOT_DIR, p));
    let back = |s: &mut Store<Sim, Sha>, p: &str| change(s, |fs, tx| restore(fs, tx, ROOT_DIR, p));
    put(&mut s, "docs/n", 0, b"velho").unwrap();
    bin(&mut s, "docs/n").unwrap();
    put(&mut s, "docs/n", 0, b"novo").unwrap();
    bin(&mut s, "docs/n").unwrap();
    assert_eq!(get(&mut s, ".lixeira/docs/n").unwrap(), b"novo");
    assert_eq!(get(&mut s, ".lixeira/docs/n~1").unwrap(), b"velho");
    change(&mut s, |fs, tx| remove(fs, tx, ROOT_DIR, "docs")).unwrap();
    back(&mut s, "docs/n").unwrap();
    assert_eq!(get(&mut s, "docs/n").unwrap(), b"novo");
    assert_eq!(back(&mut s, "docs/n~1"), Ok(()));
    assert_eq!(back(&mut s, "docs/n"), Err(FsError::NotFound.into()));
    // Lugar ocupado não é sobrescrito.
    bin(&mut s, "docs/n").unwrap();
    put(&mut s, "docs/n", 0, b"outro").unwrap();
    assert_eq!(back(&mut s, "docs/n"), Err(FsError::Exists.into()));
    // A própria lixeira não vai para a lixeira.
    assert_eq!(bin(&mut s, ".lixeira"), Err(FsError::BadName.into()));
    assert_eq!(bin(&mut s, ".lixeira/docs"), Err(FsError::BadName.into()));
    // Um arquivo na lixeira no lugar de uma pasta sai da frente.
    put(&mut s, "x", 0, b"arquivo").unwrap();
    bin(&mut s, "x").unwrap();
    change(&mut s, |fs, tx| {
        mkdir(fs, tx, ROOT_DIR, "x", 0)?;
        create(fs, tx, ROOT_DIR, "x/y", 0)
    })
    .unwrap();
    bin(&mut s, "x/y").unwrap();
    assert_eq!(get(&mut s, ".lixeira/x~1").unwrap(), b"arquivo");
}

/// Aceite da T-815: a queda em qualquer pedido do disco, com qualquer parte do
/// cache perdida, deixa o nome velho ou o novo, nunca os dois nem nenhum.
#[test]
fn queda_no_meio_do_rename_deixa_um_nome_so() {
    let mut s = mount(formatted(512));
    change(&mut s, |fs, tx| mkdir(fs, tx, ROOT_DIR, "d", 0)).unwrap();
    put(&mut s, "velho", 0, &pattern(9000, 4)).unwrap();
    let base = s.into_io().durable;
    let (mut old, mut new, mut rng) = (0, 0, 7u64);
    for budget in 0.. {
        let mut d = Sim::new(base.len());
        d.durable.copy_from_slice(&base);
        let mut s = mount(d);
        s.io.budget = Some(budget);
        let done = change(&mut s, |fs, tx| rename(fs, tx, ROOT_DIR, "velho", "d/novo"));
        let mut d = s.into_io();
        d.crash_partial(&mut rng);
        let mut s = mount(d);
        let t = tree(&mut s);
        match (t.get("velho"), t.get("d/novo")) {
            (Some(f), None) => {
                assert!(done.is_err(), "confirmado e sumiu (queda {budget})");
                assert_eq!(f.as_deref(), Some(&pattern(9000, 4)[..]));
                old += 1;
            }
            (None, Some(f)) => {
                assert_eq!(f.as_deref(), Some(&pattern(9000, 4)[..]));
                new += 1;
            }
            other => panic!("queda {budget}: {other:?}"),
        }
        // O volume continua gravável depois da queda.
        put(&mut s, "depois", 0, b"ok").unwrap();
        if done.is_ok() {
            break;
        }
    }
    assert!(old > 0 && new > 0, "{old} {new}");
}

/// Quedas em sequência sobre o mesmo disco: o que está no disco é sempre o
/// último commit confirmado, ou o que estava sendo confirmado.
#[test]
fn quedas_seguidas_nunca_perdem_o_confirmado() {
    let mut d = formatted(256);
    let mut rng = 0x1234_5678_u64;
    let mut next = move |n: u64| {
        rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (rng >> 33) % n
    };
    let mut committed = tree(&mut mount(formatted(256)));
    for round in 0..120 {
        let mut s = mount(d);
        assert_eq!(tree(&mut s), committed, "rodada {round}");
        s.io.budget = Some(next(120) as usize);
        let attempted = loop {
            let name = format!("f{}", next(5));
            let other = format!("f{}", next(5));
            let data = pattern(next(30_000) as usize, round);
            let op = next(4);
            let r = change(&mut s, |fs, tx| match op {
                0 => remove(fs, tx, ROOT_DIR, &name),
                1 => rename(fs, tx, ROOT_DIR, &name, &other),
                _ => {
                    let obj = match resolve(fs, tx, ROOT_DIR, &name) {
                        Ok((obj, _)) => obj,
                        Err(_) => create(fs, tx, ROOT_DIR, &name, 0)?,
                    };
                    fs.truncate(tx, obj, 0)?;
                    fs.write(tx, obj, 0, &data)
                }
            });
            match r {
                Ok(()) => committed = tree(&mut s),
                Err(StoreError::Fs(FsError::NotFound | FsError::Exists)) => {}
                // O que a operação deixaria, se o superbloco chegou ao disco.
                Err(_) => break (op, name, other, data),
            }
        };
        let mut disk = s.into_io();
        let mut seed = next(u64::MAX);
        disk.crash_partial(&mut seed);
        let mut after = mount(disk);
        let now = tree(&mut after);
        if now != committed {
            let (op, name, other, data) = attempted;
            let mut want = committed.clone();
            match op {
                0 => {
                    want.remove(&name);
                }
                1 => {
                    let f = want.remove(&name).unwrap();
                    want.insert(other, f);
                }
                _ => {
                    want.insert(name, Some(data));
                }
            }
            assert_eq!(now, want, "rodada {round}");
            committed = now;
        }
        d = after.into_io();
    }
}

#[test]
fn commit_que_falha_deixa_so_leitura_ate_remontar() {
    let mut s = mount(formatted(256));
    put(&mut s, "a", 0, b"um").unwrap();
    s.io.budget = Some(0);
    assert_eq!(
        put(&mut s, "a", 0, b"dois"),
        Err(StoreError::Fs(FsError::Io(IoError::Io)))
    );
    s.io.budget = None;
    assert_eq!(put(&mut s, "a", 0, b"tres"), Err(StoreError::ReadOnly));
    assert_eq!(get(&mut s, "a").unwrap(), b"um");
}

#[test]
fn tabela_de_epocas_cheia_deixa_o_volume_so_leitura() {
    let mut s = mount(formatted(128));
    s.sb.epochs = optfs_format::MAX_EPOCHS;
    assert_eq!(put(&mut s, "a", 0, b"x"), Err(StoreError::ReadOnly));
}

/// A época 127 abre o segundo bloco da tabela.
#[test]
fn as_epocas_passam_para_o_segundo_bloco_da_tabela() {
    let mut s = mount(formatted(256));
    for i in 0..130 {
        put(&mut s, "a", 0, &[i]).unwrap();
        s = mount(s.into_io());
    }
    assert_eq!(s.sb.epochs, 131);
    assert_eq!(get(&mut s, "a").unwrap(), [129]);
}

#[test]
fn so_a_particao_zerada_ou_com_criacao_interrompida_e_branca() {
    let mut d = Sim::new(64);
    assert!(is_blank(&mut d, &Sha).unwrap());
    d.write(0, &[1; BLOCK_SIZE]).unwrap();
    assert!(!is_blank(&mut d, &Sha).unwrap());
    // Queda em cada pedido da criação: a partição continua criável.
    for budget in 0.. {
        let mut d = Sim::new(64);
        d.budget = Some(budget);
        let done = format_volume(&mut d, &Sha, &header(), keys(), NAME, 0, &[8; 32]).is_ok();
        d.crash();
        if done {
            assert!(!is_blank(&mut d, &Sha).unwrap());
            break;
        }
        assert!(is_blank(&mut d, &Sha).unwrap(), "queda {budget}");
    }
    // Um volume em uso que perdeu os dois cabeçalhos não é apagado.
    let mut s = mount(formatted(64));
    put(&mut s, "a", 0, b"x").unwrap();
    put(&mut s, "a", 0, b"y").unwrap();
    let mut d = s.into_io();
    d.write(0, &[0; BLOCK_SIZE]).unwrap();
    d.write(63, &[0; BLOCK_SIZE]).unwrap();
    assert!(!is_blank(&mut d, &Sha).unwrap());
}

#[test]
fn a_escrita_depois_do_snapshot_nao_o_estraga() {
    let mut s = mount(formatted(512));
    put(&mut s, "a", 0, &pattern(20_000, 1)).unwrap();
    change(&mut s, |fs, tx| fs.snapshot(tx, "antes")).unwrap();
    for seed in 2..12 {
        put(&mut s, "a", 0, &pattern(20_000, seed)).unwrap();
    }
    let mut s = mount(s.into_io());
    put(&mut s, "b", 0, &pattern(50_000, 9)).unwrap();
    let old = s
        .read(|fs, tx| {
            let view = fs.view(tx, "antes")?;
            let (obj, _) = resolve(&view, tx, ROOT_DIR, "a")?;
            view.read(tx, obj, 0, 20_000)
        })
        .unwrap();
    assert_eq!(old, pattern(20_000, 1));
}

#[test]
fn volume_cheio_ainda_deixa_apagar() {
    let mut s = mount(formatted(256));
    put(&mut s, "grande", 0, &pattern(100_000, 1)).unwrap();
    let full = Err(StoreError::Fs(FsError::Io(IoError::Full)));
    // Enche com pedaços cada vez menores, até nem um arquivo novo caber.
    let mut n = 0;
    for size in [40_000, 9000, 100] {
        loop {
            n += 1;
            match put(&mut s, &format!("f{n}"), 0, &pattern(size, 3)) {
                Ok(()) => {}
                r => {
                    assert_eq!(r, full);
                    break;
                }
            }
        }
    }
    let names: Vec<String> = tree(&mut s).into_keys().collect();
    for name in &names {
        change(&mut s, |fs, tx| remove(fs, tx, ROOT_DIR, name)).unwrap_or_else(|e| {
            panic!("remover {name}: {e:?}");
        });
    }
    assert!(tree(&mut s).is_empty());
    put(&mut s, "de-novo", 0, &pattern(100_000, 1)).unwrap();
}

#[test]
fn nome_longo_vai_duas_vezes_para_a_lixeira() {
    let mut s = mount(formatted(512));
    for name in ["x".repeat(255), "é".repeat(127)] {
        for _ in 0..3 {
            put(&mut s, &name, 0, b"ok").unwrap();
            change(&mut s, |fs, tx| trash(fs, tx, ROOT_DIR, &name)).unwrap();
        }
    }
}

/// Partição grande demais: nada é lido nem gravado.
struct Huge;
impl BlockIo for Huge {
    fn blocks(&self) -> u64 {
        super::MAX_WRITE_BLOCKS + 1
    }
    fn read(&mut self, _: u64, _: &mut [u8; BLOCK_SIZE]) -> Result<(), IoError> {
        panic!("leu")
    }
    fn write(&mut self, _: u64, _: &[u8; BLOCK_SIZE]) -> Result<(), IoError> {
        panic!("gravou")
    }
    fn flush(&mut self) -> Result<(), IoError> {
        panic!("descarregou")
    }
}

#[test]
fn nao_cria_volume_que_nao_poderia_gravar() {
    let r = format_volume(&mut Huge, &Sha, &header(), keys(), NAME, 0, &[8; 32]);
    assert_eq!(r, Err(crate::VolumeError::Unsupported));
}

#[test]
fn cabecalho_pela_metade_recria_e_outro_sistema_de_arquivos_fica() {
    // Só parte do cabeçalho chegou ao disco.
    let mut d = formatted(64);
    d.write(0, &[1; BLOCK_SIZE]).unwrap();
    d.write(63, &[0; BLOCK_SIZE]).unwrap();
    assert!(is_blank(&mut d, &Sha).unwrap());
    // O superbloco do btrfs fica em 64 KiB.
    let mut d = Sim::new(64);
    d.write(16, &[1; BLOCK_SIZE]).unwrap();
    assert!(!is_blank(&mut d, &Sha).unwrap());
}
