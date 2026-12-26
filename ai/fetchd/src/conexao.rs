//! A ida ao servidor pelo `tlsd` (`tls.oidl`): o `fetchd` entrega o próprio
//! endpoint do `netd`, com a política `NetAccess` dele, e conecta por nome.

use fetchd::web_servidor::WebError;
use fetchd::{Rede, Url, erro_http};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::svc::Session;
use ostd::time::Duration;

use crate::liga;
use crate::netconfig_cliente::ConfigCliente;
use crate::tls_cliente::{TlsCliente, TlsError};

/// Os anéis de `socket.oidl` e `tls.oidl`.
const RING_BYTES: u32 = 8192;
const RX_VA: u64 = 0x32_0000_0000;
const TX_VA: u64 = 0x33_0000_0000;
const RX_KIND: u16 = 0x0E11;
const DADOS: u16 = 1;
const EVENTO: u16 = 2;
/// Maior registro de dados.
const MAX_DADOS: usize = 4088;
/// Eventos do `tlsd` no `rx`: código e argumento.
const CONECTOU: u8 = 1;
const FECHOU: u8 = 2;
const FALHOU: u8 = 3;

/// `dns_mode` de `netconfig.oidl`: sem o enlace do DNS seguro.
const SEM_ENLACE: u8 = 1;
/// Quanto do prazo sobra para a página quando o enlace demora.
const FOLGA_NS: u64 = 5_000_000_000;

/// Na imagem de teste, o certificado do `tlshost` do `xtask` é fixado nos
/// nomes `*.optimus.test`: o relógio dela não é sincronizado e as raízes do
/// sistema não o conhecem. A imagem de sempre não fixa nada.
const PIN_DE_TESTE: Option<&str> = match option_env!("OPTIMUS_KTEST_DEBUG") {
    Some(_) => Some("d950f1cd6bdafb1e3d60db6bb49087c1d72b03471132221a57a0d9ce8eb72029"),
    None => None,
};

fn pin(host: &str) -> &'static str {
    match PIN_DE_TESTE {
        Some(pin) if host.ends_with(".optimus.test") => pin,
        _ => "",
    }
}

/// As capabilities de uma conexão; saem todas com ela.
#[derive(Default)]
struct Caps([Option<Handle>; 6]);

impl Caps {
    fn guarda(&mut self, h: Handle) -> Handle {
        if let Some(vaga) = self.0.iter_mut().find(|c| c.is_none()) {
            *vaga = Some(h);
        }
        h
    }
}

impl Drop for Caps {
    fn drop(&mut self) {
        for h in self.0.iter().flatten() {
            let _ = ostd::cap::delete(*h);
        }
    }
}

pub struct Tlsd<'a> {
    s: &'a mut Session,
    quota: Handle,
}

impl<'a> Tlsd<'a> {
    pub const fn new(s: &'a mut Session, quota: Handle) -> Self {
        Self { s, quota }
    }
}

/// Espera o enlace do DNS seguro: logo depois do boot ele ainda está subindo,
/// e sem ele o `netd` recusa o nome.
fn espera_dns(s: &mut Session, net: Handle, prazo: u64) {
    let cfg = ConfigCliente::new(net);
    while ostd::time::now_ns().saturating_add(FOLGA_NS) < prazo
        && matches!(cfg.dns_mode(&mut s.buffer), Ok(Ok(SEM_ENLACE)))
    {
        ostd::time::sleep(Duration::from_millis(100));
    }
}

const fn recusa(e: TlsError) -> WebError {
    match e {
        TlsError::Denied | TlsError::Limit => WebError::Denied,
        TlsError::ClockUnsynced => WebError::Tls,
        _ => WebError::Connect,
    }
}

/// O erro do evento de falha do `tlsd`.
const fn falha(motivo: u8) -> WebError {
    match motivo {
        1 => WebError::Connect,
        8 => WebError::Resolve,
        _ => WebError::Tls,
    }
}

/// Um registro do `tlsd`: dados (o tamanho) ou um evento.
enum Registro {
    Dados(usize),
    Evento(u8, u8),
}

fn registro(rx: &mut Consumer, buf: &mut [u8], prazo: u64) -> Result<Registro, WebError> {
    loop {
        match rx.pop(buf) {
            Ok(Some((DADOS, n))) => return Ok(Registro::Dados(n)),
            Ok(Some((EVENTO, 2))) => return Ok(Registro::Evento(buf[0], buf[1])),
            Ok(Some(_)) => {}
            Ok(None) if ostd::time::now_ns() < prazo => {
                ostd::time::sleep(Duration::from_millis(2));
            }
            Ok(None) => return Err(WebError::Timeout),
            Err(_) => return Err(WebError::Connect),
        }
    }
}

impl Rede for Tlsd<'_> {
    fn troca(
        &mut self,
        url: &Url,
        pedido: &[u8],
        resposta: &mut ohttp::Response<&mut [u8], &mut [u8]>,
        prazo: u64,
    ) -> Result<(), WebError> {
        let io = |_| WebError::Connect;
        let mut caps = Caps::default();
        let net_ep = caps.guarda(liga(self.s, b"optimus.net.Socket@1").ok_or(WebError::Connect)?);
        let tls_ep = caps.guarda(liga(self.s, b"optimus.net.Tls@1").ok_or(WebError::Connect)?);
        espera_dns(self.s, net_ep, prazo);
        let tls = TlsCliente { ep: tls_ep, prazo };
        let len = ostd::ring::object_bytes(RING_BYTES);
        let rx_obj =
            caps.guarda(ostd::cap::create(self.quota, ObjectType::MemoryObject, len).map_err(io)?);
        let ntfy =
            caps.guarda(ostd::cap::create(self.quota, ObjectType::Notification, 0).map_err(io)?);
        let mut rx = Consumer::create(rx_obj, RX_VA, RING_BYTES, RX_KIND, ntfy)
            .map_err(|_| WebError::Connect)?;
        let rw = Rights::MAP | Rights::READ | Rights::WRITE;
        // O `tlsd` fica com as três: abre o socket pelo endpoint deste
        // processo, e o `netd` aplica a política dele.
        let rx_rw = ostd::cap::mint(rx_obj, rw, 0, None).map_err(io)?;
        let wake = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).map_err(io)?;
        let net = ostd::cap::mint(net_ep, Rights::SEND | Rights::GRANT, 0, None).map_err(io)?;
        let id = tls
            .open(
                &mut self.s.buffer,
                net,
                rx_rw,
                wake,
                0,
                url.port,
                &url.host,
                pin(&url.host),
            )
            .map_err(io)?
            .map_err(recusa)?;
        let r = conversa(
            self.s, &tls, id, &mut rx, pedido, resposta, prazo, &mut caps,
        );
        let _ = tls.close(&mut self.s.buffer, id);
        r
    }
}

#[allow(clippy::too_many_arguments, reason = "as peças de uma conexão aberta")]
fn conversa(
    s: &mut Session,
    tls: &TlsCliente,
    id: u32,
    rx: &mut Consumer,
    pedido: &[u8],
    resposta: &mut ohttp::Response<&mut [u8], &mut [u8]>,
    prazo: u64,
    caps: &mut Caps,
) -> Result<(), WebError> {
    let buf = &mut s.buffer;
    let tx_obj = tls.tx_ring(buf, id).map_err(|_| WebError::Connect)?;
    let tx_obj = caps.guarda(tx_obj.map_err(recusa)?);
    let tx_sig = tls.tx_signal(buf, id).map_err(|_| WebError::Connect)?;
    let tx_sig = caps.guarda(tx_sig.map_err(recusa)?);
    let mut tx =
        Producer::open(tx_obj, TX_VA, RING_BYTES, tx_sig, 1).map_err(|_| WebError::Connect)?;
    let mut b = [0u8; 4096];
    match registro(rx, &mut b, prazo)? {
        Registro::Evento(CONECTOU, _) => {}
        Registro::Evento(FALHOU, motivo) => return Err(falha(motivo)),
        _ => return Err(WebError::Connect),
    }
    for pedaco in pedido.chunks(MAX_DADOS) {
        while !tx.fits(pedaco.len()) {
            if ostd::time::now_ns() >= prazo {
                return Err(WebError::Timeout);
            }
            ostd::time::sleep(Duration::from_millis(2));
        }
        tx.push(DADOS, pedaco).map_err(|_| WebError::Connect)?;
    }
    loop {
        match registro(rx, &mut b, prazo)? {
            Registro::Dados(n) => {
                if resposta.push(&b[..n]).map_err(erro_http)? {
                    return Ok(());
                }
            }
            // Só o fim limpo termina um corpo sem tamanho.
            Registro::Evento(FECHOU, _) => return resposta.eof().map_err(erro_http),
            Registro::Evento(FALHOU, _) => return Err(WebError::Connect),
            Registro::Evento(..) => {}
        }
    }
}
