//! `oie-teste` (T-829): usa `optimus.ai.Infer@1` como o planejador usará,
//! sem saber quem serve. As falas esperadas são as do roteiro do dublê.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use oai::anel::{self, Fim, Motivo};
use oai::cliente::{AiError, InferCliente, Papel};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
const FORJADO_VA: u64 = 0x31_0000_0000;

/// Cria o anel e devolve o consumidor com as capabilities do produtor.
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

/// Lê o anel, esperando o produtor, até o `FIM` (ou, com `parcial`, até o
/// primeiro pedaço de texto).
fn tira(c: &mut Consumer, texto: &mut [u8], parcial: bool) -> Option<(usize, Option<Fim>)> {
    let mut reg = [0u8; 512];
    let mut n = 0;
    loop {
        while let Some((kind, len)) = c.pop(&mut reg).ok()? {
            match kind {
                anel::TEXTO => {
                    texto.get_mut(n..n + len)?.copy_from_slice(&reg[..len]);
                    n += len;
                }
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

/// Um anel com `tail` impossível, como o de um cliente hostil.
fn forjado(quota: Handle) -> Option<(Handle, Handle)> {
    let bytes = object_bytes(anel::BYTES);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    drop(Consumer::create(obj, FORJADO_VA, anel::BYTES, anel::KIND, ntfy).ok()?);
    let mut map = Mapping::new(SELF, obj, FORJADO_VA, bytes, ostd::kabi::vm::WRITE).ok()?;
    // `tail` mora no byte 64 do cabeçalho (ADR 0036).
    map.bytes_mut()?
        .get_mut(64..72)?
        .copy_from_slice(&(1u64 << 40).to_le_bytes());
    let rights = Rights::MAP | Rights::READ | Rights::WRITE;
    let envio = ostd::cap::mint(obj, rights, 0, None).ok()?;
    let sinal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
    Some((envio, sinal))
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.ai.Infer@1").map_err(|_| "sem o Infer")?;
    let infer = InferCliente::new(ep);
    let buf = &mut s.buffer;
    let (mut ring, envio, sinal) = anel(quota).ok_or("anel")?;
    let mut texto = [0u8; 512];

    let ausente = infer.abrir(buf, "ausente", 64).map_err(|_| "abrir")?;
    if ausente != Err(AiError::Unavailable) {
        return Err("modelo ausente devia dar Unavailable");
    }
    let sessao = infer.abrir(buf, "granite", 512);
    let sessao = sessao.map_err(|_| "abrir")?.map_err(|_| "abrir")?;
    let (ruim, ruim_sinal) = forjado(quota).ok_or("anel forjado")?;
    let recusa = infer.anexar(buf, sessao, ruim, ruim_sinal);
    if recusa.map_err(|_| "anexar")? != Err(AiError::BadRequest) {
        return Err("anel forjado aceito");
    }
    infer
        .anexar(buf, sessao, envio, sinal)
        .map_err(|_| "anexar")?
        .map_err(|_| "anexar recusado")?;

    let pergunta = |buf: &mut _, msg| {
        infer
            .acrescentar(buf, sessao, Papel::Usuario, true, msg)
            .map_err(|_| "acrescentar")?
            .map_err(|_| "acrescentar recusado")?;
        infer
            .gerar(buf, sessao, 32, 0, 1)
            .map_err(|_| "gerar")?
            .map_err(|_| "gerar recusado")
    };
    pergunta(buf, "quanta memória livre há?")?;
    let (n, fim) = tira(&mut ring, &mut texto, false).ok_or("anel inválido")?;
    if texto.get(..n) != Some("Há 12 MiB livres.".as_bytes())
        || fim != Some(Fim::texto(Motivo::Fim, 3))
    {
        return Err("resposta errada");
    }

    pergunta(buf, "algo demorado")?;
    let (_, fim) = tira(&mut ring, &mut texto, true).ok_or("anel inválido")?;
    let ocupado = infer.gerar(buf, sessao, 32, 0, 1).map_err(|_| "gerar")?;
    if fim.is_some() || ocupado != Err(AiError::Busy) {
        return Err("a geração devia estar aberta");
    }
    infer
        .cancelar(buf, sessao)
        .map_err(|_| "cancelar")?
        .map_err(|_| "cancelar recusado")?;
    let (_, fim) = tira(&mut ring, &mut texto, false).ok_or("anel inválido")?;
    if fim != Some(Fim::texto(Motivo::Cancelado, 1)) {
        return Err("faltou o fim por cancelamento");
    }

    infer
        .fechar(buf, sessao)
        .map_err(|_| "fechar")?
        .map_err(|_| "fechar recusado")?;
    if infer.cancelar(buf, sessao).map_err(|_| "cancelar")? != Err(AiError::NoSession) {
        return Err("a sessão fechada continua");
    }
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match run(&mut s) {
        Ok(()) => ostd::debug::print("oie-teste: Infer@1 ok"),
        Err(e) => ostd::debug::print_fmt(format_args!("oie-teste: falhou: {e}")),
    }
    ostd::thread::exit()
}
