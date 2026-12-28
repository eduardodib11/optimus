//! `vigia-caos` (T-862): o `vigia` do caos do AI Core. O primeiro passo de cada
//! plano cria `caos/<nome>.txt`; quando ele aparece, o `vigia` o apaga (para um
//! segundo `create` aparecer outra vez) e avisa o `svcmgr`, que mata o serviço
//! da vez com o plano parado na Faixa.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod comum;

use comum::{DirectoryCliente, FsError, hash};
use ostd::kabi::Error;
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

/// Uma rodada por serviço morto e uma sem queda, na ordem de `xtask/src/caos_ia.rs`.
const RODADAS: [&str; 6] = ["um", "dois", "tres", "quatro", "cinco", "seis"];
const PASSO: core::time::Duration = core::time::Duration::from_millis(500);

/// O arquivo existe? `None` se o `optfs` não respondeu (trancado). A pasta
/// morre com o `optfs` que a deu: o `vigia` sai, e o `svcmgr` o parte de novo.
fn existe(s: &mut Session, pasta: &DirectoryCliente, nome: &str) -> Option<bool> {
    match pasta.stat(&mut s.buffer, nome) {
        Ok(Ok(_)) => Some(true),
        Ok(Err(FsError::NotFound)) => Some(false),
        Err(Error::InvalidHandle) => {
            let _ = ostd::thread::exit_group(1);
            None
        }
        _ => None,
    }
}

/// O `connect` numa interface que não existe é o aviso ao `svcmgr`.
fn avisa(s: &mut Session) {
    let id = hash(b"optimus.test.Escrita@1");
    let ate = ostd::time::now_ns().saturating_add(1_000_000_000);
    let _ = s.connect_svc_until(id, 0, ate);
}

fn caminho<'a>(pasta: &str, nome: &str, fim: &str, buf: &'a mut [u8; 32]) -> &'a str {
    let mut n = 0;
    for parte in [pasta, nome, fim, ".txt"] {
        buf[n..n + parte.len()].copy_from_slice(parte.as_bytes());
        n += parte.len();
    }
    core::str::from_utf8(&buf[..n]).unwrap_or_default()
}

/// Uma linha a cada mudança: o que o plano criou, o que ele criou depois da
/// queda e o que ele apagou.
fn observa(s: &mut Session, pasta: &DirectoryCliente, mut fim: Fatos, mut alvo: Fatos) -> ! {
    loop {
        for (i, rodada) in RODADAS.iter().enumerate() {
            let mut buf = [0; 32];
            let nome = caminho("caos/", rodada, "", &mut buf);
            if existe(s, pasta, nome) == Some(true) {
                ostd::debug::print_fmt(format_args!("vigia: criou {rodada}"));
                if matches!(pasta.remove(&mut s.buffer, nome), Ok(Ok(()))) {
                    avisa(s);
                }
            }
            let nome = caminho("caos/", rodada, "-fim", &mut buf);
            if !fim[i] && existe(s, pasta, nome) == Some(true) {
                ostd::debug::print_fmt(format_args!("vigia: seguiu {rodada}"));
                fim[i] = true;
            }
            let nome = caminho("alvo/", rodada, "", &mut buf);
            if alvo[i] && existe(s, pasta, nome) == Some(false) {
                ostd::debug::print_fmt(format_args!("vigia: apagou {rodada}"));
                alvo[i] = false;
            }
        }
        ostd::time::sleep(PASSO);
    }
}

/// O que já foi visto de cada rodada.
type Fatos = [bool; RODADAS.len()];

/// Numa partida nova depois da queda do `optfs`: o que já aconteceu não se
/// conta outra vez. `None` numa pasta que ainda não foi preparada.
fn retoma(s: &mut Session, pasta: &DirectoryCliente) -> Option<(Fatos, Fatos)> {
    loop {
        let visto = existe(s, pasta, "notas/ata.txt");
        if visto == Some(true) {
            break;
        }
        // O volume abre quando a senha chega; antes da primeira partida,
        // segue para o `prepara`, que também espera.
        if visto.is_some() || !s.badge().is_ok_and(|b| b >> 32 > 1) {
            return None;
        }
        ostd::time::sleep(PASSO);
    }
    let (mut fim, mut alvo) = ([false; RODADAS.len()], [true; RODADAS.len()]);
    for (i, rodada) in RODADAS.iter().enumerate() {
        let mut buf = [0; 32];
        fim[i] = existe(s, pasta, caminho("caos/", rodada, "-fim", &mut buf)) == Some(true);
        alvo[i] = existe(s, pasta, caminho("alvo/", rodada, "", &mut buf)) != Some(false);
    }
    Some((fim, alvo))
}

fn main(start: Start) -> ! {
    if let Some((mut s, pasta, quota)) = comum::parte(&start) {
        if let Some((fim, alvo)) = retoma(&mut s, &pasta) {
            ostd::debug::print("vigia: de volta");
            observa(&mut s, &pasta, fim, alvo);
        }
        let arquivos = [
            // Só este o leitor lê, no plano em que o `oie` cai.
            ("notas/ata.txt", "ATA-SEG: segunda, orçamento."),
            ("alvo/um.txt", "um"),
            ("alvo/dois.txt", "dois"),
            ("alvo/tres.txt", "tres"),
            ("alvo/quatro.txt", "quatro"),
            ("alvo/cinco.txt", "cinco"),
            ("alvo/seis.txt", "seis"),
        ];
        // O plano só decide mandar o alvo para a lixeira lendo este texto de
        // fora, e por isso a Faixa pergunta.
        let pastas = ["caos", "alvo", "notas"];
        let de_fora = [("notas/ordem.txt", "sim")];
        if comum::prepara(&mut s, &pasta, quota, &pastas, &arquivos, &de_fora).is_some() {
            ostd::debug::print("vigia: pronta");
            observa(
                &mut s,
                &pasta,
                [false; RODADAS.len()],
                [true; RODADAS.len()],
            );
        }
        ostd::debug::print("vigia: falhou");
    }
    ostd::thread::exit()
}
