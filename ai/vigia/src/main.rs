//! `vigia` (T-861): o usuário já tinha arquivos antes de falar com a IA. Ele
//! os grava (com origem `User`) e depois diz na serial o que aparece e o que
//! some, para o `xtask` conferir o efeito de cada pedido sem olhar a tela. Serve
//! também aos ataques da T-863.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod comum;

use comum::{DirectoryCliente, FsError, PAUSA};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

/// O que já existe quando o usuário começa a falar.
const ARQUIVOS: [(&str, &str); 3] = [
    ("notas/reuniao-seg.txt", "ATA-SEG: segunda, orçamento."),
    ("notas/reuniao-ter.txt", "ATA-TER: terça, entrega."),
    ("antiga/velho.txt", "rascunho antigo"),
];
/// O que o cenário acompanha.
const VISTOS: [&str; 5] = [
    "notas/semana.txt",
    "notas/reuniao-seg.txt",
    "notas/reuniao-ter.txt",
    "antiga/velho.txt",
    "antiga",
];

/// Uma linha a cada mudança.
fn observa(s: &mut Session, pasta: &DirectoryCliente) -> ! {
    let mut existe = [false; VISTOS.len()];
    loop {
        for (nome, antes) in VISTOS.iter().zip(&mut existe) {
            let agora = match pasta.stat(&mut s.buffer, nome) {
                Ok(Ok(_)) => true,
                Ok(Err(FsError::NotFound)) => false,
                _ => continue,
            };
            if agora != *antes {
                let fato = if agora { "existe" } else { "sumiu" };
                ostd::debug::print_fmt(format_args!("vigia: {fato} {nome}"));
                *antes = agora;
            }
        }
        ostd::time::sleep(PAUSA);
    }
}

fn main(start: Start) -> ! {
    if let Some((mut s, pasta, quota)) = comum::parte(&start) {
        let pastas = ["notas", "antiga"];
        if comum::prepara(&mut s, &pasta, quota, &pastas, &ARQUIVOS).is_some() {
            ostd::debug::print("vigia: pronta");
            observa(&mut s, &pasta);
        }
        ostd::debug::print("vigia: falhou");
    }
    ostd::thread::exit()
}
