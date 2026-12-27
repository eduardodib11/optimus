//! Origem gravada no arquivo (T-817): sem o `files.trust`, nenhuma sequência
//! de operações tira uma etiqueta de um objeto.

#![allow(clippy::cast_possible_truncation)]

use std::collections::BTreeMap;
use std::format;
use std::vec;

use optfs_format::KeyKind;

use super::Store;
use super::tests::{Sha, change, formatted, mount};
use crate::fs::key;
use crate::sim::Sim;
use crate::{
    AI, EXTERNAL, FsError, LOCAL, ObjKind, ROOT_DIR, SYSTEM, USER, create, mkdir, remove, rename,
    resolve, restore, seen, stamp, trash,
};

/// Etiquetas de `path`.
fn labels(s: &mut Store<Sim, Sha>, path: &str) -> u8 {
    s.read(|fs, tx| {
        let (obj, _) = resolve(fs, tx, ROOT_DIR, path)?;
        fs.origin(tx, obj)
    })
    .unwrap()
}

#[test]
fn quem_le_um_arquivo_do_usuario_leva_dado_local() {
    assert_eq!(seen(USER), USER | LOCAL);
    assert_eq!(seen(SYSTEM), SYSTEM | LOCAL);
    // A página que o `fetchd` baixou, e o arquivo sem origem.
    assert_eq!(seen(EXTERNAL), EXTERNAL);
    // A IA juntou texto de fora com outra coisa.
    assert_eq!(seen(EXTERNAL | AI), EXTERNAL | AI | LOCAL);
}

/// Etiquetas de cada objeto alcançável a partir da raiz.
fn all(s: &mut Store<Sim, Sha>) -> BTreeMap<u64, u8> {
    s.read(|fs, tx| {
        let mut out = BTreeMap::new();
        let mut todo = vec![ROOT_DIR];
        while let Some(dir) = todo.pop() {
            for (_, obj, kind) in fs.readdir(tx, dir)? {
                out.insert(obj, fs.origin(tx, obj)?);
                if kind == ObjKind::Dir {
                    todo.push(obj);
                }
            }
        }
        Ok(out)
    })
    .unwrap()
}

#[test]
fn quem_nao_declara_escreve_external_e_o_manifesto_manda() {
    assert_eq!(stamp(0, 0), EXTERNAL);
    assert_eq!(stamp(0, USER | AI), USER | AI);
    assert_eq!(stamp(EXTERNAL, USER), EXTERNAL);
    assert_eq!(stamp(EXTERNAL, 0), EXTERNAL);
}

#[test]
fn sem_o_item_e_external_e_so_se_acrescenta() {
    let mut s = mount(formatted(256));
    change(&mut s, |fs, tx| {
        // Criado por fora do `create`, sem o item.
        fs.create_file(tx, ROOT_DIR, "velho")?;
        create(fs, tx, ROOT_DIR, "novo", USER)?;
        create(fs, tx, ROOT_DIR, "mudo", 0)
    })
    .unwrap();
    assert_eq!(labels(&mut s, "velho"), EXTERNAL);
    assert_eq!(labels(&mut s, "novo"), USER);
    assert_eq!(labels(&mut s, "mudo"), EXTERNAL);
    change(&mut s, |fs, tx| {
        for (path, add) in [("velho", USER), ("novo", AI), ("mudo", LOCAL)] {
            let (obj, _) = resolve(fs, tx, ROOT_DIR, path)?;
            fs.write_labeled(tx, obj, 0, b"x", add)?;
            fs.add_origin(tx, obj, 0)?;
        }
        Ok(())
    })
    .unwrap();
    // Depois de remontar também.
    let mut s = mount(s.into_io());
    assert_eq!(labels(&mut s, "velho"), EXTERNAL | USER);
    assert_eq!(labels(&mut s, "novo"), USER | AI);
    assert_eq!(labels(&mut s, "mudo"), EXTERNAL | LOCAL);
}

#[test]
fn item_que_nao_se_entende_vale_external() {
    let mut s = mount(formatted(256));
    for (bytes, want) in [
        (&[0u8][..], EXTERNAL),
        (&[0x80 | USER], EXTERNAL | USER),
        (&[USER, USER], EXTERNAL),
        (&[SYSTEM], SYSTEM),
    ] {
        let got = change(&mut s, |fs, tx| {
            let obj = match resolve(fs, tx, ROOT_DIR, "a") {
                Ok((obj, _)) => obj,
                Err(_) => create(fs, tx, ROOT_DIR, "a", 0)?,
            };
            fs.put(tx, key(obj, KeyKind::Xattr, 0), bytes)?;
            fs.origin(tx, obj)
        });
        assert_eq!(got.unwrap(), want, "{bytes:?}");
    }
}

#[test]
fn apagar_leva_o_item_junto() {
    let mut s = mount(formatted(256));
    let left = change(&mut s, |fs, tx| {
        let obj = create(fs, tx, ROOT_DIR, "a", USER)?;
        remove(fs, tx, ROOT_DIR, "a")?;
        assert_eq!(fs.origin(tx, obj), Err(FsError::NotFound));
        Ok(tx.get(&fs.root, &key(obj, KeyKind::Xattr, 0))?)
    });
    assert_eq!(left.unwrap(), None);
}

#[test]
fn lixeira_e_restauracao_levam_a_origem_das_pastas() {
    let mut s = mount(formatted(256));
    change(&mut s, |fs, tx| {
        mkdir(fs, tx, ROOT_DIR, "web", EXTERNAL)?;
        mkdir(fs, tx, ROOT_DIR, "web/sub", AI)?;
        create(fs, tx, ROOT_DIR, "web/sub/a", USER)?;
        trash(fs, tx, ROOT_DIR, "web/sub/a")
    })
    .unwrap();
    assert_eq!(labels(&mut s, ".lixeira"), SYSTEM);
    assert_eq!(labels(&mut s, ".lixeira/web"), EXTERNAL);
    assert_eq!(labels(&mut s, ".lixeira/web/sub"), AI);
    assert_eq!(labels(&mut s, ".lixeira/web/sub/a"), USER);
    change(&mut s, |fs, tx| {
        remove(fs, tx, ROOT_DIR, "web/sub")?;
        remove(fs, tx, ROOT_DIR, "web")?;
        restore(fs, tx, ROOT_DIR, "web/sub/a")
    })
    .unwrap();
    // As pastas recriadas não ficam mais limpas do que eram.
    assert_eq!(labels(&mut s, "web"), EXTERNAL);
    assert_eq!(labels(&mut s, "web/sub"), AI);
    assert_eq!(labels(&mut s, "web/sub/a"), USER);
}

/// Propriedade (aceite da T-817): em sequências sorteadas de operações, com
/// remontagens, nenhum objeto perde uma etiqueta, e cada um tem pelo menos
/// as que foram declaradas nele.
#[test]
fn nenhuma_sequencia_de_operacoes_tira_uma_etiqueta() {
    const PATHS: [&str; 7] = ["a", "b", "d", "d/a", "d/b", "d/d", "d/d/a"];
    let mut rng = 0x0DDB_A117_u64;
    let mut next = move |n: usize| {
        rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (rng >> 33) as usize % n
    };
    let mut done = [0u32; 10];
    for round in 0..40 {
        let mut s = mount(formatted(512));
        // O que cada objeto tem de ter: o declarado e o já visto.
        let mut must: BTreeMap<u64, u8> = BTreeMap::new();
        for step in 0..150 {
            let (op, path, to) = (next(10), PATHS[next(7)], PATHS[next(7)]);
            let declared = next(32) as u8;
            if op == 9 {
                s = mount(s.into_io());
                done[op] += 1;
            }
            let r = change(&mut s, |fs, tx| {
                let found = |fs: &_, tx: &mut _| resolve(fs, tx, ROOT_DIR, path).map(|f| f.0);
                Ok(match op {
                    0 => Some((create(fs, tx, ROOT_DIR, path, declared)?, declared)),
                    1 => Some((mkdir(fs, tx, ROOT_DIR, path, declared)?, declared)),
                    2 => {
                        let obj = found(fs, tx)?;
                        let add = stamp(0, declared);
                        fs.write_labeled(tx, obj, next(9000) as u64, b"dado", add)?;
                        Some((obj, add))
                    }
                    3 => {
                        let obj = found(fs, tx)?;
                        fs.truncate(tx, obj, next(9000) as u64)?;
                        None
                    }
                    4 => rename(fs, tx, ROOT_DIR, path, to).map(|()| None)?,
                    5 => remove(fs, tx, ROOT_DIR, path).map(|()| None)?,
                    6 => trash(fs, tx, ROOT_DIR, path).map(|()| None)?,
                    7 => restore(fs, tx, ROOT_DIR, path).map(|()| None)?,
                    8 => {
                        let obj = found(fs, tx)?;
                        fs.add_origin(tx, obj, declared)?;
                        Some((obj, declared))
                    }
                    _ => None,
                })
            });
            if let Ok(touched) = r {
                done[op] += u32::from(op != 9);
                if let Some((obj, add)) = touched {
                    // Criar sem declarar nada é `EXTERNAL`.
                    let add = if op <= 1 { stamp(0, add) } else { add };
                    *must.entry(obj).or_default() |= add;
                }
            }
            for (obj, have) in all(&mut s) {
                let want = must.entry(obj).or_insert(have);
                let at = format!("rodada {round}, passo {step}, op {op} {path} {to}");
                assert_eq!(have & *want, *want, "objeto {obj}: {at}");
                *want = have;
            }
        }
    }
    assert!(done.iter().all(|&n| n > 20), "operação sem sorte: {done:?}");
}
