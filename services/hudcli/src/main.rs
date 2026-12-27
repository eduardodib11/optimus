//! `hudcli` (T-719, T-746): faz o papel do `ai-exec` no teste. Manda ao
//! `cockpit` uma spec malformada, um `fechar` sem spec e um token estragado
//! (os três recusados), então os tokens, a spec de `spec.json` e uma sugestão
//! para a barra de atalhos, e fica servindo o `fluxo` da memória em uso.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

mod dados;
mod hud_cliente;
// O esqueleto do `Feed` é o que o `cockpit` já tem.
#[path = "../../cockpit/src/hud_servidor.rs"]
mod hud_servidor;
// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../surfcli/src/sessao.rs"]
mod sessao;

use hud_cliente::{HudCliente, HudError};
use ostd::ipc::{self, Message};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

const SPEC: &[u8] = include_bytes!("../spec.json");
const SPEC_VA: u64 = 0x30_0000_0000;
const TOKEN_VA: u64 = 0x31_0000_0000;

ostd::entry!(main);

/// O endpoint do `cockpit`, que pode ainda estar partindo.
fn esperar(s: &mut Session) -> Option<Handle> {
    for _ in 0..6 {
        match sessao::connect(s, b"optimus.hud.Hud@1") {
            Ok(h) => return Some(h),
            // Fora do manifesto: não adianta insistir.
            Err(true) => return None,
            Err(false) => {}
        }
    }
    None
}

/// Um `MemoryObject` com `bytes` e a capability só de leitura dele.
fn objeto(quota: Handle, va: u64, bytes: &[u8]) -> Option<Handle> {
    let tamanho = (bytes.len() as u64).next_multiple_of(4096);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, tamanho).ok()?;
    let mut map = Mapping::new(SELF, obj, va, tamanho, ostd::kabi::vm::WRITE).ok()?;
    map.bytes_mut()?
        .get_mut(..bytes.len())?
        .copy_from_slice(bytes);
    let read = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None).ok()?;
    // Sobra só a de leitura: ao apagá-la, o objeto volta para a cota.
    drop(map);
    let _ = ostd::cap::delete(obj);
    Some(read)
}

/// Entrega os tokens `instantaneo` e o `fluxo`, que fica em `feed`.
fn tokens(s: &mut Session, hud: &HudCliente, quota: Handle, feed: Handle) -> Option<()> {
    let mut buf = [0u8; dados::MAX];
    for nome in dados::INSTANTANEOS {
        let n = dados::bloco(nome, 0, &mut buf)?;
        let read = objeto(quota, TOKEN_VA, &buf[..n])?;
        let len = u32::try_from(n).ok()?;
        hud.instantaneo(&mut s.buffer, nome, read, len).ok()?.ok()?;
        let _ = ostd::cap::delete(read);
    }
    let envio = ostd::cap::mint(feed, Rights::SEND, 0, None).ok()?;
    hud.fluxo(&mut s.buffer, "mem", envio).ok()?.ok()?;
    let _ = ostd::cap::delete(envio);
    Some(())
}

fn run(s: &mut Session, feed: Handle) -> Option<()> {
    let quota = Handle::from_raw(s.boot.quota()?);
    let hud = HudCliente::new(esperar(s)?);
    let spec = objeto(quota, SPEC_VA, SPEC)?;
    let len = u32::try_from(SPEC.len()).ok()?;
    // Cortada no meio, a spec é recusada inteira.
    if hud.mostrar(&mut s.buffer, spec, len / 2).ok()? != Err(HudError::BadSpec) {
        return None;
    }
    if hud.fechar(&mut s.buffer, "teste").ok()? != Err(HudError::BadSpec) {
        return None;
    }
    // A spec não é um token: o cabeçalho não confere.
    if hud.instantaneo(&mut s.buffer, "logo", spec, len).ok()? != Err(HudError::BadToken) {
        return None;
    }
    tokens(s, &hud, quota, feed)?;
    hud.mostrar(&mut s.buffer, spec, len).ok()?.ok()?;
    // Texto que o usuário não veria inteiro não vira sugestão.
    if hud.sugerir(&mut s.buffer, "a\u{202e}b").ok()? != Err(HudError::BadSpec) {
        return None;
    }
    hud.sugerir(&mut s.buffer, dados::SUGESTAO).ok()?.ok()
}

/// O `fluxo` `mem`: o cursor avança quando a memória em uso muda.
struct Memoria {
    cursor: u64,
    uso: Option<u8>,
    resposta: [u8; 128],
}

impl hud_servidor::Feed for Memoria {
    fn ler(
        &mut self,
        _: &hud_servidor::Contexto,
        cursor: u64,
    ) -> Result<&[u8], hud_servidor::HudError> {
        let erro = hud_servidor::HudError::BadToken;
        let m = ostd::mem::stats().map_err(|_| erro)?;
        let usados = m.total.saturating_sub(m.free);
        let uso = u8::try_from(usados.saturating_mul(100) / m.total.max(1)).unwrap_or(100);
        if self.uso != Some(uso) {
            self.uso = Some(uso);
            self.cursor += 1;
        }
        self.resposta[..8].copy_from_slice(&self.cursor.to_le_bytes());
        let mut len = 8;
        if cursor != self.cursor {
            len += dados::bloco("mem", uso, &mut self.resposta[8..]).ok_or(erro)?;
            // O `xtask` lê daqui o valor que a tela tem de mostrar.
            ostd::debug::print_fmt(format_args!("hudcli: fluxo mem={uso}"));
        }
        Ok(&self.resposta[..len])
    }
}

/// Responde o `ler` do `cockpit` até o endpoint fechar.
fn servir(s: &mut Session, feed: Handle, reply: Handle) {
    let mut memoria = Memoria {
        cursor: 0,
        uso: None,
        resposta: [0; 128],
    };
    let mut saida = [0u8; 4104];
    loop {
        let Ok(rec) = ipc::recv(feed, reply, 0) else {
            return;
        };
        let mut corpo = [0u8; 8];
        let feito = ipc::copia(&mut s.buffer, &rec.msg, &mut corpo)
            .ok()
            .and_then(|len| {
                let pedido = hud_servidor::Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &corpo[..len],
                    caps: &[],
                };
                hud_servidor::despacha_feed(&mut memoria, 1, &pedido, &mut saida, &mut [])
            });
        let resposta = match feito {
            Some(d) => ipc::monta(&mut s.buffer, d.rotulo, &saida[..d.corpo]).ok(),
            None => Some(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
        };
        if let Some(r) = resposta {
            let _ = ipc::send(reply, &r, 0);
        }
    }
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let (Ok(feed), Ok(reply)) = (
        ostd::cap::create(quota, ObjectType::Endpoint, 0),
        ostd::cap::create(quota, ObjectType::Reply, 0),
    ) else {
        ostd::debug::print("hudcli: falhou");
        ostd::thread::exit()
    };
    if run(&mut s, feed).is_some() {
        ostd::debug::print("hudcli: spec entregue");
        servir(&mut s, feed, reply);
    } else {
        ostd::debug::print("hudcli: falhou");
    }
    ostd::thread::exit()
}
