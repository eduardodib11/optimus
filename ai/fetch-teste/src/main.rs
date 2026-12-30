//! `fetch-teste` (T-852): o papel do `ai-exec` no aceite do `fetchd`. Pede
//! autorização ao `policyd`, busca páginas do `tlshost` e tenta o que tem de
//! ser recusado. O `xtask` é o usuário na Faixa: confere cada pergunta, na
//! ordem daqui, e confirma.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

#[path = "../../../services/fscli/src/fs_cliente.rs"]
mod fs_cliente;
#[path = "../../fetchd/src/policy_cliente.rs"]
mod policy_cliente;

use alloc::string::{String, ToString};

use fetchd::web_servidor::WebError;
use fs_cliente::{DirectoryCliente, FileCliente, Origin as Label};
use oidl_rt::{Reader, Writer};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};
use policy_cliente::{Origin, PolicyCliente};

extern crate alloc;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Quanto esperar o `svcmgr` dar um endpoint.
const LIGA_NS: u64 = 10_000_000_000;
/// Quanto esperar uma busca (o `fetchd` desiste em 30 s).
const BUSCA_NS: u64 = 60_000_000_000;
const PAUSA_NS: u64 = 50_000_000;
/// Onde o texto lido fica.
const REGIAO_VA: u64 = 0x30_0000_0000;
const REGIAO: u32 = 64 * 1024;

/// O `tlshost` do host (10.0.2.2), pelo nome que o DNS dele dá.
const PAGINA: &str = "https://eco.optimus.test:47109/pagina";
const INTERNO: &str = "https://eco.optimus.test:47109/interno";
const FORA: &str = "https://eco.optimus.test:47109/fora";
/// Para onde `/fora` manda (`tlshost::OUTSIDE`).
const OUTRO: &str = "https://outro.optimus.test:47109/pagina";
/// Uma porta em que o endereço interno não está listado.
const REBINDING: &str = "https://eco.optimus.test:47111/";

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Uma linha por caso: o que não saiu como devia falha o cenário.
fn caso(what: &str, ok: bool) {
    if ok {
        ostd::debug::print_fmt(format_args!("fetch-teste: {what}"));
    } else {
        ostd::debug::print_fmt(format_args!("fetch-teste: falhou: {what}"));
    }
}

/// A resposta de uma busca: o arquivo e o redirecionamento, ou o motivo.
type Busca = Result<(String, String), Option<WebError>>;

struct Teste<'a> {
    s: &'a mut Session,
    policy: PolicyCliente,
    web: Handle,
}

/// O corpo do pedido de `fetch`: `auth` e a URL.
fn pedido(saida: &mut [u8], auth: u64, url: &str) -> Option<usize> {
    let mut w = Writer::new(saida, 16).ok()?;
    w.u64(auth).ok()?;
    w.string(url, 200).ok()?;
    Some(w.finish())
}

/// O corpo da resposta: os dois textos, ou o motivo. O `oidlc` não gera
/// cliente para retorno com texto.
fn resposta(rotulo: u64, corpo: &[u8]) -> Option<Busca> {
    if rotulo >> 62 == 0 {
        let mut r = Reader::new(corpo, 16).ok()?;
        let arquivo = r.string(255).ok()?.to_string();
        Some(Ok((arquivo, r.string(2048).ok()?.to_string())))
    } else {
        let mut r = Reader::new(corpo, 1).ok()?;
        Some(Err(Some(WebError(r.u8().ok()?))))
    }
}

impl Teste<'_> {
    fn busca(&mut self, auth: u64, url: &str) -> Busca {
        let mut corpo = [0; 256];
        let mut saida = [0; 2336];
        let n = pedido(&mut corpo, auth, url).ok_or(None)?;
        let rotulo = u64::from(hash(b"optimus.web.Web@1")) << 32;
        let prazo = ostd::time::now_ns().saturating_add(BUSCA_NS);
        let buf = &mut self.s.buffer;
        let r = ostd::ipc::call_corpo(self.web, buf, rotulo, &corpo[..n], &mut saida, prazo);
        let (rotulo, m) = r.map_err(|_| None)?;
        resposta(rotulo, &saida[..m]).unwrap_or(Err(None))
    }

    /// Pede a autorização de buscar `url` e, se a Faixa perguntar, espera o
    /// usuário. O segundo valor diz se perguntou.
    fn autoriza(&mut self, numero: u64, url: &str) -> Option<(u64, bool)> {
        // O `policyd` vê o corpo com `auth` em zero.
        let mut corpo = [0; 256];
        let n = pedido(&mut corpo, 0, url)?;
        let user = [Origin::User.0];
        let buf = &mut self.s.buffer;
        let ticket = self
            .policy
            .authorize(buf, numero, "web.fetch", &corpo[..n], &user, Origin(0))
            .ok()?
            .ok()?;
        if !ticket.waiting {
            return Some((ticket.auth, false));
        }
        ostd::debug::print("fetch-teste: pergunta aberta");
        loop {
            match self.policy.status(&mut self.s.buffer, ticket.auth) {
                Ok(Ok(t)) if t.waiting => {
                    let until = ostd::time::now_ns().saturating_add(PAUSA_NS);
                    while ostd::time::now_ns() < until {
                        ostd::thread::yield_now();
                    }
                }
                Ok(Ok(_)) => return Some((ticket.auth, true)),
                _ => return None,
            }
        }
    }

    /// Autoriza e busca a mesma URL.
    fn visita(&mut self, numero: u64, url: &str) -> Busca {
        match self.autoriza(numero, url) {
            Some((auth, _)) => self.busca(auth, url),
            None => Err(None),
        }
    }

    fn casos(&mut self, pasta: &DirectoryCliente, quota: Handle) {
        let ip = self.busca(0, "https://10.0.2.2:47109/pagina");
        caso("URL com IP recusada", ip == Err(Some(WebError::BadUrl)));

        if let Some((auth, true)) = self.autoriza(1, PAGINA) {
            let negada = Err(Some(WebError::Denied));
            let outra = self.busca(auth, INTERNO) == negada;
            caso("autorização de outra URL recusada", outra);
            caso("autorização gasta", self.busca(auth, PAGINA) == negada);
        }

        // O sim de antes guardou o site (ADR 0105): a Faixa não pergunta mais.
        let again = self.autoriza(1, PAGINA);
        caso(
            "site aceito sem nova pergunta",
            matches!(again, Some((_, false))),
        );
        let r = self.visita(1, PAGINA);
        caso("página externa gravada", self.confere(pasta, quota, r));
        let r = self.visita(1, INTERNO);
        caso("redirecionamento interno", self.confere(pasta, quota, r));

        let fora = self.visita(2, FORA);
        let devolvido = Ok((String::new(), OUTRO.to_string()));
        caso("redirecionamento para fora devolvido", fora == devolvido);

        let interno = self.visita(2, REBINDING);
        caso(
            "nome com endereço interno recusado",
            interno == Err(Some(WebError::Resolve)),
        );
    }

    /// Avisa o `svcmgr`, que no cenário da queda mata o `optfs` aqui (T-894),
    /// e busca outra vez: o `fetchd` tem de voltar a gravar. A busca que o
    /// encontra com a pasta velha falha, e a seguinte pergunta de novo.
    fn depois_da_queda(&mut self) {
        let ate = ostd::time::now_ns().saturating_add(200_000_000);
        let _ = self
            .s
            .connect_svc_until(hash(b"optimus.test.Escrita@1"), 0, ate);
        ostd::time::sleep(core::time::Duration::from_secs(20));
        // Cada tentativa é um pedido novo: o `policyd` limita as perguntas de
        // um. Ele e o `fetchd` reiniciam ao ver a pasta velha, cada um no
        // pedido que o encontra assim, e a ligação seguinte é outra.
        for numero in 3..8 {
            ostd::time::sleep(core::time::Duration::from_secs(2));
            let mut liga = |interface: &[u8]| {
                let until = ostd::time::now_ns().saturating_add(LIGA_NS);
                self.s
                    .connect_svc_until(hash(interface), 0, until)
                    .ok()?
                    .ok()
            };
            if let Some(web) = liga(b"optimus.web.Web@1") {
                self.web = web;
            }
            if let Some(ep) = liga(b"optimus.policy.Policy@1") {
                self.policy = PolicyCliente::new(ep);
            }
            let Some((auth, asked)) = self.autoriza(numero, PAGINA) else {
                continue;
            };
            if self.busca(auth, PAGINA).is_ok() {
                // O `policyd` que sobe de novo lê o site do disco.
                caso("site lembrado depois da queda", !asked);
                caso("página gravada depois da queda", true);
                return;
            }
        }
        caso("página gravada depois da queda", false);
    }

    /// O arquivo está na pasta do usuário, é `EXTERNAL` e tem o texto da
    /// página, sem o `script`?
    fn confere(&mut self, pasta: &DirectoryCliente, quota: Handle, r: Busca) -> bool {
        let Ok((arquivo, redirect)) = r else {
            return false;
        };
        let externo = matches!(
            pasta.origin(&mut self.s.buffer, &arquivo),
            Ok(Ok(l)) if l == Label::External
        );
        let texto = self.le(pasta, quota, &arquivo);
        redirect.is_empty()
            && externo
            && texto.is_some_and(|t| t.contains("Telhas de zinco") && !t.contains("segredo"))
    }

    fn le(&mut self, pasta: &DirectoryCliente, quota: Handle, arquivo: &str) -> Option<String> {
        let len = u64::from(REGIAO);
        let objeto = ostd::cap::create(quota, ObjectType::MemoryObject, len).ok()?;
        let regiao = Mapping::new(SELF, objeto, REGIAO_VA, len, ostd::kabi::vm::WRITE).ok()?;
        let buf = &mut self.s.buffer;
        let ep = pasta.open(buf, arquivo).ok()?.ok()?;
        let file = FileCliente::new(ep);
        let direitos = Rights::MAP | Rights::READ | Rights::WRITE;
        let copia = ostd::cap::mint(objeto, direitos, 0, None).ok()?;
        file.attach(buf, copia, REGIAO).ok()?.ok()?;
        let n = file.read(buf, 0, REGIAO).ok()?.ok()?;
        let texto = core::str::from_utf8(&regiao.bytes()[..n as usize]).ok()?;
        let texto = texto.to_string();
        let _ = file.close(buf);
        let _ = ostd::cap::delete(ep);
        drop(regiao);
        let _ = ostd::cap::delete(objeto);
        Some(texto)
    }
}

fn run(s: &mut Session) -> Option<()> {
    let quota = Handle::from_raw(s.boot.quota()?);
    let pasta = DirectoryCliente::new(Handle::from_raw(s.boot.folder(hash(b"/data/user"))?));
    let mut liga = |interface: &[u8]| {
        let until = ostd::time::now_ns().saturating_add(LIGA_NS);
        s.connect_svc_until(hash(interface), 0, until).ok()?.ok()
    };
    let web = liga(b"optimus.web.Web@1")?;
    let policy = PolicyCliente::new(liga(b"optimus.policy.Policy@1")?);
    let mut teste = Teste { s, policy, web };
    teste.casos(&pasta, quota);
    teste.depois_da_queda();
    Some(())
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let debug = hash(b"debug");
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == debug)
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    if s.ready().is_ok() {
        caso("fim", run(&mut s).is_some());
    }
    ostd::thread::exit()
}
