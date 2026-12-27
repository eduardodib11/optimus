//! `embed-teste` (T-849): um `optimus.ai.Embed@1` de mentira para o cenário de
//! memória. O vetor sai do assunto do texto: os do galpão alugado apontam para
//! o mesmo lado, sem precisar de palavra em comum.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use oai::servidor::{AiError, Contexto, Embed, Entrada, despacha_embed};
use ostd::ipc;
use ostd::kabi::{Handle, MSG_MAX_CAPS, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

const TEXTO_VA: u64 = 0x31_0000_0000;
const DIM: usize = 384;
/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn tem(texto: &[u8], palavra: &str) -> bool {
    texto
        .windows(palavra.len())
        .any(|w| w == palavra.as_bytes())
}

struct Falso {
    vetor: [u8; DIM],
}

impl Embed for Falso {
    fn embed(&mut self, _: &Contexto, texto: u64, len: u32) -> Result<&[u8], AiError> {
        let len = usize::try_from(len).map_err(|_| AiError::Limit)?;
        let mut copia = [0u8; 4096];
        let copia = copia.get_mut(..len).ok_or(AiError::Limit)?;
        let objeto = Handle::from_raw(u32::try_from(texto).map_err(|_| AiError::BadRequest)?);
        let mapa =
            Mapping::new(SELF, objeto, TEXTO_VA, 4096, 0).map_err(|_| AiError::BadRequest)?;
        for (i, b) in copia.iter_mut().enumerate() {
            *b = mapa.read8(i).ok_or(AiError::BadRequest)?;
        }
        if tem(copia, "armazém") {
            ostd::debug::print("embed-teste: codificou o armazém");
        }
        let eixo = if tem(copia, "armazém") || tem(copia, "galpão") {
            0
        } else {
            10 + (hash(copia) % 360) as usize
        };
        self.vetor = [0; DIM];
        self.vetor[eixo] = 127;
        // Um valor igual em todos, como o do modelo de verdade.
        self.vetor[380] = 40;
        Ok(&self.vetor)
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
    let ep = s.boot.provided(hash(b"optimus.ai.Embed@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply), Ok(())) = (ep.map(Handle::from_raw), reply, s.ready()) else {
        ostd::debug::print("embed-teste: sem endpoint");
        ostd::thread::exit()
    };
    let mut falso = Falso { vetor: [0; DIM] };
    let mut corpo = [0u8; 64];
    while let Ok(rec) = ipc::recv_corpo(ep, reply, &mut s.buffer, &mut corpo, 0) {
        let mut caps = [0u64; MSG_MAX_CAPS];
        let n = rec.caps.min(MSG_MAX_CAPS);
        for (d, c) in caps.iter_mut().zip(s.buffer.get().caps).take(n) {
            *d = u64::from(c);
        }
        let entrada = Entrada {
            rotulo: rec.rotulo,
            badge: rec.badge,
            corpo: &corpo[..rec.corpo],
            caps: &caps[..n],
        };
        let mut saida = [0u8; 400];
        if let Some(r) = despacha_embed(&mut falso, 2, &entrada, &mut saida, &mut []) {
            let _ = ipc::responde_corpo(reply, &mut s.buffer, r.rotulo, &saida[..r.corpo], 0);
        }
        for c in caps.iter().take(n).filter_map(|&c| u32::try_from(c).ok()) {
            let _ = ostd::cap::delete(Handle::from_raw(c));
        }
    }
    ostd::thread::exit()
}
