//! O `optfs` de mentira do cenário do `ai-exec` (T-841). Cada arquivo criado sai
//! na serial, para o `xtask` contar quantas vezes cada passo aconteceu. Dois
//! nomes provocam uma queda depois de o passo acontecer e antes da resposta:
//! `cai.txt`, a deste serviço; `morre.txt`, a do `ai-exec`, morto pelo `svcmgr`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

#[path = "../../../services/polcli/src/policy_cliente.rs"]
mod policy_cliente;

use oidl_rt::{Reader, Writer};
use ostd::ipc;
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;

use policy_cliente::RedeemCliente;

ostd::entry!(main);

/// Resposta com o erro do contrato no corpo (ADR 0033).
const ERRO: u64 = 1 << 62;
/// `FilesError`: `NotFound` e `Denied`.
const NAO_ACHOU: u8 = 1;
const NEGADO: u8 = 5;
/// Quanto esperar o `policyd`.
const RESGATE: u64 = 10_000_000_000;
/// `Origin.User`.
const USER: u8 = 1;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// `create(labels, path, text)`.
fn criar(corpo: &[u8]) -> oidl_rt::Result<&str> {
    let mut r = Reader::new(corpo, 20)?;
    r.u8()?;
    let caminho = r.string(1024)?;
    r.string(2048)?;
    r.finish()?;
    Ok(caminho)
}

/// `read(path, offset)`.
fn ler(corpo: &[u8]) -> oidl_rt::Result<&str> {
    let mut r = Reader::new(corpo, 16)?;
    let caminho = r.string(1024)?;
    r.u64()?;
    r.finish()?;
    Ok(caminho)
}

/// Um `FilesText` inteiro, do usuário.
fn texto(t: &str, saida: &mut [u8]) -> oidl_rt::Result<usize> {
    let mut w = Writer::new(saida, 24)?;
    w.string(t, 3072)?;
    w.u64(0)?;
    w.u8(USER)?;
    Ok(w.finish())
}

/// `trash(auth, path)`, se o `policyd` confirma o que `caller` mandou (o modelo é
/// o `services/polcli/src/ferramenta.rs`).
fn joga_fora<'c>(s: &mut Session, caller: u64, corpo: &'c [u8]) -> Option<&'c str> {
    let mut r = Reader::new(corpo, 16).ok()?;
    let (auth, caminho) = (r.u64().ok()?, r.string(1024).ok()?);
    r.finish().ok()?;
    let args = policyd::args_hash(corpo)?;
    let prazo = ostd::time::now_ns().saturating_add(RESGATE);
    let policy = s.connect_svc_until(hash(b"optimus.policy.Redeem@1"), 0, prazo);
    let ep = policy.ok()?.ok()?;
    let r = RedeemCliente { ep, prazo }.redeem(&mut s.buffer, auth, "files.trash", &args, caller);
    let _ = ostd::cap::delete(ep);
    (r == Ok(Ok(()))).then_some(caminho)
}

/// Responde um pedido: o rótulo e os bytes do corpo.
fn responde(
    s: &mut Session,
    (rotulo, caller): (u64, u64),
    corpo: &[u8],
    saida: &mut [u8],
) -> (u64, usize) {
    let rotulo_de = |nome| catalogo::ferramenta(nome).map(|f| f.rotulo);
    // `Files.snapshot` (ordinal 10), que não é ferramenta: aqui não há o que
    // guardar.
    if rotulo_de("files.list").is_some_and(|r| rotulo == r & !0xFFFF | 0x000a) {
        saida[..8].copy_from_slice(&1u64.to_le_bytes());
        return (0, 8);
    }
    // `Files.undo` (ordinal 11): o `xtask` confere qual snapshot voltou.
    if rotulo_de("files.list").is_some_and(|r| rotulo == r & !0xFFFF | 0x000b) {
        let id = corpo.first_chunk().map_or(0, |b| u64::from_le_bytes(*b));
        ostd::debug::print_fmt(format_args!("arquivos: desfez {id}"));
        saida[..8].copy_from_slice(&2u64.to_le_bytes());
        return (0, 8);
    }
    let erro = |e: u8, saida: &mut [u8]| {
        saida[..8].copy_from_slice(&u64::from(e).to_le_bytes());
        (ERRO, 8)
    };
    if Some(rotulo) == rotulo_de("files.create") {
        let Ok(caminho) = criar(corpo) else {
            ostd::debug::print("arquivos: falhou: corpo de files.create");
            return erro(NEGADO, saida);
        };
        ostd::debug::print_fmt(format_args!("arquivos: criou {caminho}"));
        match caminho {
            "cai.txt" => ostd::thread::exit(),
            "morre.txt" => {
                let ate = ostd::time::now_ns().saturating_add(sessao::WAIT_NS);
                let _ = s.connect_svc_until(hash(b"optimus.test.Escrita@1"), 0, ate);
                // O `svcmgr` mata o `ai-exec` agora, com a chamada em curso.
                ostd::time::sleep(ostd::time::Duration::from_secs(3));
            }
            _ => {}
        }
        return (0, 0);
    }
    if Some(rotulo) == rotulo_de("files.read") {
        let n = match ler(corpo) {
            Ok("notas/a.txt") => texto("um", saida),
            _ => return erro(NAO_ACHOU, saida),
        };
        return n.map_or((ERRO, 0), |n| (0, n));
    }
    if Some(rotulo) == rotulo_de("files.trash")
        && let Some(caminho) = joga_fora(s, caller, corpo)
    {
        ostd::debug::print_fmt(format_args!("arquivos: jogou fora {caminho}"));
        return (0, 0);
    }
    ostd::debug::print_fmt(format_args!("arquivos: falhou: chamada {rotulo:#x}"));
    erro(NEGADO, saida)
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s.boot.provided(hash(b"optimus.fs.Files@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply)) = (ep.map(Handle::from_raw), reply) else {
        ostd::debug::print("arquivos: falhou: sem endpoint");
        ostd::thread::exit()
    };
    let (mut corpo, mut saida) = ([0u8; 4032], [0u8; 4032]);
    loop {
        match ipc::recv_corpo(ep, reply, &mut s.buffer, &mut corpo, 0) {
            Ok(rec) => {
                let (rotulo, n) = responde(
                    &mut s,
                    (rec.rotulo, rec.badge),
                    &corpo[..rec.corpo],
                    &mut saida,
                );
                let _ = ipc::responde_corpo(reply, &mut s.buffer, rotulo, &saida[..n], 0);
            }
            Err(Error::PeerClosed) => {}
            Err(_) => ostd::thread::exit(),
        }
    }
}
