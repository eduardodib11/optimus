//! `oie-cliente` (T-827): usa `optimus.ai.Infer@1` contra o `oie` de
//! verdade, com o modelo sintético. Os pesos são sorteados, então confere o
//! protocolo, não o texto: gera, restringe por gramática, cancela e, depois
//! que o `svcmgr` mata o `oie`, faz tudo de novo. Pede também um vetor ao
//! `Embed@1` (T-828), antes e depois da queda, que tem de ser o mesmo.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use core::time::Duration;

use oai::anel::{self, Fim, Motivo};
use oai::cliente::{EmbedCliente, InferCliente, Papel};
use ostd::ipc::Buffer;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

/// Um anel por volta.
const ANEL_VA: u64 = 0x30_0000_0000;
const GRAMATICA_VA: u64 = 0x31_0000_0000;
const TEXTO_VA: u64 = 0x32_0000_0000;
const TEXTO: &[u8] = "aquele contrato do galpão".as_bytes();
/// Valores do vetor do codificador sintético.
const DIM: usize = 64;
/// Só aceita um texto longo, para haver o que cancelar.
const LONGA: &str = "root ::= \"ab\"{200}";
/// Quanto esperar a queda do `oie` e a volta dele.
const ESPERA_NS: u64 = 60_000_000_000;

/// O anel de uma volta: o consumidor.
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

/// Lê o anel até o `FIM` ou, com `parcial`, até o primeiro texto; devolve os
/// bytes de texto lidos.
fn tira(c: &mut Consumer, parcial: bool) -> Option<(usize, Option<Fim>)> {
    let mut reg = [0u8; 1024];
    let mut n = 0;
    loop {
        while let Some((kind, len)) = c.pop(&mut reg).ok()? {
            match kind {
                anel::TEXTO => n += len,
                anel::FIM => return Some((n, Some(Fim::decodifica(&reg[..len])?))),
                _ => return None,
            }
        }
        if parcial && n > 0 {
            return Some((n, None));
        }
        c.wait().ok()?;
    }
}

fn gramatica(infer: &InferCliente, buf: &mut Buffer, quota: Handle, sessao: u32) -> Option<()> {
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, 4096).ok()?;
    let mut mapa = Mapping::new(SELF, obj, GRAMATICA_VA, 4096, ostd::kabi::vm::WRITE).ok()?;
    mapa.bytes_mut()?
        .get_mut(..LONGA.len())?
        .copy_from_slice(LONGA.as_bytes());
    drop(mapa);
    let envio = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
    let len = u32::try_from(LONGA.len()).ok()?;
    let r = infer.gramatica(buf, sessao, envio, len);
    let _ = (ostd::cap::delete(envio), ostd::cap::delete(obj));
    r.ok()?.ok()
}

/// O vetor de [`TEXTO`] pelo `Embed@1`.
fn vetor(s: &mut Session, quota: Handle) -> Result<[u8; DIM], &'static str> {
    let ep = sessao::connect(s, b"optimus.ai.Embed@1").map_err(|_| "sem o Embed")?;
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, 4096).map_err(|_| "texto")?;
    let mapa = Mapping::new(SELF, obj, TEXTO_VA, 4096, ostd::kabi::vm::WRITE);
    let mut mapa = mapa.map_err(|_| "texto")?;
    let destino = mapa.bytes_mut().and_then(|b| b.get_mut(..TEXTO.len()));
    destino.ok_or("texto")?.copy_from_slice(TEXTO);
    drop(mapa);
    let envio = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).map_err(|_| "texto")?;
    let len = u32::try_from(TEXTO.len()).map_err(|_| "texto")?;
    let r = EmbedCliente::new(ep).embed(&mut s.buffer, envio, len);
    let _ = (ostd::cap::delete(envio), ostd::cap::delete(obj));
    let _ = ostd::cap::delete(ep);
    let r = r.map_err(|_| "embed")?.map_err(|_| "embed recusado")?;
    let v: [u8; DIM] = r.as_slice().try_into().map_err(|_| "tamanho do vetor")?;
    if v == [0; DIM] {
        return Err("vetor nulo");
    }
    Ok(v)
}

/// Abre uma sessão, gera, gera com gramática e cancela. Devolve a sessão.
fn volta(s: &mut Session, quota: Handle, va: u64) -> Result<(InferCliente, u32), &'static str> {
    let ep = sessao::connect(s, b"optimus.ai.Infer@1").map_err(|_| "sem o Infer")?;
    let infer = InferCliente::new(ep);
    let buf = &mut s.buffer;
    let sessao = infer.abrir(buf, "planejador", 512).map_err(|_| "abrir")?;
    let sessao = sessao.map_err(|_| "abrir recusado")?;
    let (mut ring, envio, sinal) = anel(quota, va).ok_or("anel")?;
    let r = infer.anexar(buf, sessao, envio, sinal);
    let _ = (ostd::cap::delete(envio), ostd::cap::delete(sinal));
    r.map_err(|_| "anexar")?.map_err(|_| "anexar recusado")?;
    let fala = |buf: &mut Buffer, papel, texto| {
        infer
            .acrescentar(buf, sessao, papel, true, texto)
            .map_err(|_| "acrescentar")?
            .map_err(|_| "acrescentar recusado")
    };
    let gera = |buf: &mut Buffer, limite| {
        infer
            .gerar(buf, sessao, limite, 0, 1)
            .map_err(|_| "gerar")?
            .map_err(|_| "gerar recusado")
    };
    fala(buf, Papel::Sistema, "Seja breve.")?;
    fala(buf, Papel::Usuario, "quanta memória livre há?")?;
    gera(buf, 8)?;
    let (_, fim) = tira(&mut ring, false).ok_or("anel inválido")?;
    let fim = fim.ok_or("sem fim")?;
    if fim.tokens > 8 || !matches!(fim.motivo, Motivo::Fim | Motivo::Limite) {
        return Err("fim errado");
    }
    gramatica(&infer, buf, quota, sessao).ok_or("gramática recusada")?;
    fala(buf, Papel::Usuario, "conte")?;
    gera(buf, 300)?;
    let (_, fim) = tira(&mut ring, true).ok_or("anel inválido")?;
    if fim.is_some() {
        return Err("a geração acabou cedo");
    }
    infer
        .cancelar(buf, sessao)
        .map_err(|_| "cancelar")?
        .map_err(|_| "cancelar recusado")?;
    let (_, fim) = tira(&mut ring, false).ok_or("anel inválido")?;
    if fim.map(|f| f.motivo) != Some(Motivo::Cancelado) {
        return Err("faltou o fim por cancelamento");
    }
    Ok((infer, sessao))
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let (infer, sessao) = volta(s, quota, ANEL_VA)?;
    ostd::debug::print("oie-cliente: volta 1 ok");
    let antes = vetor(s, quota)?;
    ostd::debug::print("oie-cliente: Embed@1 ok");
    let ate = ostd::time::now_ns().saturating_add(ESPERA_NS);
    // O `oie` que volta não conhece a sessão; o morto não responde.
    while matches!(infer.cancelar(&mut s.buffer, sessao), Ok(Ok(()))) {
        if ostd::time::now_ns() > ate {
            return Err("o oie não caiu");
        }
        ostd::time::sleep(Duration::from_millis(50));
    }
    ostd::debug::print("oie-cliente: queda vista");
    let mut va = ANEL_VA;
    loop {
        va += 0x10_0000;
        match volta(s, quota, va) {
            Ok(_) => break,
            Err(e) if ostd::time::now_ns() > ate => return Err(e),
            Err(_) => ostd::time::sleep(Duration::from_millis(100)),
        }
    }
    if vetor(s, quota)? != antes {
        return Err("o vetor mudou");
    }
    ostd::debug::print("oie-cliente: volta 2 ok");
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if let Err(e) = run(&mut s) {
        ostd::debug::print_fmt(format_args!("oie-cliente: falhou: {e}"));
    }
    ostd::thread::exit()
}
