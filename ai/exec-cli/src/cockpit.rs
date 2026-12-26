//! O `cockpit` do cenário do `ai-exec` (T-841): faz pedidos por `Chat@1`, serve
//! `Hud@1` enquanto espera e confere o fim de cada um no anel e no cartão. As
//! respostas do modelo estão em `ai/oie-roteiro/roteiro-exec.txt`; quantas vezes
//! cada passo aconteceu, o `xtask` conta na serial do `arquivos`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

#[allow(dead_code)]
#[path = "../../../services/surfcli/src/sessao.rs"]
mod sessao;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use oai::anel::{self, Fim, Forma, Motivo};
use oai::cliente::{AiError, ChatCliente};
use ostd::ipc;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, object_bytes};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};

ostd::entry!(main);

const ANEL_VA: u64 = 0x30_0000_0000;
const DADOS_VA: u64 = 0x31_0000_0000;
const PAGINA: u64 = 4096;
/// Quanto esperar o fim de um pedido.
const PRAZO: u64 = 60_000_000_000;
/// Quanto cada volta espera por uma chamada ao `Hud@1`.
const VOLTA: u64 = 20_000_000;
const CHAMADA: u64 = 10_000_000_000;

type Passo<T = ()> = Result<T, String>;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn ate(ns: u64) -> u64 {
    ostd::time::now_ns().saturating_add(ns)
}

struct Cockpit {
    s: Session,
    quota: Handle,
    chat: Handle,
    hud: Handle,
    reply: Handle,
    anel: Consumer,
    /// O que o `ai-router` recebe em `anexar`.
    envio: [Handle; 2],
    /// A última spec mostrada.
    spec: String,
}

/// Como um pedido terminou.
struct Fecho {
    fim: Fim,
    texto: String,
}

impl Cockpit {
    fn novo(mut s: Session) -> Option<Self> {
        let quota = Handle::from_raw(s.boot.quota()?);
        let hud = Handle::from_raw(s.boot.provided(hash(b"optimus.hud.Hud@1"))?);
        let chat = sessao::connect(&mut s, b"optimus.ai.Chat@1").ok()?;
        let reply = ostd::cap::create(quota, ObjectType::Reply, 0).ok()?;
        let bytes = object_bytes(anel::BYTES);
        let obj = ostd::cap::create(quota, ObjectType::MemoryObject, bytes).ok()?;
        let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
        let anel = Consumer::create(obj, ANEL_VA, anel::BYTES, anel::KIND, ntfy).ok()?;
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        let envio = [
            ostd::cap::mint(obj, rw, 0, None).ok()?,
            ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?,
        ];
        Some(Self {
            s,
            quota,
            chat,
            hud,
            reply,
            anel,
            envio,
            spec: String::new(),
        })
    }

    fn chat(&self) -> ChatCliente {
        ChatCliente {
            ep: self.chat,
            prazo: ate(CHAMADA),
        }
    }

    /// Atende uma chamada ao `Hud@1`, se vier logo.
    fn tela(&mut self) -> Passo {
        let mut corpo = [0u8; 512];
        let buf = &mut self.s.buffer;
        let rec = match ipc::recv_corpo(self.hud, self.reply, buf, &mut corpo, ate(VOLTA)) {
            Ok(r) => r,
            Err(Error::TimedOut | Error::PeerClosed) => return Ok(()),
            Err(e) => return Err(format!("Hud: {e:?}")),
        };
        // `mostrar(spec, len)`; `fechar` só responde.
        if rec.rotulo & 0xffff == 2 && rec.caps == 1 {
            let obj = Handle::from_raw(buf.get().caps[0]);
            let len = corpo.first_chunk().map_or(0, |b| u32::from_le_bytes(*b));
            let paginas = u64::from(len).next_multiple_of(PAGINA);
            let spec = Mapping::new(SELF, obj, DADOS_VA, paginas, 0)
                .ok()
                .and_then(|m| String::from_utf8(Vec::from(m.bytes().get(..len as usize)?)).ok());
            let _ = ostd::cap::delete(obj);
            self.spec = spec.ok_or("Hud: spec ilegível")?;
        }
        let _ = ipc::responde_corpo(self.reply, &mut self.s.buffer, 0, &[], 0);
        Ok(())
    }

    /// `anexar`, esperando o `ai-exec` subir.
    fn anexa(&mut self) -> Passo {
        let limite = ate(PRAZO);
        loop {
            let [anel, sinal] = self.envio;
            match self.chat().anexar(&mut self.s.buffer, anel, sinal) {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(AiError::Unavailable)) if ostd::time::now_ns() < limite => self.tela()?,
                r => return Err(format!("anexar: {r:?}")),
            }
        }
    }

    fn pede(&mut self, texto: &str) -> Passo<u32> {
        match self.chat().perguntar(&mut self.s.buffer, texto) {
            Ok(Ok(n)) => Ok(n),
            r => Err(format!("perguntar: {r:?}")),
        }
    }

    /// Responde "Sim" ao formulário na tela.
    fn responde(&mut self) -> Passo {
        let id = self
            .spec
            .split_once("\"id\":\"")
            .and_then(|(_, r)| r.split_once('"'))
            .map(|(id, _)| format!("{id}/pergunta"))
            .ok_or("formulário sem id")?;
        let valores = "{\"resposta\":\"Sim\"}";
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, PAGINA)
            .map_err(|e| format!("formulário: {e:?}"))?;
        Mapping::new(SELF, obj, DADOS_VA, PAGINA, ostd::kabi::vm::WRITE)
            .ok()
            .and_then(|mut m| {
                let b = m.bytes_mut()?.get_mut(..valores.len())?;
                b.copy_from_slice(valores.as_bytes());
                Some(())
            })
            .ok_or("formulário: memória")?;
        let envio = ostd::cap::mint(obj, Rights::MAP | Rights::READ, 0, None)
            .map_err(|e| format!("formulário: {e:?}"))?;
        let len = u32::try_from(valores.len()).unwrap_or(0);
        // Uma pergunta que ninguém fez é recusada.
        let falsa = self
            .chat()
            .formulario(&mut self.s.buffer, "outro/pergunta", envio, len);
        if falsa != Ok(Err(AiError::BadRequest)) {
            return Err(format!("formulário de ninguém: {falsa:?}"));
        }
        let r = self.chat().formulario(&mut self.s.buffer, &id, envio, len);
        for c in [envio, obj] {
            let _ = ostd::cap::delete(c);
        }
        match r {
            Ok(Ok(_)) => Ok(()),
            r => Err(format!("formulário: {r:?}")),
        }
    }

    /// Lê o anel e atende a tela até o `FIM`.
    fn espera(&mut self) -> Passo<Fecho> {
        let limite = ate(PRAZO);
        let (mut texto, mut respondido) = (Vec::new(), false);
        let mut reg = [0u8; 512];
        while ostd::time::now_ns() < limite {
            match self.anel.pop(&mut reg) {
                Ok(Some((anel::TEXTO, n))) => texto.extend_from_slice(&reg[..n]),
                Ok(Some((anel::FIM, n))) => {
                    let fim = Fim::decodifica(&reg[..n]).ok_or("FIM inválido")?;
                    let texto = String::from_utf8(texto).map_err(|_| "texto inválido")?;
                    return Ok(Fecho { fim, texto });
                }
                Ok(None) => self.tela()?,
                r => return Err(format!("anel: {r:?}")),
            }
            let pergunta =
                self.spec.contains("\"Posso criar?\"") || self.spec.contains("Desfazer \\\"");
            if !respondido && pergunta {
                respondido = true;
                self.responde()?;
            }
        }
        Err("o FIM não veio".to_string())
    }

    /// Um pedido que tem de acabar com `motivo`, `forma` e `trecho` no texto, e
    /// com `trecho` também no cartão, se houve plano.
    fn caso(&mut self, pedido: &str, motivo: Motivo, forma: Forma, trecho: &str) -> Passo {
        self.spec.clear();
        self.pede(pedido)?;
        let f = self.espera()?;
        let cartao = self.spec.is_empty() || self.spec.contains(trecho);
        if (f.fim.motivo, f.fim.forma) != (motivo, forma) || !f.texto.contains(trecho) || !cartao {
            let (fim, texto) = (f.fim, f.texto);
            return Err(format!("{pedido}: {fim:?} {texto} {}", self.spec));
        }
        ostd::debug::print_fmt(format_args!("exec-cockpit: {pedido}: ok"));
        Ok(())
    }

    fn roda(&mut self) -> Passo {
        use Forma::{Plano, Texto};
        use Motivo::{Falha, Fim};
        self.anexa()?;
        self.caso(
            "quero duas notas novas",
            Fim,
            Plano,
            "Concluído: criar notas",
        )?;
        self.caso(
            "quero uma nota errada",
            Falha,
            Texto,
            "não escreveu um plano válido",
        )?;
        self.caso("quero a nota no lixo", Fim, Plano, "Concluído: lixeira")?;
        self.caso(
            "quero a nota apagada de vez",
            Falha,
            Texto,
            "não há como pedir a sua confirmação",
        )?;
        self.caso(
            "quero uma nota com pergunta",
            Fim,
            Plano,
            "Concluído: perguntar",
        )?;
        self.caso("quero uma nota resumida", Fim, Plano, "Concluído: resumir")?;
        self.caso("me diga se está tudo bem", Fim, Texto, "Está tudo bem.")?;

        // O comando fixo do roteador: pergunta e volta o último pedido (T-889).
        self.spec.clear();
        self.pede("desfazer")?;
        let f = self.espera()?;
        if f.fim.motivo != Fim || !f.texto.starts_with("Desfeito") {
            return Err(format!("desfazer: {:?} {}", f.fim, f.texto));
        }
        ostd::debug::print("exec-cockpit: desfazer: ok");

        let n = self.pede("quero uma nota demorada")?;
        self.tela()?;
        let r = self.chat().cancelar(&mut self.s.buffer, n);
        if r != Ok(Ok(())) {
            return Err(format!("cancelar: {r:?}"));
        }
        if self.espera()?.fim.motivo != Motivo::Cancelado {
            return Err("o pedido devia sair cancelado".to_string());
        }
        ostd::debug::print("exec-cockpit: cancelar: ok");

        self.caso(
            "quero a nota que derruba tudo",
            Falha,
            Texto,
            "não sei se aconteceu",
        )?;

        // O `ai-exec` morre no meio deste: não há `FIM`, e o novo avisa.
        self.pede("quero a nota sem volta")?;
        let limite = ate(PRAZO);
        while !self.spec.contains("\"id\":\"ai-exec\"") {
            if ostd::time::now_ns() >= limite {
                return Err("o ai-exec novo não avisou".to_string());
            }
            self.tela()?;
        }
        if !matches!(self.anel.pop(&mut [0; 512]), Ok(None)) {
            return Err("o pedido que caiu escreveu no anel".to_string());
        }
        // O roteador só nota a queda na primeira chamada.
        let r = self.chat().cancelar(&mut self.s.buffer, 1);
        if r != Ok(Err(AiError::Unavailable)) {
            return Err(format!("o roteador não viu a queda: {r:?}"));
        }
        self.caso("me diga se está tudo bem", Fim, Texto, "Está tudo bem.")
    }
}

fn main(start: Start) -> ! {
    let Some(s) = sessao::start(&start) else {
        ostd::thread::exit()
    };
    match Cockpit::novo(s).as_mut().map(Cockpit::roda) {
        Some(Ok(())) => ostd::debug::print("exec-cockpit: ok"),
        Some(Err(e)) => {
            ostd::debug::print("exec-cockpit: falhou");
            // Uma linha comprida sairia cortada.
            let e: Vec<char> = e.chars().collect();
            for parte in e.chunks(50) {
                let parte: String = parte.iter().collect();
                ostd::debug::print_fmt(format_args!("exec-cockpit: {parte}"));
            }
        }
        None => ostd::debug::print("exec-cockpit: falhou: partida"),
    }
    ostd::thread::exit()
}
