//! Dublê do `ai-exec`: cada pedido vira um texto no anel, com o número, o
//! caminho e o começo do plano, seguido de um `FIM`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::format;

use oai::anel::{self, Fim, Motivo};
use oai::servidor::{AiError, Contexto, Entrada, Exec, Rota, despacha_exec};
use ostd::ipc;
use ostd::kabi::{Handle, MSG_MAX_CAPS, ObjectType};
use ostd::ring::Producer;
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

#[derive(Default)]
struct Servico {
    anel: Option<(Producer, [Handle; 2])>,
    ficou: bool,
}

impl Servico {
    fn anota(&mut self, texto: &str) -> Result<(), AiError> {
        let (p, _) = self.anel.as_mut().ok_or(AiError::NoSession)?;
        p.push(anel::TEXTO, texto.as_bytes())
            .and_then(|()| p.push(anel::FIM, &Fim::texto(Motivo::Fim, 1).codifica()))
            .map_err(|_| AiError::Busy)
    }
}

impl Exec for Servico {
    fn anexar(&mut self, _ctx: &Contexto, obj: u64, sinal: u64) -> Result<(), AiError> {
        let h = |c: u64| u32::try_from(c).map(Handle::from_raw);
        let caps = [
            h(obj).map_err(|_| AiError::BadRequest)?,
            h(sinal).map_err(|_| AiError::BadRequest)?,
        ];
        if let Some((p, velhas)) = self.anel.take() {
            drop(p);
            for c in velhas {
                let _ = ostd::cap::delete(c);
            }
        }
        let p = Producer::open(caps[0], ANEL_VA, anel::BYTES, caps[1], anel::SINAL)
            .map_err(|_| AiError::BadRequest)?;
        self.anel = Some((p, caps));
        self.ficou = true;
        Ok(())
    }

    fn pedir(
        &mut self,
        _ctx: &Contexto,
        numero: u32,
        rota: Rota,
        texto: &str,
    ) -> Result<(), AiError> {
        let rota = match rota {
            Rota::Conversa => "conversa",
            Rota::Planejar => "planejar",
            _ => "?",
        };
        self.anota(&format!("pedir {numero} {rota} {}", texto.len()))
    }

    fn executar(
        &mut self,
        _ctx: &Contexto,
        numero: u32,
        _texto: &str,
        plano: &str,
    ) -> Result<(), AiError> {
        let titulo = plano.lines().next().unwrap_or("");
        self.anota(&format!("executar {numero} {titulo}"))
    }

    fn desfazer(&mut self, _ctx: &Contexto, numero: u32, texto: &str) -> Result<(), AiError> {
        self.anota(&format!("desfazer {numero} {}", texto.len()))
    }

    fn formulario(
        &mut self,
        _ctx: &Contexto,
        numero: u32,
        id: &str,
        _valores: u64,
        len: u32,
    ) -> Result<(), AiError> {
        self.anota(&format!("formulario {numero} {id} {len}"))
    }

    fn cancelar(&mut self, _ctx: &Contexto, numero: u32) -> Result<(), AiError> {
        self.anota(&format!("cancelar {numero}"))
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s.boot.provided(hash(b"optimus.ai.Exec@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply), Ok(())) = (ep.map(Handle::from_raw), reply, s.ready()) else {
        ostd::debug::print("exec-teste: sem endpoint");
        ostd::thread::exit()
    };
    let mut servico = Servico::default();
    let mut corpo = [0u8; 4032];
    while let Ok(rec) = ipc::recv_corpo(ep, reply, &mut s.buffer, &mut corpo, 0) {
        let mut caps = [0u64; MSG_MAX_CAPS];
        let n = rec.caps.min(MSG_MAX_CAPS);
        for (d, c) in caps.iter_mut().zip(s.buffer.get().caps).take(n) {
            *d = u64::from(c);
        }
        servico.ficou = false;
        let entrada = Entrada {
            rotulo: rec.rotulo,
            badge: rec.badge,
            corpo: &corpo[..rec.corpo],
            caps: &caps[..n],
        };
        let mut saida = [0u8; 64];
        if let Some(r) = despacha_exec(&mut servico, 2, &entrada, &mut saida, &mut []) {
            let _ = ipc::responde_corpo(reply, &mut s.buffer, r.rotulo, &saida[..r.corpo], 0);
        }
        let usadas = if servico.ficou { 2 } else { 0 };
        let sobra = caps.iter().take(n).skip(usadas);
        for c in sobra.filter_map(|&c| u32::try_from(c).ok()) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
    }
    ostd::thread::exit()
}
