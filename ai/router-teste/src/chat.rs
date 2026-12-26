//! Usa o `Chat@1` como o `cockpit`, confere no anel o que chegou ao dublê do
//! `ai-exec` e mede a volta de `perguntar`. Com outro nome no manifesto, o
//! `ai-router` tem de negar.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use oai::anel;
use oai::cliente::{AiError, ChatCliente};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
/// Voltas medidas; o aceite é menos de 20 ms cada (ADR 0081, item 4).
const VOLTAS: usize = 30;

fn anel(quota: Handle) -> Option<(Consumer, Handle, Handle)> {
    let bytes = object_bytes(anel::BYTES);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let consumer = Consumer::create(obj, ANEL_VA, anel::BYTES, anel::KIND, ntfy).ok()?;
    let rights = Rights::MAP | Rights::READ | Rights::WRITE;
    let envio = ostd::cap::mint(obj, rights, 0, None).ok()?;
    let sinal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    Some((consumer, envio, sinal))
}

/// O texto de um registro até o `FIM`; é `prefixo…`?
fn chegou(c: &mut Consumer, prefixo: &str) -> Result<(), &'static str> {
    let mut reg = [0u8; 512];
    let mut certo = false;
    loop {
        while let Some((kind, len)) = c.pop(&mut reg).map_err(|_| "anel")? {
            match kind {
                anel::TEXTO => certo = reg[..len].starts_with(prefixo.as_bytes()),
                anel::FIM if certo => return Ok(()),
                _ => return Err("o ai-exec recebeu outra coisa"),
            }
        }
        c.wait().map_err(|_| "anel")?;
    }
}

fn run(s: &mut Session) -> Result<bool, &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.ai.Chat@1").map_err(|_| "sem o Chat")?;
    let chat = ChatCliente::new(ep);
    let buf = &mut s.buffer;
    let (mut ring, envio, sinal) = anel(quota).ok_or("anel")?;
    let ate = ostd::time::now_ns().saturating_add(sessao::WAIT_NS);
    loop {
        match chat.anexar(buf, envio, sinal).map_err(|_| "anexar")? {
            Ok(()) => break,
            Err(AiError::Denied) => return Ok(false),
            // O `ai-exec` ainda não subiu.
            Err(AiError::Unavailable) if ostd::time::now_ns() < ate => sessao::pause(),
            Err(_) => return Err("anexar recusado"),
        }
    }
    let mut pergunta = |texto: &str, prefixo: &str| {
        let n = chat
            .perguntar(buf, texto)
            .map_err(|_| "perguntar")?
            .map_err(|_| "perguntar recusado")?;
        chegou(&mut ring, prefixo).map(|()| n)
    };
    let primeiro = pergunta(
        "Quanta memória está livre?",
        "executar 1 plan \"uso da memória\"",
    )?;
    pergunta("me conte uma piada", "pedir 2 conversa")?;
    pergunta("organize meus arquivos por data", "pedir 3 planejar")?;
    if primeiro != 1 {
        return Err("o número devia ser 1");
    }
    let mut pior = 0;
    for i in 0..VOLTAS {
        let (texto, prefixo) = match i % 2 {
            0 => ("how much memory is free?", "executar "),
            _ => ("resuma o relatório de vendas e diga o prazo", "pedir "),
        };
        let antes = ostd::time::now_ns();
        pergunta(texto, prefixo)?;
        pior = pior.max(ostd::time::now_ns().saturating_sub(antes));
    }
    ostd::debug::print_fmt(format_args!("chat-teste: pior volta {} us", pior / 1000));
    chat.cancelar(buf, primeiro)
        .map_err(|_| "cancelar")?
        .map_err(|_| "cancelar recusado")?;
    chegou(&mut ring, "cancelar 1")?;
    Ok(true)
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match run(&mut s) {
        Ok(true) => ostd::debug::print("chat-teste: Chat@1 ok"),
        Ok(false) => ostd::debug::print("chat-teste: negado"),
        Err(e) => ostd::debug::print_fmt(format_args!("chat-teste: falhou: {e}")),
    }
    ostd::thread::exit()
}
