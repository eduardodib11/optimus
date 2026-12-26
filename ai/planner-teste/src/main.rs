//! `planner-teste` (T-843): chama `optimus.ai.Planner@1` como o `ai-exec`
//! chamará. As falas esperadas são as do roteiro do dublê.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use oai::anel::{self, Confianca, Fim, Forma, Motivo};
use oai::cliente::{AiError, PlannerCliente};
use oai::contexto::{self, Especie, Registro};
use oai::itens::etiqueta;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
const CTX_VA: u64 = 0x31_0000_0000;
const PAGINA: u64 = 4096;

/// Um contexto com o pedido e um texto externo, num `MemoryObject` só leitura.
fn pedido(quota: Handle, texto: &str) -> Option<(Handle, u32)> {
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, PAGINA).ok()?;
    let mut map = Mapping::new(SELF, obj, CTX_VA, PAGINA, ostd::kabi::vm::WRITE).ok()?;
    let buf = map.bytes_mut()?;
    let mut n = contexto::grava_cabeca(1, 256, buf)?;
    let registros = [
        (Especie::Texto, etiqueta::EXTERNAL, "v_1", "segredo externo"),
        (Especie::Pedido, etiqueta::USER, "", texto),
    ];
    for (especie, etiquetas, nome, texto) in registros {
        let r = Registro {
            especie,
            etiquetas,
            nome,
            texto,
            tamanho: 0,
        };
        n += contexto::grava(&r, &mut buf[n..])?;
    }
    let envio = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
    drop(map);
    Some((envio, u32::try_from(n).ok()?))
}

/// Lê o anel até o `FIM`.
fn tira(c: &mut Consumer, texto: &mut [u8]) -> Option<(usize, Fim)> {
    let mut reg = [0u8; 512];
    let mut n = 0;
    loop {
        while let Some((kind, len)) = c.pop(&mut reg).ok()? {
            match kind {
                anel::TEXTO | anel::PLANO => {
                    texto.get_mut(n..n + len)?.copy_from_slice(&reg[..len]);
                    n += len;
                }
                anel::FIM => return Some((n, Fim::decodifica(&reg[..len])?)),
                _ => return None,
            }
        }
        c.wait().ok()?;
    }
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.ai.Planner@1").map_err(|_| "sem o Planner")?;
    let planner = PlannerCliente::new(ep);
    let buf = &mut s.buffer;

    let bytes = object_bytes(anel::BYTES);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).map_err(|_| "anel")?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).map_err(|_| "anel")?;
    let mut ring =
        Consumer::create(obj, ANEL_VA, anel::BYTES, anel::KIND, ntfy).map_err(|_| "anel")?;
    let rights = Rights::MAP | Rights::READ | Rights::WRITE;
    let envio = ostd::cap::mint(obj, rights, 0, None).map_err(|_| "anel")?;
    let sinal = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).map_err(|_| "anel")?;
    planner
        .anexar(buf, envio, sinal)
        .map_err(|_| "anexar")?
        .map_err(|_| "anexar recusado")?;

    let mut texto = [0u8; 512];
    let (ctx, len) = pedido(quota, "organize as notas").ok_or("contexto")?;
    planner
        .planejar(buf, 1, ctx, len)
        .map_err(|_| "planejar")?
        .map_err(|_| "planejar recusado")?;
    let (n, fim) = tira(&mut ring, &mut texto).ok_or("anel inválido")?;
    if texto.get(..n) != Some(b"plan \"organizar\" { ui.show(\"texto\", \"notas\") }") {
        return Err("plano errado");
    }
    if (fim.motivo, fim.forma, fim.confianca) != (Motivo::Fim, Forma::Plano, Confianca::Alta) {
        return Err("fim errado");
    }

    let (ctx, len) = pedido(quota, "algo demorado").ok_or("contexto")?;
    planner
        .planejar(buf, 2, ctx, len)
        .map_err(|_| "planejar")?
        .map_err(|_| "planejar recusado")?;
    let ocupado = planner.planejar(buf, 3, ctx, len);
    if ocupado.map_err(|_| "planejar")? != Err(AiError::Busy) {
        return Err("devia estar ocupado");
    }
    planner
        .cancelar(buf, 2)
        .map_err(|_| "cancelar")?
        .map_err(|_| "cancelar recusado")?;
    let (n, fim) = tira(&mut ring, &mut texto).ok_or("anel inválido")?;
    if n != 0 || fim.motivo != Motivo::Cancelado {
        return Err("faltou o fim por cancelamento");
    }
    Ok(())
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match run(&mut s) {
        Ok(()) => ostd::debug::print("planner-teste: Planner@1 ok"),
        Err(e) => ostd::debug::print_fmt(format_args!("planner-teste: falhou: {e}")),
    }
    ostd::thread::exit()
}
