//! Ferramentas de arquivos da IA (T-845): o que cada uma faz no volume, o que
//! recusa, e desfazer um plano pelo snapshot.

use std::format;
use std::string::{String, ToString};
use std::vec;
use std::vec::Vec;

use super::Store;
use super::tests::{Sha, change, formatted, mount};
use crate::files::{
    Entry, ToolError, create_text, list_page, move_labeled, read_text, search_page, write_text,
};
use crate::sim::Sim;
use crate::undo::{SNAPSHOT_TTL_SECS, SNAPSHOTS_KEPT};
use crate::{
    AI, EXTERNAL, Fs, FsError, LOCAL, ROOT_DIR, SYSTEM, StoreError, TRASH, USER, mkdir, remove,
    resolve, trash,
};

type Vol = Store<Sim, Sha>;

/// A pasta do usuário nos testes; `fora` é irmã dela, para nada vazar.
const HOME: &str = "user";

#[allow(
    clippy::unnecessary_wraps,
    reason = "é a assinatura que o `write` pede"
)]
fn salt() -> Option<[u8; 32]> {
    Some([9; 32])
}

fn volume() -> Vol {
    let mut s = mount(formatted(512));
    change(&mut s, |fs, tx| {
        mkdir(fs, tx, ROOT_DIR, HOME, SYSTEM)?;
        mkdir(fs, tx, ROOT_DIR, "fora", SYSTEM)?;
        crate::create(fs, tx, ROOT_DIR, "fora/segredo.txt", USER)
    })
    .unwrap();
    s
}

fn home(s: &mut Vol) -> u64 {
    s.read(|fs, tx| resolve(fs, tx, ROOT_DIR, HOME)).unwrap().0
}

fn create(s: &mut Vol, path: &str, text: &str, labels: u8) -> Result<(), StoreError> {
    let root = home(s);
    change(s, |fs, tx| create_text(fs, tx, root, path, text, labels))
}

fn folder(s: &mut Vol, path: &str) {
    let root = home(s);
    change(s, |fs, tx| mkdir(fs, tx, root, path, USER)).unwrap();
}

fn read(s: &mut Vol, path: &str) -> Result<(String, u8), ToolError> {
    let root = home(s);
    let mut out = None;
    let r = s.read(|fs, tx| {
        out = Some(read_text(fs, tx, root, path, 0, 3072));
        Ok(())
    });
    r.unwrap();
    out.unwrap().map(|t| (t.text, t.origin))
}

fn list(s: &mut Vol, path: &str) -> Vec<Entry> {
    let root = home(s);
    s.read(|fs, tx| list_page(fs, tx, root, path, 0, 100))
        .unwrap()
        .0
}

fn names(s: &mut Vol, path: &str) -> Vec<String> {
    list(s, path).into_iter().map(|e| e.name).collect()
}

/// Caminho, tamanho, conteúdo e etiquetas de tudo na pasta do usuário.
fn snapshot_of(s: &mut Vol) -> Vec<(String, bool, Vec<u8>, u8)> {
    let root = home(s);
    s.read(|fs, tx| {
        let mut out = Vec::new();
        let mut todo = vec![(root, String::new())];
        while let Some((dir, at)) = todo.pop() {
            for (name, obj, kind) in fs.readdir(tx, dir)? {
                let path = format!("{at}{name}");
                let is_dir = kind == crate::ObjKind::Dir;
                let size = fs.stat(tx, obj)?.size;
                let data = if is_dir {
                    Vec::new()
                } else {
                    fs.read(tx, obj, 0, usize::try_from(size).unwrap())?
                };
                out.push((path.clone(), is_dir, data, fs.origin(tx, obj)?));
                if is_dir {
                    todo.push((obj, format!("{path}/")));
                }
            }
        }
        out.sort();
        Ok(out)
    })
    .unwrap()
}

#[test]
fn listar_devolve_entradas_em_ordem_com_a_origem_e_esconde_a_lixeira() {
    let mut s = volume();
    create(&mut s, "b.txt", "bb", EXTERNAL).unwrap();
    create(&mut s, "a.txt", "a", USER).unwrap();
    folder(&mut s, "docs");
    create(&mut s, "velho.txt", "x", USER).unwrap();
    let root = home(&mut s);
    change(&mut s, |fs, tx| trash(fs, tx, root, "velho.txt")).unwrap();

    let got = list(&mut s, "");
    let got: Vec<_> = got
        .iter()
        .map(|e| (e.name.as_str(), e.is_dir, e.size, e.origin))
        .collect();
    assert_eq!(
        got,
        [
            ("a.txt", false, 1, USER),
            ("b.txt", false, 2, EXTERNAL),
            ("docs", true, 0, USER),
        ]
    );
    // A lixeira se lista pedindo por ela.
    assert_eq!(names(&mut s, TRASH), ["velho.txt"]);
}

#[test]
fn listar_pagina_a_pagina_nao_repete_nem_pula() {
    let mut s = volume();
    for i in 0..5 {
        create(&mut s, &format!("f{i}"), "", USER).unwrap();
    }
    let root = home(&mut s);
    let (mut cursor, mut seen) = (0, Vec::new());
    loop {
        let (page, next) = s
            .read(|fs, tx| list_page(fs, tx, root, "", cursor, 2))
            .unwrap();
        assert!(page.len() <= 2);
        seen.extend(page.into_iter().map(|e| e.name));
        if next == 0 {
            break;
        }
        cursor = next;
    }
    assert_eq!(seen, ["f0", "f1", "f2", "f3", "f4"]);
}

#[test]
fn listar_recusa_arquivo_e_caminho_que_sai_da_pasta() {
    let mut s = volume();
    create(&mut s, "a.txt", "a", USER).unwrap();
    let root = home(&mut s);
    let page = |s: &mut Vol, p: &str| s.read(|fs, tx| list_page(fs, tx, root, p, 0, 8));
    assert_eq!(page(&mut s, "a.txt").unwrap_err(), FsError::NotDir);
    assert_eq!(page(&mut s, "../fora").unwrap_err(), FsError::BadName);
    assert_eq!(page(&mut s, "nada").unwrap_err(), FsError::NotFound);
}

#[test]
fn procurar_acha_pelo_nome_em_qualquer_pasta_sem_distinguir_maiusculas() {
    let mut s = volume();
    folder(&mut s, "docs");
    create(&mut s, "docs/Contrato.pdf", "c", EXTERNAL).unwrap();
    create(&mut s, "contrato-2.txt", "c", USER).unwrap();
    create(&mut s, "nota.txt", "n", USER).unwrap();
    create(&mut s, "contrato-velho", "n", USER).unwrap();
    let root = home(&mut s);
    change(&mut s, |fs, tx| trash(fs, tx, root, "contrato-velho")).unwrap();

    let (hits, next) = s
        .read(|fs, tx| search_page(fs, tx, root, "CONTRATO", 0, 3))
        .unwrap();
    let got: Vec<_> = hits.iter().map(|h| (h.path.as_str(), h.origin)).collect();
    assert_eq!(
        got,
        [("contrato-2.txt", USER), ("docs/Contrato.pdf", EXTERNAL)]
    );
    assert_eq!(next, 0);

    // Fora da pasta não se procura.
    let (none, _) = s
        .read(|fs, tx| search_page(fs, tx, root, "segredo", 0, 3))
        .unwrap();
    assert!(none.is_empty());
    let (page, next) = s
        .read(|fs, tx| search_page(fs, tx, root, "t", 0, 1))
        .unwrap();
    assert_eq!((page.len(), next), (1, 1));
}

#[test]
fn ler_devolve_o_texto_com_a_origem_em_pedacos_sem_partir_caractere() {
    let mut s = volume();
    let text = "ação ".repeat(10);
    create(&mut s, "a.txt", &text, EXTERNAL).unwrap();
    assert_eq!(read(&mut s, "a.txt").unwrap(), (text.clone(), EXTERNAL));

    let root = home(&mut s);
    let (mut at, mut got) = (0, String::new());
    loop {
        let mut piece = None;
        s.read(|fs, tx| {
            piece = Some(read_text(fs, tx, root, "a.txt", at, 4));
            Ok(())
        })
        .unwrap();
        let piece = piece.unwrap().unwrap();
        assert!(piece.text.len() <= 4);
        got.push_str(&piece.text);
        if piece.next == 0 {
            break;
        }
        at = piece.next;
    }
    assert_eq!(got, text);
}

#[test]
fn ler_recusa_binario_pasta_e_o_que_nao_existe() {
    let mut s = volume();
    folder(&mut s, "docs");
    create(&mut s, "a.bin", "x", USER).unwrap();
    let root = home(&mut s);
    change(&mut s, |fs, tx| {
        let (obj, _) = resolve(fs, tx, root, "a.bin")?;
        fs.write(tx, obj, 0, &[0xff, 0xfe, 0])
    })
    .unwrap();
    assert_eq!(read(&mut s, "a.bin").unwrap_err(), ToolError::NotText);
    assert_eq!(
        read(&mut s, "docs").unwrap_err(),
        ToolError::Fs(FsError::IsDir)
    );
    assert_eq!(
        read(&mut s, "nada").unwrap_err(),
        ToolError::Fs(FsError::NotFound)
    );
    assert_eq!(
        read(&mut s, "/a.bin").unwrap_err(),
        ToolError::Fs(FsError::BadName)
    );
}

#[test]
fn criar_nao_sobrescreve_e_escrever_troca_o_conteudo_somando_a_origem() {
    let mut s = volume();
    create(&mut s, "a.txt", "um texto comprido", USER).unwrap();
    assert_eq!(
        create(&mut s, "a.txt", "outro", USER),
        Err(StoreError::Fs(FsError::Exists))
    );
    let root = home(&mut s);
    change(&mut s, |fs, tx| {
        write_text(fs, tx, root, "a.txt", "curto", EXTERNAL | AI)
    })
    .unwrap();
    assert_eq!(
        read(&mut s, "a.txt").unwrap(),
        ("curto".to_string(), USER | EXTERNAL | AI)
    );
    folder(&mut s, "docs");
    let write = |s: &mut Vol, p: &str| change(s, |fs, tx| write_text(fs, tx, root, p, "x", USER));
    assert_eq!(
        write(&mut s, "nada"),
        Err(StoreError::Fs(FsError::NotFound))
    );
    assert_eq!(write(&mut s, "docs"), Err(StoreError::Fs(FsError::IsDir)));
}

#[test]
fn escrever_guarda_o_conteudo_antigo_na_lixeira() {
    let mut s = volume();
    folder(&mut s, "docs");
    create(&mut s, "docs/a.txt", "primeiro", USER).unwrap();
    let root = home(&mut s);
    let mut write = |text: &str| {
        change(&mut s, |fs, tx| {
            write_text(fs, tx, root, "docs/a.txt", text, EXTERNAL)
        })
        .unwrap();
    };
    write("segundo");
    write("");
    // Sem conteúdo, não há o que guardar.
    write("quarto");
    assert_eq!(
        read(&mut s, "docs/a.txt").unwrap(),
        ("quarto".to_string(), USER | EXTERNAL)
    );
    assert_eq!(
        read(&mut s, ".lixeira/docs/a.txt").unwrap(),
        ("segundo".to_string(), USER | EXTERNAL)
    );
    assert_eq!(
        read(&mut s, ".lixeira/docs/a.txt~1").unwrap(),
        ("primeiro".to_string(), USER)
    );
    assert_eq!(list(&mut s, ".lixeira/docs").len(), 2);
}

#[test]
fn criar_escrever_e_mover_recusam_a_lixeira() {
    let mut s = volume();
    create(&mut s, "a.txt", "a", USER).unwrap();
    create(&mut s, "b.txt", "b", USER).unwrap();
    let root = home(&mut s);
    change(&mut s, |fs, tx| trash(fs, tx, root, "a.txt")).unwrap();
    let recusa = Err(StoreError::Fs(FsError::BadName));
    let mv = |s: &mut Vol, from: &str, to: &str| {
        change(s, |fs, tx| move_labeled(fs, tx, root, from, to, USER))
    };
    assert_eq!(create(&mut s, ".lixeira/c.txt", "c", USER), recusa);
    assert_eq!(
        change(&mut s, |fs, tx| {
            write_text(fs, tx, root, ".lixeira/a.txt", "", USER)
        }),
        recusa
    );
    assert_eq!(mv(&mut s, ".lixeira/a.txt", "c.txt"), recusa);
    assert_eq!(mv(&mut s, ".lixeira", "lixo"), recusa);
    assert_eq!(mv(&mut s, "b.txt", ".lixeira/a.txt"), recusa);
    assert_eq!(read(&mut s, ".lixeira/a.txt").unwrap().0, "a");
}

#[test]
fn mover_soma_a_origem_de_quem_escolheu_o_nome() {
    let mut s = volume();
    create(&mut s, "a.txt", "a", USER).unwrap();
    let root = home(&mut s);
    change(&mut s, |fs, tx| {
        move_labeled(fs, tx, root, "a.txt", "b.txt", EXTERNAL)
    })
    .unwrap();
    assert_eq!(
        read(&mut s, "b.txt").unwrap(),
        ("a".to_string(), USER | EXTERNAL)
    );
}

#[test]
fn confiar_tira_external_so_do_arquivo_pedido() {
    let mut s = volume();
    create(&mut s, "a.txt", "a", EXTERNAL).unwrap();
    create(&mut s, "b.txt", "b", EXTERNAL | LOCAL).unwrap();
    folder(&mut s, "docs");
    let root = home(&mut s);
    change(&mut s, |fs, tx| crate::files::trust(fs, tx, root, "a.txt")).unwrap();
    change(&mut s, |fs, tx| crate::files::trust(fs, tx, root, "b.txt")).unwrap();
    assert_eq!(read(&mut s, "a.txt").unwrap().1, USER);
    assert_eq!(read(&mut s, "b.txt").unwrap().1, USER | LOCAL);
    assert_eq!(
        change(&mut s, |fs, tx| crate::files::trust(fs, tx, root, "docs")),
        Err(StoreError::Fs(FsError::IsDir))
    );
}

#[test]
fn modificado_guarda_a_hora_da_ultima_escrita() {
    let mut s = volume();
    s.set_now(1_000);
    create(&mut s, "a.txt", "a", USER).unwrap();
    assert_eq!(list(&mut s, "")[0].modified, 1_000);
    s.set_now(2_000);
    let root = home(&mut s);
    change(&mut s, |fs, tx| {
        write_text(fs, tx, root, "a.txt", "b", USER)
    })
    .unwrap();
    assert_eq!(list(&mut s, "")[0].modified, 2_000);
}

/// Uma pasta com um pouco de tudo, grande o bastante para usar blocos.
fn populated() -> Vol {
    let mut s = volume();
    folder(&mut s, "docs");
    folder(&mut s, "docs/antigos");
    create(&mut s, "docs/nota.txt", "nota", USER).unwrap();
    create(&mut s, "docs/antigos/carta.txt", "carta", EXTERNAL).unwrap();
    create(&mut s, "solto.txt", "solto", USER).unwrap();
    let root = home(&mut s);
    change(&mut s, |fs, tx| {
        let obj = crate::create(fs, tx, root, "grande.bin", USER)?;
        let body: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        fs.write(tx, obj, 0, &body)
    })
    .unwrap();
    s
}

/// Desfaz como o serviço: com a hora que ele diz que o snapshot tem.
fn undo(s: &mut Vol, now: Option<u64>, id: u64) -> Result<u64, StoreError> {
    let made = s.ai_snapshot_time(now, id)?;
    s.ai_undo(salt, now, (id, made), HOME)
}

/// Um plano que mexe em tudo.
fn damage(s: &mut Vol) {
    let root = home(s);
    change(s, |fs, tx| {
        write_text(fs, tx, root, "docs/nota.txt", "trocado", EXTERNAL)?;
        move_labeled(fs, tx, root, "solto.txt", "docs/solto.txt", USER)?;
        move_labeled(fs, tx, root, "docs/antigos", "guardado", USER)?;
        trash(fs, tx, root, "guardado/carta.txt")?;
        remove(fs, tx, root, "grande.bin")?;
        crate::files::trust(fs, tx, root, "docs/nota.txt")?;
        create_text(fs, tx, root, "novo.txt", "novo", USER)?;
        mkdir(fs, tx, root, "pasta-nova", USER)?;
        create_text(fs, tx, root, "pasta-nova/x", "x", USER)
    })
    .unwrap();
}

#[test]
fn desfazer_volta_a_pasta_ao_estado_do_snapshot() {
    let mut s = populated();
    let before = snapshot_of(&mut s);
    let id = s.ai_snapshot(salt, Some(100)).unwrap();
    damage(&mut s);
    assert_ne!(snapshot_of(&mut s), before);
    // Algo fora da pasta, depois do snapshot: não é desfeito.
    change(&mut s, |fs, tx| {
        crate::create(fs, tx, ROOT_DIR, "fora/depois.txt", USER)
    })
    .unwrap();

    undo(&mut s, Some(101), id).unwrap();
    assert_eq!(snapshot_of(&mut s), before);
    let outside = s
        .read(|fs, tx| resolve(fs, tx, ROOT_DIR, "fora/depois.txt"))
        .is_ok();
    assert!(outside, "desfazer não toca no que está fora da pasta");

    // Depois de remontar o volume também.
    let mut s = mount(s.into_io());
    assert_eq!(snapshot_of(&mut s), before);
}

#[test]
fn desfazer_e_reversivel_e_o_volume_continua_gravavel() {
    let mut s = populated();
    let id = s.ai_snapshot(salt, Some(100)).unwrap();
    damage(&mut s);
    let damaged = snapshot_of(&mut s);
    let back = undo(&mut s, Some(101), id).unwrap();
    undo(&mut s, Some(102), back).unwrap();
    assert_eq!(snapshot_of(&mut s), damaged);
    // O que se grava depois não estraga o que o snapshot guarda.
    for i in 0..30 {
        create(&mut s, &format!("cheio{i}"), &"y".repeat(2000), USER).unwrap();
    }
    undo(&mut s, Some(103), id).unwrap();
    let mut s = mount(s.into_io());
    assert_eq!(
        read(&mut s, "docs/antigos/carta.txt").unwrap(),
        ("carta".to_string(), EXTERNAL)
    );
}

#[test]
fn ficam_os_oito_ultimos_por_no_maximo_sete_dias() {
    let mut s = volume();
    let ids: Vec<u64> = (0..10)
        .map(|i| {
            create(&mut s, &format!("f{i}"), "", USER).unwrap();
            s.ai_snapshot(salt, Some(1_000 + i)).unwrap()
        })
        .collect();
    assert_eq!(SNAPSHOTS_KEPT, 8);
    let gone = |s: &mut Vol, id| undo(s, Some(2_000), id).map(drop).unwrap_err();
    assert_eq!(gone(&mut s, ids[0]), StoreError::Fs(FsError::NotFound));
    assert_eq!(gone(&mut s, ids[1]), StoreError::Fs(FsError::NotFound));
    undo(&mut s, Some(2_000), ids[9]).unwrap();

    // Passados sete dias, não serve mais, nem fica ocupando espaço.
    let late = 1_009 + SNAPSHOT_TTL_SECS + 2;
    assert_eq!(
        undo(&mut s, Some(late), ids[9]),
        Err(StoreError::Fs(FsError::NotFound))
    );
    s.ai_snapshot(salt, Some(late + SNAPSHOT_TTL_SECS)).unwrap();
    let kept = s.read(Fs::snapshots).unwrap();
    assert_eq!(kept.len(), 1);
}

#[test]
fn desfazer_confere_a_hora_que_o_usuario_viu() {
    let mut s = volume();
    let id = s.ai_snapshot(salt, Some(100)).unwrap();
    let untimed = s.ai_snapshot(salt, None).unwrap();
    assert_eq!(s.ai_snapshot_time(Some(101), id), Ok(100));
    assert_eq!(s.ai_snapshot_time(Some(101), untimed), Ok(0));
    create(&mut s, "a.txt", "a", USER).unwrap();
    for made in [0, 99, 101] {
        assert_eq!(
            s.ai_undo(salt, Some(102), (id, made), HOME),
            Err(StoreError::Fs(FsError::NotFound))
        );
    }
    assert!(read(&mut s, "a.txt").is_ok());
    s.ai_undo(salt, Some(102), (id, 100), HOME).unwrap();
    assert!(read(&mut s, "a.txt").is_err());
}

#[test]
fn um_numero_que_nao_e_da_ia_nao_se_desfaz() {
    let mut s = volume();
    let other = s.write(salt, |fs, tx| fs.snapshot(tx, "backup")).unwrap();
    assert_eq!(
        undo(&mut s, Some(1), other),
        Err(StoreError::Fs(FsError::NotFound))
    );
    assert_eq!(
        undo(&mut s, Some(1), 999),
        Err(StoreError::Fs(FsError::NotFound))
    );
}

/// Uma operação qualquer das ferramentas; as que não valem são recusadas.
fn any_op(s: &mut Vol, mut next: impl FnMut() -> u64) {
    const PATHS: [&str; 8] = ["a", "b", "d", "d/a", "d/e", "d/e/f", "g", "g/a"];
    let root = home(s);
    let path = PATHS[usize::try_from(next() % 8).unwrap()];
    let other = PATHS[usize::try_from(next() % 8).unwrap()];
    let text = "z".repeat(usize::try_from(next() % 6000).unwrap());
    let op = next() % 7;
    let _ = change(s, |fs, tx| match op {
        0 => create_text(fs, tx, root, path, &text, USER),
        1 => write_text(fs, tx, root, path, &text, EXTERNAL),
        2 => move_labeled(fs, tx, root, path, other, USER),
        3 => trash(fs, tx, root, path),
        4 => remove(fs, tx, root, path),
        5 => mkdir(fs, tx, root, path, USER).map(drop),
        _ => crate::files::trust(fs, tx, root, path),
    });
}

#[test]
fn planos_ao_acaso_sempre_se_desfazem_num_volume_apertado() {
    let mut s = volume();
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut kept: Vec<(u64, Vec<_>)> = Vec::new();
    for plan in 0..60 {
        let id = s.ai_snapshot(salt, Some(1 + plan)).unwrap();
        kept.push((id, snapshot_of(&mut s)));
        if kept.len() > SNAPSHOTS_KEPT {
            kept.remove(0);
        }
        for _ in 0..next() % 12 {
            any_op(&mut s, &mut next);
        }
        if next() % 3 == 0 {
            // Desfaz um dos que ainda ficam (o mais velho sai ao guardar o
            // estado atual, menos ele mesmo).
            let at = usize::try_from(next()).unwrap() % kept.len();
            let (id, want) = kept[at].clone();
            let before = snapshot_of(&mut s);
            let back = undo(&mut s, Some(1 + plan), id).unwrap();
            assert_eq!(snapshot_of(&mut s), want, "plano {plan}");
            kept.push((back, before));
            if kept.len() > SNAPSHOTS_KEPT {
                let drop = usize::from(at == 0);
                kept.remove(drop);
            }
        }
        if plan % 17 == 0 {
            s = mount(s.into_io());
        }
    }
    for (id, _) in &kept {
        assert!(s.ai_snapshots().unwrap().iter().any(|x| x.id == *id));
    }
}
