//! `memoria-teste` (T-848): chama o `ai-memory` como o `ai-exec` e o
//! planejador chamam. No primeiro boot grava, procura e esquece; no segundo
//! confere que o que foi esquecido não voltou do disco. Nos dois, uma busca
//! sem palavra em comum acha o item pelo significado (T-849).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]
#![allow(dead_code)]

// A partida dos clientes de teste do `displayd` serve aqui também.
#[path = "../../../services/polcli/src/policy_cliente.rs"]
mod policy_cliente;
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use ai_memory::fio::ID_MEMORY;
use ai_memory::servico::RECORD;
use oai::cliente::RecallCliente;
use oai::itens::etiqueta::{AI, EXTERNAL, SYSTEM, USER};
use oidl_rt::Writer;
use ostd::ipc;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::time::{Duration, now_ns, sleep};
use ostd::vm::{Mapping, SELF};

use policy_cliente::{Origin, PolicyCliente};

ostd::entry!(main);

const DESTINO_VA: u64 = 0x31_0000_0000;
const DESTINO: u32 = 16 * 1024;
/// O `keyd` roda o Argon2id e o `optfs` cria o volume antes de a memória abrir.
const ESPERA_NS: u64 = 90_000_000_000;

const SEARCH: u64 = 0;
const LIST: u64 = 1;
const SAVE: u64 = 2;
const FORGET: u64 = 3;

/// Os códigos de `MemoryError`.
const LOCKED: u8 = 0;
const DENIED: u8 = 3;

/// O item que é esquecido, o episódio que fica e o que veio de fora.
const PERFIL: &str = "prefiro o perfil-zqx";
const EPISODIO: &str = "Pedido: lembrar do relatorio kappa";
const DE_FORA: &str = "texto de fora sobre o relatorio kappa-externo";
/// O item achado só pelo significado, e como é procurado.
const ALUGUEL: &str = "locação do armazém industrial";
const PAPEL: &str = "aquele contrato do galpão";

struct Memoria {
    ep: Handle,
    resposta: [u8; 4096],
    len: usize,
}

impl Memoria {
    /// Chama o método `ordinal`; `Err` traz o código do erro.
    fn chama(&mut self, s: &mut Session, ordinal: u64, corpo: &[u8]) -> Result<(), u8> {
        let rotulo = (u64::from(ID_MEMORY) << 32) | ordinal;
        let prazo = now_ns().saturating_add(ESPERA_NS);
        let buf = &mut s.buffer;
        let r = ipc::call_corpo(self.ep, buf, rotulo, corpo, &mut self.resposta, prazo);
        let (rotulo, n) = r.map_err(|_| u8::MAX)?;
        self.len = n;
        match rotulo >> 62 {
            0 => Ok(()),
            1 => Err(self.resposta[0]),
            _ => Err(u8::MAX),
        }
    }

    /// A última resposta tem `texto`?
    fn tem(&self, texto: &str) -> bool {
        contem(&self.resposta[..self.len], texto)
    }

    fn lista(&mut self, s: &mut Session) -> Result<(), u8> {
        self.chama(s, LIST, &0u64.to_le_bytes())
    }

    fn procura(&mut self, s: &mut Session, consulta: &str) -> Result<(), &'static str> {
        let mut corpo = [0; 280];
        let n = busca(&mut corpo, consulta).ok_or("corpo")?;
        self.chama(s, SEARCH, &corpo[..n]).map_err(|_| "search")
    }

    fn grava(
        &mut self,
        s: &mut Session,
        ordinal: u64,
        etiquetas: u8,
        texto: &str,
    ) -> Result<(), &'static str> {
        let mut corpo = [0; 512];
        let n = com_etiquetas(&mut corpo, etiquetas, texto).ok_or("corpo")?;
        self.chama(s, ordinal, &corpo[..n]).map_err(|_| "gravar")
    }
}

fn contem(bytes: &[u8], texto: &str) -> bool {
    bytes.windows(texto.len()).any(|w| w == texto.as_bytes())
}

fn busca(corpo: &mut [u8], consulta: &str) -> Option<usize> {
    let mut w = Writer::new(corpo, 16).ok()?;
    w.string(consulta, 255).ok()?;
    w.u64(0).ok()?;
    Some(w.finish())
}

fn com_etiquetas(corpo: &mut [u8], etiquetas: u8, texto: &str) -> Option<usize> {
    let mut w = Writer::new(corpo, 12).ok()?;
    w.u8(etiquetas).ok()?;
    w.string(texto, 3072).ok()?;
    Some(w.finish())
}

/// `auth` e `id`, o corpo do `forget`.
fn pedido_de_esquecer(auth: u64, id: u64) -> [u8; 16] {
    let mut b = [0; 16];
    b[..8].copy_from_slice(&auth.to_le_bytes());
    b[8..].copy_from_slice(&id.to_le_bytes());
    b
}

/// Os itens que o `Recall@1` devolve para `consulta`, e quantos externos ele
/// deixou de fora.
fn lembra(s: &mut Session, quota: Handle, consulta: &str) -> Result<u32, &'static str> {
    let ep = sessao::connect(s, b"optimus.ai.Recall@1").map_err(|_| "sem o Recall")?;
    let len = u64::from(DESTINO);
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, len).map_err(|_| "destino")?;
    let rw = Rights::MAP | Rights::READ | Rights::WRITE;
    let destino = ostd::cap::mint(obj, rw, 0, None).map_err(|_| "destino")?;
    let r = RecallCliente::new(ep).lembrar(&mut s.buffer, consulta, 8, destino, DESTINO);
    let achados = r.map_err(|_| "Recall@1")?.map_err(|_| "Recall@1 recusou")?;
    let map =
        Mapping::new(SELF, obj, DESTINO_VA, len, ostd::kabi::vm::WRITE).map_err(|_| "mapa")?;
    let bytes = map.bytes().get(..achados.bytes as usize).ok_or("tamanho")?;
    if !contem(bytes, EPISODIO) {
        return Err("o Recall@1 não achou o episódio");
    }
    if contem(bytes, "kappa-externo") {
        return Err("o Recall@1 devolveu um item EXTERNAL");
    }
    Ok(achados.externos)
}

/// Procura [`PAPEL`] até o índice de significado dar o [`ALUGUEL`]: ele é
/// feito depois da primeira busca, um item de cada vez.
fn pelo_significado(s: &mut Session, m: &mut Memoria) -> Result<(), &'static str> {
    let fim = now_ns().saturating_add(ESPERA_NS);
    loop {
        m.procura(s, PAPEL)?;
        if m.tem(ALUGUEL) {
            return Ok(());
        }
        if now_ns() >= fim {
            return Err("a busca por significado não achou");
        }
        sleep(Duration::from_millis(50));
    }
}

/// A autorização do `policyd` para o `forget` de `id`.
fn autoriza(s: &mut Session, id: u64) -> Result<u64, &'static str> {
    let ep = sessao::connect(s, b"optimus.policy.Policy@1").map_err(|_| "sem o Policy")?;
    let prazo = now_ns().saturating_add(ESPERA_NS);
    let politica = PolicyCliente { ep, prazo };
    let corpo = pedido_de_esquecer(0, id);
    let contexto = Origin(USER | SYSTEM);
    let r = politica.authorize(&mut s.buffer, 1, "memory.forget", &corpo, &[USER], contexto);
    let ticket = r.map_err(|_| "authorize")?.map_err(|_| "forget negado")?;
    Ok(ticket.auth)
}

fn primeiro_boot(s: &mut Session, quota: Handle, m: &mut Memoria) -> Result<(), &'static str> {
    m.grava(s, SAVE, USER | AI, PERFIL)?;
    let id = u64::from_le_bytes(*m.resposta.first_chunk().ok_or("sem id")?);
    m.grava(s, RECORD, USER | SYSTEM, EPISODIO)?;
    m.grava(s, RECORD, EXTERNAL, DE_FORA)?;
    m.procura(s, "perfil-zqx")?;
    if !m.tem(PERFIL) {
        return Err("search não achou o perfil");
    }
    if lembra(s, quota, "relatorio kappa")? == 0 {
        return Err("o Recall@1 não contou o item de fora");
    }
    // Sem a autorização do `policyd`, nada é apagado.
    if m.chama(s, FORGET, &pedido_de_esquecer(12_345, id)) != Err(DENIED) {
        return Err("forget sem autorização não foi negado");
    }
    let auth = autoriza(s, id)?;
    m.chama(s, FORGET, &pedido_de_esquecer(auth, id))
        .map_err(|_| "forget")?;
    m.procura(s, "perfil-zqx")?;
    if m.tem(PERFIL) {
        return Err("o item esquecido ainda é achado");
    }
    m.grava(s, SAVE, USER | AI, ALUGUEL)?;
    pelo_significado(s, m)?;
    ostd::debug::print("memoria-teste: achou pelo significado");
    ostd::debug::print("memoria-teste: gravou, achou e esqueceu");
    Ok(())
}

fn segundo_boot(s: &mut Session, m: &mut Memoria) -> Result<(), &'static str> {
    m.procura(s, "perfil-zqx")?;
    if m.tem(PERFIL) {
        return Err("o item esquecido voltou do disco");
    }
    m.procura(s, "kappa")?;
    if !m.tem(EPISODIO) {
        return Err("o episódio não atravessou o reinício");
    }
    pelo_significado(s, m)?;
    ostd::debug::print("memoria-teste: o índice voltou do disco");
    ostd::debug::print("memoria-teste: depois de reiniciar, o esquecido não voltou");
    Ok(())
}

fn run(s: &mut Session) -> Result<(), &'static str> {
    let quota = Handle::from_raw(s.boot.quota().ok_or("sem cota")?);
    let ep = sessao::connect(s, b"optimus.memory.Memory@1").map_err(|_| "sem o Memory")?;
    let mut m = Memoria {
        ep,
        resposta: [0; 4096],
        len: 0,
    };
    let fim = now_ns().saturating_add(ESPERA_NS);
    loop {
        match m.lista(s) {
            Ok(()) => break,
            Err(LOCKED) if now_ns() < fim => sleep(Duration::from_millis(50)),
            Err(e) => {
                ostd::debug::print_fmt(format_args!("memoria-teste: código {e}"));
                return Err("a memória não abriu");
            }
        }
    }
    if m.tem(EPISODIO) || m.tem(DE_FORA) {
        segundo_boot(s, &mut m)
    } else {
        primeiro_boot(s, quota, &mut m)
    }
}

fn main(start: Start) -> ! {
    let Some(mut s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    if let Err(e) = run(&mut s) {
        ostd::debug::print_fmt(format_args!("memoria-teste: falhou: {e}"));
    }
    ostd::thread::exit()
}
