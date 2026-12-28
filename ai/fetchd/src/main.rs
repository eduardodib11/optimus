//! `fetchd` (T-852; ADR 0090): serve `optimus.web.Web@1`, uma busca de cada
//! vez. Cada uma resgata a autorização do `policyd` para aquela URL exata,
//! vai pelo `tlsd` (o `netd` resolve o nome e barra o endereço interno) e
//! grava o texto em `/data/user/web`, que o `optfs` marca `EXTERNAL`.
//!
//! A URL não vai ao log: ela pode levar dado do usuário.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod arquivos;
#[path = "../../../services/policyd/src/audit_cliente.rs"]
mod audit_cliente;
mod conexao;
#[path = "../../../services/auditd/src/envio.rs"]
mod envio;
#[path = "../../../services/fscli/src/fs_cliente.rs"]
mod fs_cliente;
#[path = "../../../services/netcli/src/netconfig_cliente.rs"]
mod netconfig_cliente;
mod policy_cliente;
mod tls_cliente;

use alloc::string::String;
use alloc::vec;

use auditd::acoes::{Acao, Fila, Fim};
use fetchd::web_servidor::{self as wire, Contexto, Entrada, ID_WEB, WebError, WebResult};
use fetchd::{Feito, MAX_BODY, MAX_HEAD, MAX_TEXT, TIME_NS, Url, busca, resgate_hash};
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::svc::Session;
use ostd::vm::{Mapping, SELF};
use policy_cliente::RedeemCliente;

extern crate alloc;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Quanto esperar o `svcmgr` dar um endpoint.
const LIGA_NS: u64 = 1_000_000_000;
/// De quanto em quanto tempo tentar gravar um registro que ficou para trás.
const VOLTA_NS: u64 = 1_000_000_000;
/// Quanto esperar o `policyd` (mais do que ele leva preso ao `displayd`).
const REDEEM_NS: u64 = 10_000_000_000;
/// A pasta do manifesto, onde o texto fica.
const PASTA: &[u8] = b"/data/user/web";
/// Maior corpo de pedido (`auth`, `url` de 2048) e de resposta.
const PEDIDO: usize = 2080;
const RESPOSTA: usize = 2336;
/// Onde ficam o corpo da resposta HTTP e o texto.
const CORPO_VA: u64 = 0x30_0000_0000;
const TEXTO_VA: u64 = 0x31_0000_0000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

struct Servico {
    s: Session,
    quota: Handle,
    pasta: arquivos::Pasta,
    /// O texto convertido, num objeto que o `optfs` também mapeia.
    texto: Mapping,
    corpo: Mapping,
    cabeca: alloc::boxed::Box<[u8]>,
    /// O hash do pedido em curso, para o resgate.
    hash: [u8; 32],
    arquivo: String,
    destino: String,
    /// A busca que ainda não foi para o registro.
    acao: Option<Acao>,
    /// O que o `auditd` ainda não confirmou.
    registros: Fila,
}

/// O endpoint de `interface`, se o provedor está no ar.
fn liga(s: &mut Session, interface: &[u8]) -> Option<Handle> {
    let until = ostd::time::now_ns().saturating_add(LIGA_NS);
    s.connect_svc_until(hash(interface), 0, until).ok()?.ok()
}

impl Servico {
    /// O `policyd` autorizou exatamente este pedido, para quem chamou? Sem
    /// `policyd`, não.
    fn resgata(&mut self, auth: u64, caller: u64) -> bool {
        let Some(ep) = liga(&mut self.s, b"optimus.policy.Redeem@1") else {
            return false;
        };
        let prazo = ostd::time::now_ns().saturating_add(REDEEM_NS);
        let r = RedeemCliente { ep, prazo }.redeem(
            &mut self.s.buffer,
            auth,
            "web.fetch",
            &self.hash,
            caller,
        );
        let _ = ostd::cap::delete(ep);
        r == Ok(Ok(()))
    }

    fn pagina(&mut self, auth: u64, caller: u64, url: &str) -> Result<(), WebError> {
        let url = Url::parse(url).ok_or(WebError::BadUrl)?;
        if !self.resgata(auth, caller) {
            return Err(WebError::Denied);
        }
        let prazo = ostd::time::now_ns().saturating_add(TIME_NS);
        let corpo = self.corpo.bytes_mut().ok_or(WebError::Storage)?;
        let saida = self.texto.bytes_mut().ok_or(WebError::Storage)?;
        let mut rede = conexao::Tlsd::new(&mut self.s, self.quota);
        match busca(
            &mut rede,
            url,
            &mut self.cabeca,
            corpo,
            &mut saida[..MAX_TEXT],
            prazo,
        )? {
            Feito::Pagina(n) => {
                self.arquivo = self.pasta.grava(&mut self.s, &mut self.texto, n)?;
                ostd::debug::print_fmt(format_args!("fetchd: {n} bytes de texto"));
            }
            Feito::Redireciona(destino) => self.destino = destino,
        }
        Ok(())
    }
}

impl wire::Web for Servico {
    fn fetch(&mut self, ctx: &Contexto, auth: u64, url: &str) -> Result<WebResult<'_>, WebError> {
        self.arquivo.clear();
        self.destino.clear();
        let feito = self.pagina(auth, ctx.badge, url);
        self.acao = Some(Acao {
            at: ostd::time::now_ns(),
            caller: ctx.badge,
            request: 0,
            tool: "web.fetch",
            fim: feito.map_or_else(|e| Fim::Falhou(e.0.saturating_add(1)), |()| Fim::Feito),
            labels: 0,
            hash: self.hash,
            perdidos: 0,
        });
        if let Err(e) = feito {
            ostd::debug::print_fmt(format_args!("fetchd: recusado: {}", motivo(e)));
            return Err(e);
        }
        Ok(WebResult {
            file: &self.arquivo,
            redirect: &self.destino,
        })
    }
}

fn motivo(e: WebError) -> &'static str {
    match e {
        WebError::BadUrl => "BadUrl",
        WebError::Denied => "Denied",
        WebError::Resolve => "Resolve",
        WebError::Connect => "Connect",
        WebError::Tls => "Tls",
        WebError::Status => "Status",
        WebError::TooLarge => "TooLarge",
        WebError::BadType => "BadType",
        WebError::Timeout => "Timeout",
        _ => "Storage",
    }
}

impl Servico {
    /// Grava a busca que terminou e o que ficou para trás.
    fn registra(&mut self) {
        let s = &mut self.s;
        match self.acao.take() {
            Some(a) => self.registros.grava(a, |a| envio::envia(s, a)),
            None => self
                .registros
                .descarrega(ostd::time::now_ns(), |a| envio::envia(s, a)),
        }
    }
}

/// Atende para sempre.
fn serve(svc: &mut Servico, ep: Handle) -> Result<(), Error> {
    let reply = ostd::cap::create(svc.quota, ObjectType::Reply, 0)?;
    let mut pedido = vec![0u8; PEDIDO];
    let mut saida = vec![0u8; RESPOSTA];
    loop {
        // Com registro na fila, a espera tem prazo para tentar de novo.
        let ate = if svc.registros.pendente() {
            ostd::time::now_ns().saturating_add(VOLTA_NS)
        } else {
            0
        };
        let rec = match ipc::recv(ep, reply, ate) {
            Ok(rec) => rec,
            Err(Error::TimedOut) => {
                svc.registra();
                continue;
            }
            Err(Error::PeerClosed) => continue,
            Err(e) => return Err(e),
        };
        // Nenhum método recebe capabilities: as que vierem são soltas.
        let caps = svc.s.buffer.get().caps;
        for h in caps.into_iter().take(usize::from(rec.msg.info.caps)) {
            let _ = ostd::cap::delete(Handle::from_raw(h));
        }
        let feito = match ipc::copia(&mut svc.s.buffer, &rec.msg, &mut pedido) {
            Ok(n) => {
                let corpo = &pedido[..n];
                svc.hash = resgate_hash(corpo).unwrap_or_default();
                let entrada = Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo,
                    caps: &[],
                };
                wire::despacha_web(svc, 0, &entrada, &mut saida, &mut [])
            }
            Err(_) => None,
        };
        let resposta = match feito {
            Some(d) => ipc::monta(&mut svc.s.buffer, d.rotulo, &saida[..d.corpo])?,
            None => Message::new(osvc::REPLY_BAD_MESSAGE, &[]),
        };
        let _ = ipc::send(reply, &resposta, 0);
        // Depois da resposta: quem pediu não espera o disco do registro.
        svc.registra();
        if svc.pasta.gone {
            ostd::debug::print("fetchd: o optfs reiniciou: partindo de novo");
            let _ = ostd::thread::exit_group(1);
        }
    }
}

/// Um objeto de `len` bytes mapeado em `va`, com a capability dele.
fn regiao(quota: Handle, va: u64, len: usize) -> Result<(Mapping, Handle), Error> {
    let len = len as u64;
    let obj = ostd::cap::create(quota, ObjectType::MemoryObject, len)?;
    let map = Mapping::new(SELF, obj, va, len, ostd::kabi::vm::WRITE)?;
    Ok((map, obj))
}

fn parte(s: Session) -> Result<(), Error> {
    let quota = Handle::from_raw(s.boot.quota().ok_or(Error::InvalidHandle)?);
    let ep = s.boot.provided(ID_WEB).ok_or(Error::InvalidHandle)?;
    let pasta = s.boot.folder(hash(PASTA)).ok_or(Error::InvalidHandle)?;
    let (texto, objeto) = regiao(quota, TEXTO_VA, MAX_TEXT)?;
    let (corpo, _) = regiao(quota, CORPO_VA, MAX_BODY)?;
    let mut svc = Servico {
        s,
        quota,
        pasta: arquivos::Pasta::new(Handle::from_raw(pasta), objeto),
        texto,
        corpo,
        cabeca: vec![0; MAX_HEAD].into_boxed_slice(),
        hash: [0; 32],
        arquivo: String::new(),
        destino: String::new(),
        acao: None,
        registros: Fila::new(),
    };
    svc.s.ready()?;
    ostd::debug::print("fetchd: pronto");
    let fim = serve(&mut svc, Handle::from_raw(ep));
    ostd::debug::print_fmt(format_args!("fetchd: encerrado ({:?})", fim.err()));
    Ok(())
}

fn main(start: Start) -> ! {
    let Ok(session) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    let debug = hash(b"debug");
    if let Some(c) = session
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == debug)
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    if let Err(e) = parte(session) {
        ostd::debug::print_fmt(format_args!("fetchd: falhou: {e:?}"));
    }
    ostd::thread::exit()
}
