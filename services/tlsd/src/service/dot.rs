//! O enlace `DoT` do `tlsd` (T-730; ADR 0076): a sessão TLS com o servidor de
//! DNS que o `netd.dns` configura, entregue ao `netd` por dois anéis.
//!
//! O `tlsd` é um cano: leva os bytes das consultas (o `netd` já pôs o prefixo
//! de 2 bytes de tamanho, RFC 7858) para a sessão e os da resposta de volta,
//! sem ler DNS. Quem chama é sempre o `tlsd`: ele acha o `netd` pelo
//! `svcmgr`, lê o servidor (`dns_upstream`, `dns_name`, `dns_pin`), abre a
//! sessão pelo caminho normal e só então oferece o enlace (`attach_dns`). Se a
//! sessão cai, ou o `netd` pede (evento no anel de consultas) ou morre, refaz
//! tudo com espera crescente de 1 a 30 s. O `netd` nunca chama o `tlsd`.

use ostd::boxed::Box;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use otls::client::OcspPolicy;
use otls::session::{App, Broken, Params, Session};
use ox509::verify::ServerName;

use super::{
    MAX_CONNS, PROTO_TCP, RW, Tls, VA_APP_RX, VA_APP_TX, VA_BASE, VA_NET_RX, VA_NET_TX, VA_STRIDE,
    grant,
};
use crate::conn::{Held, NetSide, RING_BYTES, WAKE_BIT};
use crate::socket_cliente::{SocketCliente, SocketError};

/// A vaga de mapeamento do enlace, fora das dos clientes.
const SLOT: usize = MAX_CONNS;
/// `kind` do anel de consultas, que o `tlsd` cria (ADR 0036).
const QUERIES_KIND: u16 = 0x0E22;
/// `kind` do anel de recepção do socket do `netd`.
const NET_RX_KIND: u16 = 0x0E20;
/// Espera entre as tentativas de achar o `netd`, e a de depois de uma queda.
const FIND_NS: u64 = 1_000_000_000;
const BACKOFF_MAX_NS: u64 = 30_000_000_000;
/// De quanto em quanto tempo se confere que o `netd` ainda responde, e o
/// prazo de cada chamada ao `svcmgr` na busca.
const PROBE_NS: u64 = 2_000_000_000;
const CALL_NS: u64 = 200_000_000;
/// Evento no anel de respostas: sessão viva (1), fechada (2) ou falha (3).
const KIND_EVENT: u16 = 2;

/// O enlace e quando tentar de novo.
pub struct Dot {
    link: Option<Link>,
    next_try: u64,
    backoff: u64,
    /// O log de espera sai uma vez por vez que falta algo.
    waiting: bool,
}

impl Dot {
    pub const fn new() -> Self {
        Self {
            link: None,
            next_try: 0,
            backoff: FIND_NS,
            waiting: false,
        }
    }

    /// A sessão ainda faz o handshake ou espera o `attach_dns`: a volta do
    /// laço fica curta. Com o enlace no ar e parado, vale o prazo longo; o
    /// que passa pelo enlace deixa o laço ocupado.
    pub const fn active(&self) -> bool {
        matches!(&self.link, Some(l) if !l.attached)
    }
}

/// O lado do `netd` visto pela sessão: nada chega ao `netd` antes do
/// `attach_dns`, e antes dele os eventos da sessão ficam aqui.
pub struct DnsApp {
    /// Consultas do `netd` (o `tlsd` cria e consome).
    tx: Consumer,
    /// Respostas para o `netd` (o `netd` cria; só existe depois do `attach`).
    rx: Option<Producer>,
    /// A sessão terminou o handshake.
    connected: bool,
    /// O `netd` pediu para refazer a sessão.
    reset: bool,
}

impl App for DnsApp {
    fn pop(&mut self, buf: &mut [u8]) -> Result<Option<(u16, usize)>, Broken> {
        match self.tx.pop(buf) {
            Ok(Some((KIND_EVENT, _))) => {
                self.reset = true;
                Ok(None)
            }
            Ok(other) => Ok(other),
            Err(_) => Err(Broken),
        }
    }

    fn fits(&mut self, len: usize) -> bool {
        self.rx.as_mut().is_some_and(|r| r.fits(len))
    }

    fn push(&mut self, kind: u16, data: &[u8]) -> bool {
        match self.rx.as_mut() {
            Some(r) => r.fits(data.len()) && r.push(kind, data).is_ok(),
            // Antes do `attach` o `netd` não ouve: o evento de "conectou" só
            // diz ao `tlsd` que é hora do `attach`; o de erro, que acabou.
            None if kind == KIND_EVENT => {
                self.connected |= data.first() == Some(&1);
                true
            }
            None => false,
        }
    }
}

struct Link {
    /// O endpoint do `netd` e o socket TCP da sessão.
    ep: Handle,
    sock: u32,
    sess: Box<Session>,
    net: NetSide,
    app: DnsApp,
    q_obj: Handle,
    attached: bool,
    base: u64,
    next_probe: u64,
    /// Por último: as capabilities só saem depois dos mapeamentos.
    held: Held,
}

impl Tls<'_> {
    /// Anda o enlace; `true` se fez algo.
    pub(super) fn dot_step(&mut self, now: u64) -> bool {
        let Some(mut l) = self.dot.link.take() else {
            if now >= self.dot.next_try {
                self.dot_start(now);
            }
            return false;
        };
        let mut busy = l.sess.step(now, &mut l.net, &mut l.app);
        if l.app.connected && !l.attached {
            busy = true;
            match self.dot_attach(&mut l) {
                Ok(()) => {
                    l.attached = true;
                    self.dot.backoff = FIND_NS;
                    ostd::debug::print("tlsd: dns: enlace seguro oferecido ao netd");
                }
                Err(why) => {
                    ostd::debug::print_fmt(format_args!("tlsd: dns: attach_dns falhou ({why})"));
                    l.sess.close(&mut l.net);
                }
            }
        }
        if l.app.reset {
            l.app.reset = false;
            l.sess.close(&mut l.net);
        }
        // O `netd` morreu? A chamada falha com `PeerClosed`.
        if now >= l.next_probe {
            l.next_probe = now.saturating_add(PROBE_NS);
            let cli = SocketCliente::new(l.ep);
            if cli.dns_upstream(&mut self.s.buffer).is_err() {
                ostd::debug::print("tlsd: dns: o netd não responde, refazendo o enlace");
                l.sess.close(&mut l.net);
                // Sem o `netd` não há a quem avisar: acaba já.
                self.dot_end(l, now, false);
                return true;
            }
        }
        if l.sess.is_done() {
            self.dot_end(l, now, true);
            return true;
        }
        self.dot.link = Some(l);
        busy
    }

    /// A sessão acabou: solta o socket, os anéis e agenda a próxima.
    fn dot_end(&mut self, l: Link, now: u64, tell_netd: bool) {
        if l.sess.code() != 0 {
            ostd::debug::print_fmt(format_args!(
                "tlsd: dns: sessão com o servidor falhou: {:?}, código {} na fase {:?} ({})",
                l.sess.error(),
                l.sess.code(),
                l.sess.failed_in(),
                l.sess.why()
            ));
        } else {
            ostd::debug::print("tlsd: dns: sessão com o servidor encerrada");
        }
        if tell_netd {
            let cli = SocketCliente::new(l.ep);
            let _ = cli.close(&mut self.s.buffer, l.sock);
        }
        drop(l);
        self.dot.next_try = now.saturating_add(self.dot.backoff);
        self.dot.backoff = self.dot.backoff.saturating_mul(2).min(BACKOFF_MAX_NS);
    }

    fn dot_start(&mut self, now: u64) {
        self.dot.next_try = now.saturating_add(FIND_NS);
        match self.dot_open(now) {
            Ok(l) => {
                self.dot.waiting = false;
                self.dot.link = Some(l);
            }
            Err(why) => {
                if !self.dot.waiting {
                    ostd::debug::print_fmt(format_args!("tlsd: dns: sem enlace ({why})"));
                }
                self.dot.waiting = true;
            }
        }
    }

    /// Acha o `netd`, lê o servidor e abre a sessão (ainda sem `attach`).
    fn dot_open(&mut self, now: u64) -> Result<Link, &'static str> {
        let iid = crate::interface_id(b"optimus.net.Socket");
        let Ok(Ok(ep)) = self
            .s
            .connect_svc_until(iid, 0, now.saturating_add(CALL_NS))
        else {
            return Err("o netd ainda não subiu");
        };
        let mut held = Held::default();
        held.add(ep);
        let cli = SocketCliente::new(ep);
        let buf = &mut self.s.buffer;
        let up = match cli.dns_upstream(buf) {
            Ok(Ok(u)) => u,
            Ok(Err(SocketError::NoRoute)) => return Err("sem servidor DoT no netd.dns"),
            Ok(Err(_)) => return Err("o netd negou o enlace"),
            Err(_) => return Err("o netd não respondeu"),
        };
        let (ip, port) = (up.ip, up.port);
        let mut name = [0u8; 63];
        let name_len = match cli.dns_name(buf) {
            Ok(Ok(b)) => {
                name[..b.as_slice().len()].copy_from_slice(b.as_slice());
                b.as_slice().len()
            }
            _ => return Err("o netd não deu o nome do servidor"),
        };
        let pin = match cli.dns_pin(buf) {
            Ok(Ok(b)) if b.as_slice().len() == 32 => {
                let mut p = [0u8; 32];
                p.copy_from_slice(b.as_slice());
                Some(p)
            }
            Ok(Ok(b)) if b.as_slice().is_empty() => None,
            _ => return Err("o netd não deu o pin do servidor"),
        };
        let name = core::str::from_utf8(&name[..name_len]).map_err(|_| "nome do servidor")?;
        // Sem `pin` a cadeia vale pela hora de parede.
        let wall = if pin.is_some() {
            0
        } else {
            self.wall_secs().map_err(|_| "relógio sem sincronia")?
        };
        let ip_bytes = ip.to_be_bytes();
        let server = if name.is_empty() {
            ServerName::Ip(&ip_bytes)
        } else {
            ServerName::Dns(name)
        };
        let base = VA_BASE + VA_STRIDE * SLOT as u64;
        // O anel de recepção do socket: o `tlsd` cria e consome.
        let nrx_obj = ostd::cap::create(
            self.quota,
            ObjectType::MemoryObject,
            ostd::ring::object_bytes(RING_BYTES),
        )
        .map_err(|_| "sem memória")?;
        held.add(nrx_obj);
        let nrx = Consumer::create(
            nrx_obj,
            base + VA_NET_RX,
            RING_BYTES,
            NET_RX_KIND,
            self.ntfy,
        )
        .map_err(|_| "anel de recepção")?;
        let nrx_rw = grant(nrx_obj, RW).map_err(|_| "sem memória")?;
        let nwake = grant(self.ntfy, Rights::SIGNAL).map_err(|_| "sem memória")?;
        let raw = |v: u64| Handle::from_raw(u32::try_from(v).unwrap_or(0));
        let buf = &mut self.s.buffer;
        let Ok(Ok(sock)) = cli.open(buf, PROTO_TCP, raw(nrx_rw), raw(nwake)) else {
            return Err("o netd recusou o socket");
        };
        let r = self.dot_open_rest(
            &cli,
            sock,
            base,
            (ip, port),
            server,
            pin,
            wall,
            nrx,
            held,
            ep,
        );
        if r.is_err() {
            let _ = cli.close(&mut self.s.buffer, sock);
        }
        r
    }

    #[allow(clippy::too_many_arguments, reason = "as peças do enlace")]
    fn dot_open_rest(
        &mut self,
        cli: &SocketCliente,
        sock: u32,
        base: u64,
        (ip, port): (u32, u16),
        server: ServerName<'_>,
        pin: Option<[u8; 32]>,
        wall: i64,
        nrx: Consumer,
        mut held: Held,
        ep: Handle,
    ) -> Result<Link, &'static str> {
        let buf = &mut self.s.buffer;
        let ntx_obj = cli
            .tx_ring(buf, sock)
            .ok()
            .and_then(Result::ok)
            .ok_or("tx_ring")?;
        held.add(ntx_obj);
        let ntx_sig = cli
            .tx_signal(buf, sock)
            .ok()
            .and_then(Result::ok)
            .ok_or("tx_signal")?;
        held.add(ntx_sig);
        let ntx = Producer::open(ntx_obj, base + VA_NET_TX, RING_BYTES, ntx_sig, WAKE_BIT)
            .map_err(|_| "anel de transmissão")?;
        // A regra `dns=upstream` só deixa conectar ao servidor configurado.
        match cli.connect(buf, sock, ip, port) {
            Ok(Ok(())) => {}
            _ => return Err("o netd recusou o destino"),
        }
        // O anel de consultas: o `tlsd` cria e consome; o `netd` o recebe no
        // `attach_dns`.
        let q_obj = ostd::cap::create(
            self.quota,
            ObjectType::MemoryObject,
            ostd::ring::object_bytes(RING_BYTES),
        )
        .map_err(|_| "sem memória")?;
        held.add(q_obj);
        let q = Consumer::create(q_obj, base + VA_APP_TX, RING_BYTES, QUERIES_KIND, self.ntfy)
            .map_err(|_| "anel de consultas")?;
        let mut failed = false;
        let mut rng = |b: &mut [u8]| {
            if ostd::rand::secure_fill(b).is_err() {
                failed = true;
            }
        };
        let params = Params {
            name: server,
            anchors: self.anchors,
            now: wall,
            pin,
            ocsp: OcspPolicy::Opportunistic,
        };
        let sess = Session::new(&params, ostd::time::now_ns(), &mut rng);
        if failed {
            return Err("sem entropia");
        }
        Ok(Link {
            ep,
            sock,
            sess: Box::new(sess),
            net: NetSide { rx: nrx, tx: ntx },
            app: DnsApp {
                tx: q,
                rx: None,
                connected: false,
                reset: false,
            },
            q_obj,
            attached: false,
            base,
            next_probe: ostd::time::now_ns().saturating_add(PROBE_NS),
            held,
        })
    }

    /// A sessão subiu: oferece o enlace ao `netd` e abre o anel de respostas
    /// que ele cria.
    fn dot_attach(&mut self, l: &mut Link) -> Result<(), &'static str> {
        let cli = SocketCliente::new(l.ep);
        let raw = |v: u64| Handle::from_raw(u32::try_from(v).unwrap_or(0));
        let q = grant(l.q_obj, RW).map_err(|_| "sem memória")?;
        let wake = grant(self.ntfy, Rights::SIGNAL).map_err(|_| "sem memória")?;
        let buf = &mut self.s.buffer;
        let Ok(Ok(id)) = cli.attach_dns(buf, raw(q), raw(wake)) else {
            return Err("o netd recusou");
        };
        let r_obj = cli
            .dns_ring(buf, id)
            .ok()
            .and_then(Result::ok)
            .ok_or("dns_ring")?;
        l.held.add(r_obj);
        let r_sig = cli
            .dns_signal(buf, id)
            .ok()
            .and_then(Result::ok)
            .ok_or("dns_signal")?;
        l.held.add(r_sig);
        l.app.rx = Some(
            Producer::open(r_obj, l.base + VA_APP_RX, RING_BYTES, r_sig, WAKE_BIT)
                .map_err(|_| "anel de respostas")?,
        );
        Ok(())
    }
}
