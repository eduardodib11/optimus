//! `memoria-teste` (T-848): chama o `ai-memory` como o `ai-exec` e o
//! planejador chamam. No primeiro boot grava, procura e esquece; no segundo
//! confere que o que foi esquecido não voltou do disco. Nos dois, uma busca
//! sem palavra em comum acha o item pelo significado (T-849). Gravar no perfil
//! e esquecer esperam o sim na Faixa, que o `xtask` dá (ADR 0103).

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
use ai_memory::servico::{RECORD, SETTINGS};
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
const RECORDING: u64 = 5;
/// O episódio dito com a gravação pausada: não pode ser guardado.
const PAUSADO: &str = "Pedido: isto nao fica-wyv";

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

/// `auth`, a origem e o texto, o corpo do `save`.
fn pedido_de_perfil(corpo: &mut [u8], auth: u64, etiquetas: u8, texto: &str) -> Option<usize> {
    let mut w = Writer::new(corpo, 24).ok()?;
    w.u64(auth).ok()?;
    w.u8(etiquetas).ok()?;
    w.string(texto, 3072).ok()?;
    Some(w.finish())
}

/// Grava `texto` no perfil, depois do sim na Faixa (ADR 0103).
fn no_perfil(
    s: &mut Session,
    m: &mut Memoria,
    etiquetas: u8,
    texto: &str,
) -> Result<(), &'static str> {
    let mut corpo = [0; 512];
    let n = pedido_de_perfil(&mut corpo, 0, etiquetas, texto).ok_or("corpo")?;
    let auth = autoriza(s, "memory.save", &corpo[..n])?;
    let n = pedido_de_perfil(&mut corpo, auth, etiquetas, texto).ok_or("corpo")?;
    m.chama(s, SAVE, &corpo[..n]).map_err(|_| "save")
}

/// `auth` e `id`, o corpo do `forget`.
fn pedido_de_esquecer(auth: u64, id: u64) -> [u8; 16] {
    let mut b = [0; 16];
    b[..8].copy_from_slice(&auth.to_le_bytes());
    b[8..].copy_from_slice(&id.to_le_bytes());
    b
}

/// `auth` e `on`, o corpo do `recording`, como o `ai-exec` codifica.
fn pedido_de_gravar(auth: u64, on: bool) -> Option<[u8; 16]> {
    let mut b = [0; 16];
    let mut w = Writer::new(&mut b, 9).ok()?;
    w.u64(auth).ok()?;
    w.bool(on).ok()?;
    Some(b)
}

/// A gravação está ligada? (`settings`, ADR 0098).
fn gravando(s: &mut Session, m: &mut Memoria) -> Result<bool, &'static str> {
    m.chama(s, SETTINGS, &0u64.to_le_bytes())
        .map_err(|_| "settings")?;
    Ok(m.resposta[0] != 0)
}

/// Pausa a gravação, e o que é dito depois não é guardado.
fn pausa(s: &mut Session, m: &mut Memoria) -> Result<(), &'static str> {
    let falso = pedido_de_gravar(12_345, false).ok_or("corpo")?;
    if m.chama(s, RECORDING, &falso) != Err(DENIED) {
        return Err("recording sem autorização não foi negado");
    }
    let pedido = pedido_de_gravar(0, false).ok_or("corpo")?;
    let auth = autoriza(s, "memory.recording", &pedido)?;
    let pedido = pedido_de_gravar(auth, false).ok_or("corpo")?;
    m.chama(s, RECORDING, &pedido).map_err(|_| "recording")?;
    m.grava(s, RECORD, USER | SYSTEM, PAUSADO)?;
    m.procura(s, "fica-wyv")?;
    if m.tem(PAUSADO) || gravando(s, m)? {
        return Err("pausada, a conversa foi gravada");
    }
    Ok(())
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

/// A autorização do `policyd` para `ferramenta` com o corpo `corpo` (`auth` 0).
/// Se a Faixa pergunta, avisa o `xtask` e espera a resposta.
fn autoriza(s: &mut Session, ferramenta: &str, corpo: &[u8]) -> Result<u64, &'static str> {
    let ep = sessao::connect(s, b"optimus.policy.Policy@1").map_err(|_| "sem o Policy")?;
    let prazo = now_ns().saturating_add(ESPERA_NS);
    let politica = PolicyCliente { ep, prazo };
    let contexto = Origin(USER | SYSTEM);
    // Um pedido novo a cada vez: o `policyd` limita as perguntas por pedido.
    let pedido = now_ns();
    let r = politica.authorize(&mut s.buffer, pedido, ferramenta, corpo, &[USER], contexto);
    let mut ticket = r.map_err(|_| "authorize")?.map_err(|_| "passo negado")?;
    let auth = ticket.auth;
    if ticket.waiting {
        ostd::debug::print("memoria-teste: pergunta aberta");
    }
    while ticket.waiting {
        if now_ns() >= prazo {
            return Err("a Faixa não foi respondida");
        }
        sleep(Duration::from_millis(100));
        let r = politica.status(&mut s.buffer, auth);
        ticket = r.map_err(|_| "status")?.map_err(|_| "o usuário recusou")?;
    }
    let _ = ostd::cap::delete(ep);
    Ok(auth)
}

/// O que só se grava depois da queda do `optfs`.
const DEPOIS: &str = "prefiro o relatorio omega";

/// Avisa o `svcmgr`, que no cenário da queda mata o `optfs` aqui (T-894), e
/// grava outra vez: a memória tem de voltar. Sem a queda, grava na hora.
fn depois_da_queda(s: &mut Session) -> Result<(), &'static str> {
    let ate = now_ns().saturating_add(200_000_000);
    let _ = s.connect_svc_until(sessao::hash(b"optimus.test.Escrita@1"), 0, ate);
    sleep(Duration::from_secs(5));
    // Menor que o resto do boot, para a falha sair na serial.
    let fim = now_ns().saturating_add(20_000_000_000);
    loop {
        // O `ai-memory` que reiniciou pede uma ligação nova.
        if let Ok(ep) = sessao::connect(s, b"optimus.memory.Memory@1") {
            let mut m = Memoria {
                ep,
                resposta: [0; 4096],
                len: 0,
            };
            // `save`, e não `record`: a gravação da conversa está pausada.
            // A lista antes: sem a memória de volta, nem se pergunta.
            let gravou = m.lista(s).is_ok()
                && no_perfil(s, &mut m, USER | AI, DEPOIS).is_ok()
                && m.procura(s, "omega").is_ok()
                && m.tem(DEPOIS);
            let _ = ostd::cap::delete(ep);
            if gravou {
                ostd::debug::print("memoria-teste: gravou depois da queda");
                return Ok(());
            }
        }
        if now_ns() >= fim {
            return Err("a memória não voltou a gravar depois da queda");
        }
        sleep(Duration::from_millis(500));
    }
}

fn primeiro_boot(s: &mut Session, quota: Handle, m: &mut Memoria) -> Result<(), &'static str> {
    // Sem a autorização do `policyd`, nada vai ao perfil.
    let mut corpo = [0; 512];
    let n = pedido_de_perfil(&mut corpo, 12_345, USER | AI, PERFIL).ok_or("corpo")?;
    if m.chama(s, SAVE, &corpo[..n]) != Err(DENIED) {
        return Err("save sem autorização não foi negado");
    }
    no_perfil(s, m, USER | AI, PERFIL)?;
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
    let auth = autoriza(s, "memory.forget", &pedido_de_esquecer(0, id))?;
    m.chama(s, FORGET, &pedido_de_esquecer(auth, id))
        .map_err(|_| "forget")?;
    m.procura(s, "perfil-zqx")?;
    if m.tem(PERFIL) {
        return Err("o item esquecido ainda é achado");
    }
    no_perfil(s, m, USER | AI, ALUGUEL)?;
    pelo_significado(s, m)?;
    ostd::debug::print("memoria-teste: achou pelo significado");
    ostd::debug::print("memoria-teste: gravou, achou e esqueceu");
    pausa(s, m)?;
    ostd::debug::print("memoria-teste: pausou a gravacao");
    // Por último: depois da queda, as ligações de antes não servem mais.
    depois_da_queda(s)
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
    if gravando(s, m)? {
        return Err("a pausa não atravessou o reinício");
    }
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
