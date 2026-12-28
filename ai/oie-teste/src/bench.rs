//! `oie-bench` (T-866): o lado do convidado do `cargo xtask bench-ai`. Faz
//! duas conversas contra o `oie`, com o mesmo prefixo de sistema, e imprime
//! os tempos e a memória. A primeira calcula o prefixo inteiro; a segunda o
//! reaproveita (ADR 0084, item 10).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use core::sync::atomic::{AtomicU64, Ordering};
use core::time::Duration;

use oai::anel::{self, Fim};
use oai::cliente::{InferCliente, Papel};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
/// As instruções e o catálogo, como o planejador mandará.
const SISTEMA: &str = include_str!("../bench-prompt.txt");
/// A primeira conversa é a fria; as outras cinco reaproveitam o prefixo, e o
/// `xtask` usa a mediana delas: uma amostra só variava mais que o gate de 5 %.
const PERGUNTAS: [&str; 6] = [
    "Explique com detalhes, em vários parágrafos, o que um sistema operacional faz.",
    "Conte de um até cinquenta, por extenso, um número por linha.",
    "Descreva, passo a passo, como um computador liga até mostrar a tela.",
    "Liste vinte animais brasileiros e diga onde cada um deles vive.",
    "Escreva uma história curta sobre um farol e o guarda que cuida dele.",
    "Ensine uma receita de pão caseiro, com os ingredientes e o preparo.",
];
/// Tokens gerados em cada conversa.
const LIMITE: u32 = 64;
const CONTEXTO: u32 = 4096;
/// Menor número de quadros livres já visto.
static LIVRE: AtomicU64 = AtomicU64::new(u64::MAX);

fn amostra() {
    if let Ok(m) = ostd::mem::stats() {
        LIVRE.fetch_min(m.free, Ordering::Relaxed);
    }
}

fn anel(quota: Handle, va: u64) -> Option<(Consumer, Handle, Handle)> {
    let bytes = object_bytes(anel::BYTES);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let consumer = Consumer::create(obj, va, anel::BYTES, anel::KIND, ntfy).ok()?;
    let rights = Rights::MAP | Rights::READ | Rights::WRITE;
    let envio = ostd::cap::mint(obj, rights, 0, None).ok()?;
    let sinal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    Some((consumer, envio, sinal))
}

/// Os instantes do primeiro e do último texto e o `FIM`.
fn tira(c: &mut Consumer) -> Option<(u64, u64, Fim)> {
    let mut reg = [0u8; 1024];
    let (mut primeiro, mut ultimo) = (0, 0);
    loop {
        while let Some((kind, len)) = c.pop(&mut reg).ok()? {
            match kind {
                anel::TEXTO => {
                    ultimo = ostd::time::now_ns();
                    if primeiro == 0 {
                        primeiro = ultimo;
                    }
                }
                anel::FIM => return Some((primeiro, ultimo, Fim::decodifica(&reg[..len])?)),
                _ => return None,
            }
        }
        amostra();
        c.wait().ok()?;
    }
}

fn conversa(
    s: &mut Session,
    infer: &InferCliente,
    quota: Handle,
    n: usize,
) -> Result<(), &'static str> {
    let buf = &mut s.buffer;
    let sessao = infer.abrir(buf, "planejador", CONTEXTO);
    let sessao = sessao.map_err(|_| "abrir")?.map_err(|_| "abrir recusado")?;
    let va = ANEL_VA + n as u64 * 0x10_0000;
    let (mut ring, envio, sinal) = anel(quota, va).ok_or("anel")?;
    let r = infer.anexar(buf, sessao, envio, sinal);
    let _ = (ostd::cap::delete(envio), ostd::cap::delete(sinal));
    r.map_err(|_| "anexar")?.map_err(|_| "anexar recusado")?;
    let inicio = ostd::time::now_ns();
    // A mensagem vai em pedaços, que cabem no corpo do IPC.
    let mut resto = SISTEMA;
    while !resto.is_empty() {
        let mut corte = resto.len().min(2048);
        while !resto.is_char_boundary(corte) {
            corte -= 1;
        }
        let (pedaco, sobra) = resto.split_at(corte);
        infer
            .acrescentar(buf, sessao, Papel::Sistema, sobra.is_empty(), pedaco)
            .map_err(|_| "acrescentar")?
            .map_err(|_| "acrescentar recusado")?;
        resto = sobra;
    }
    infer
        .acrescentar(buf, sessao, Papel::Usuario, true, PERGUNTAS[n])
        .map_err(|_| "acrescentar")?
        .map_err(|_| "acrescentar recusado")?;
    infer
        .gerar(buf, sessao, LIMITE, 0, 1)
        .map_err(|_| "gerar")?
        .map_err(|_| "gerar recusado")?;
    let (primeiro, ultimo, fim) = tira(&mut ring).ok_or("anel inválido")?;
    if fim.tokens < 2 {
        return Err("resposta curta demais para medir");
    }
    // Cada linha cabe nos `DEBUG_PRINT_MAX` (64) bytes.
    ostd::debug::print_fmt(format_args!(
        "oie-bench: c{n} primeiro_us={}",
        primeiro.saturating_sub(inicio) / 1000
    ));
    ostd::debug::print_fmt(format_args!(
        "oie-bench: c{n} geracao_us={} tokens={}",
        ultimo.saturating_sub(primeiro) / 1000,
        fim.tokens
    ));
    infer
        .fechar(buf, sessao)
        .map_err(|_| "fechar")?
        .map_err(|_| "fechar recusado")
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.ai.Infer@1").map_err(|_| "sem o Infer")?;
    let infer = InferCliente::new(ep);
    // O pico inclui a carga dos pesos, que acontece dentro do `abrir`.
    let amostrador = ostd::thread::Builder::new()
        .spawn(|| {
            loop {
                amostra();
                ostd::time::sleep(Duration::from_millis(20));
            }
        })
        .map_err(|_| "sem a thread de amostra")?;
    core::mem::forget(amostrador);
    for n in 0..PERGUNTAS.len() {
        conversa(s, &infer, quota, n)?;
    }
    amostra();
    let total = ostd::mem::stats().map_err(|_| "sem a memória")?.total;
    ostd::debug::print_fmt(format_args!("oie-bench: total_kib={}", total * 4));
    ostd::debug::print_fmt(format_args!(
        "oie-bench: livre_minima_kib={}",
        LIVRE.load(Ordering::Relaxed) * 4
    ));
    ostd::debug::print("oie-bench: fim");
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if let Err(e) = run(&mut s) {
        ostd::debug::print_fmt(format_args!("oie-bench: falhou: {e}"));
    }
    ostd::thread::exit()
}
