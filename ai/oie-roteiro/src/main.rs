//! O serviço `oie-roteiro`: [`oie_roteiro::Oie`] atrás de
//! `optimus.ai.Infer@1`, com o roteiro de `roteiro.txt`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use oai::anel;
use oai::servidor::{AiError, Contexto, Entrada, Infer, Papel, despacha_infer};
use oie_roteiro::{Oie, Saida};
use ostd::ipc;
use ostd::kabi::{Handle, MSG_MAX_CAPS, ObjectType};
use ostd::ring::Producer;
use ostd::rt::Start;
use ostd::svc::Session;

ostd::entry!(main);

const ROTEIRO: &str = include_str!("../roteiro.txt");
/// Onde mapear os anéis, um por sessão.
const ANEL_VA: u64 = 0x30_0000_0000;
const PASSO_VA: u64 = 0x10_0000;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O anel de uma sessão e as capabilities que ele usa.
struct Anel {
    producer: Producer,
    caps: [Handle; 2],
}

impl Saida for Anel {
    fn grava(&mut self, kind: u16, carga: &[u8]) -> bool {
        self.producer.push(kind, carga).is_ok()
    }

    fn cabe(&mut self, len: usize) -> bool {
        self.producer.fits(len)
    }
}

impl Drop for Anel {
    fn drop(&mut self) {
        for c in self.caps {
            let _ = ostd::cap::delete(c);
        }
    }
}

struct Servico {
    oie: Oie<'static, Anel>,
    /// O pedido em curso ficou com as capabilities recebidas.
    ficou: bool,
}

fn handle(c: u64) -> Result<Handle, AiError> {
    u32::try_from(c)
        .map(Handle::from_raw)
        .map_err(|_| AiError::BadRequest)
}

impl Infer for Servico {
    fn abrir(&mut self, ctx: &Contexto, modelo: &str, contexto: u32) -> Result<u32, AiError> {
        self.oie.abrir(ctx.badge, modelo, contexto)
    }

    fn anexar(&mut self, ctx: &Contexto, sessao: u32, obj: u64, sinal: u64) -> Result<(), AiError> {
        let vaga = self.oie.vaga(ctx.badge, sessao)?;
        let caps = [handle(obj)?, handle(sinal)?];
        // O anel velho sai antes: o novo vai no mesmo endereço.
        drop(self.oie.desanexar(ctx.badge, sessao)?);
        let va = ANEL_VA + vaga as u64 * PASSO_VA;
        let producer = Producer::open(caps[0], va, anel::BYTES, caps[1], anel::SINAL)
            .map_err(|_| AiError::BadRequest)?;
        self.ficou = true;
        self.oie.anexar(ctx.badge, sessao, Anel { producer, caps })
    }

    fn acrescentar(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        self.oie.acrescentar(ctx.badge, sessao, papel, fim, texto)
    }

    fn gramatica(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        _texto: u64,
        len: u32,
    ) -> Result<(), AiError> {
        // O dublê não lê a gramática: a capability é solta na volta.
        self.oie.gramatica(ctx.badge, sessao, len)
    }

    fn gerar(
        &mut self,
        ctx: &Contexto,
        sessao: u32,
        limite: u32,
        _temperatura: u16,
        _semente: u64,
    ) -> Result<(), AiError> {
        self.oie.gerar(ctx.badge, sessao, limite)
    }

    fn cancelar(&mut self, ctx: &Contexto, sessao: u32) -> Result<(), AiError> {
        self.oie.cancelar(ctx.badge, sessao)
    }

    fn fechar(&mut self, ctx: &Contexto, sessao: u32) -> Result<(), AiError> {
        self.oie.fechar(ctx.badge, sessao).map(drop)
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
    let ep = s.boot.provided(hash(b"optimus.ai.Infer@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply), Ok(())) = (ep.map(Handle::from_raw), reply, s.ready()) else {
        ostd::debug::print("oie-roteiro: sem endpoint");
        ostd::thread::exit()
    };
    let mut servico = Servico {
        oie: Oie::new(ROTEIRO),
        ficou: false,
    };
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
        if let Some(r) = despacha_infer(&mut servico, 0, &entrada, &mut saida, &mut []) {
            let _ = ipc::responde_corpo(reply, &mut s.buffer, r.rotulo, &saida[..r.corpo], 0);
        }
        // O anel fica com as duas primeiras; o resto não se acumula.
        let usadas = if servico.ficou { 2 } else { 0 };
        let sobra = caps.iter().take(n).skip(usadas);
        for c in sobra.filter_map(|&c| u32::try_from(c).ok()) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
    }
    ostd::thread::exit()
}
