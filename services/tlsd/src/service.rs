//! O laço do `tlsd` (ADR 0070): atende `optimus.net.Tls@1` e anda as sessões
//! entre as chamadas. Um laço só, como o `netd` e o `storaged` (ADR 0060): a
//! cada volta anda todas as sessões e bloqueia em `recv` com prazo curto, que
//! é o que dorme.

use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::svc::Session as Svc;
use ostd::vec::Vec;
use otls::client::OcspPolicy;
use otls::session::{Params, Session, parse_pin};
use ox509::verify::{Anchors, ServerName};

mod dot;

use crate::conn::{AppSide, Conn, Held, NetSide, RING_BYTES, WAKE_BIT};
use crate::socket_cliente::{SocketCliente, SocketError};
use crate::tls_servidor::{Contexto, Entrada, ID_TLS, Tls as TlsApi, TlsError, despacha_tls};

/// Conexões ao mesmo tempo, e as de cada cliente.
/// Quanto uma conexão acabada espera o cliente ler os eventos e fechar.
const LINGER_NS: u64 = 30_000_000_000;
const MAX_CONNS: usize = 4;
const MAX_PER_CLIENT: usize = 2;
/// Prazo de cada volta: curto com sessão ativa, longo sem.
const BUSY_NS: u64 = 5_000_000;
const IDLE_NS: u64 = 20_000_000;
/// Quanto esperar o `timed`.
const CLOCK_NS: u64 = 200_000_000;
/// Onde os anéis ficam mapeados: uma janela de 64 KiB por vaga.
const VA_BASE: u64 = 0x40_0000_0000;
const VA_STRIDE: u64 = 0x1_0000;
const VA_NET_RX: u64 = 0;
const VA_NET_TX: u64 = 0x4000;
const VA_APP_TX: u64 = 0x8000;
const VA_APP_RX: u64 = 0xC000;
/// `kind` dos anéis que o `tlsd` cria (ADR 0036).
const NET_RX_KIND: u16 = 0x0E20;
const APP_TX_KIND: u16 = 0x0E21;
/// Protocolo TCP do `socket.oidl`.
const PROTO_TCP: u8 = 1;
const RW: Rights = Rights::MAP.union(Rights::READ).union(Rights::WRITE);

/// O serviço.
pub struct Tls<'a> {
    s: &'a mut Svc,
    quota: Handle,
    ntfy: Handle,
    ep: Handle,
    reply: Handle,
    clock: Option<Handle>,
    anchors: Anchors<'static>,
    conns: Vec<Conn>,
    next_id: u32,
    /// O enlace do DNS seguro com o `netd` (T-730; ADR 0076).
    dot: dot::Dot,
}

const fn wire(e: SocketError) -> TlsError {
    match e {
        SocketError::Denied => TlsError::Denied,
        SocketError::Limit => TlsError::Limit,
        SocketError::Quota => TlsError::Quota,
        SocketError::BadRequest => TlsError::BadRequest,
        SocketError::NoRoute => TlsError::NoRoute,
        _ => TlsError::Busy,
    }
}

fn is(h: Handle, ty: ObjectType, rights: Rights) -> bool {
    ostd::cap::info(h).is_ok_and(|i| i.object_type == ty && i.rights.contains(rights))
}

fn grant(h: Handle, rights: Rights) -> Result<u64, TlsError> {
    ostd::cap::mint(h, rights, 0, None)
        .map(|c| u64::from(c.raw()))
        .map_err(|_| TlsError::Quota)
}

impl<'a> Tls<'a> {
    /// Junta as partes. `ep` é o endpoint provido (`Tls@1`).
    pub fn new(
        s: &'a mut Svc,
        quota: Handle,
        ep: Handle,
        clock: Option<Handle>,
        anchors: Anchors<'static>,
    ) -> Result<Self, Error> {
        let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
        let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0)?;
        Ok(Self {
            s,
            quota,
            ntfy,
            ep,
            reply,
            clock,
            anchors,
            conns: Vec::new(),
            next_id: 1,
            dot: dot::Dot::new(),
        })
    }

    /// Avisa o `svcmgr` que a partida acabou.
    pub fn ready(&mut self) {
        if self.s.ready().is_ok() {
            ostd::debug::print("tlsd: pronto");
        }
    }

    /// Roda até um erro do kernel, que devolve.
    pub fn run(&mut self) -> Error {
        loop {
            let busy = self.turn();
            let wait = if busy || !self.conns.is_empty() || self.dot.active() {
                BUSY_NS
            } else {
                IDLE_NS
            };
            let deadline = ostd::time::now_ns().saturating_add(wait);
            match ipc::recv(self.ep, self.reply, deadline) {
                Ok(rec) => self.serve(&rec),
                Err(Error::TimedOut | Error::PeerClosed) => {}
                Err(e) => return e,
            }
        }
    }

    /// Anda todas as sessões; solta as que acabaram.
    fn turn(&mut self) -> bool {
        let now = ostd::time::now_ns();
        let mut busy = self.dot_step(now);
        let mut i = 0;
        while i < self.conns.len() {
            let c = &mut self.conns[i];
            busy |= c.sess.step(now, &mut c.net, &mut c.app);
            if c.sess.is_done() {
                let ended = *c.ended_at.get_or_insert(now);
                if ended == now {
                    if c.sess.code() != 0 {
                        // O motivo detalhado fica no log; o cliente só viu o código.
                        ostd::debug::print_fmt(format_args!(
                            "tlsd: conexão {} falhou: {:?}, código {} na fase {:?} ({})",
                            c.id,
                            c.sess.error(),
                            c.sess.code(),
                            c.sess.failed_in(),
                            c.sess.why()
                        ));
                    }
                    let cli = SocketCliente::new(c.net_ep);
                    let _ = cli.close(&mut self.s.buffer, c.net_sock);
                }
                if c.closed || now.saturating_sub(ended) > LINGER_NS {
                    let c = self.conns.swap_remove(i);
                    ostd::debug::print_fmt(format_args!("tlsd: conexão {} encerrada", c.id));
                    continue;
                }
            }
            i += 1;
        }
        busy
    }

    /// Atende uma chamada e responde pelo `reply`.
    fn serve(&mut self, rec: &ipc::Received) {
        let mut caps = [0u64; 4];
        let ncaps = usize::from(rec.msg.info.caps).min(caps.len());
        for (dst, src) in caps
            .iter_mut()
            .zip(self.s.buffer.get().caps.iter())
            .take(ncaps)
        {
            *dst = u64::from(*src);
        }
        let mut corpo = [0u8; 400];
        let mut saida = [0u8; 16];
        let mut caps_out = [0u64; 1];
        let built = match ipc::copia(&mut self.s.buffer, &rec.msg, &mut corpo) {
            Ok(n) => {
                let label = rec.msg.label;
                let despacho = if (label >> 32) as u32 == ID_TLS {
                    let e = Entrada {
                        rotulo: label,
                        badge: rec.badge,
                        corpo: &corpo[..n],
                        caps: &caps[..ncaps],
                    };
                    despacha_tls(self, 0, &e, &mut saida, &mut caps_out)
                        .map(|d| (d.rotulo, d.corpo, d.caps))
                } else {
                    None
                };
                if let Some((rotulo, len, ncap)) = despacho {
                    ipc::monta(&mut self.s.buffer, rotulo, &saida[..len]).map(|mut m| {
                        if ncap == 1 {
                            self.s.buffer.get().caps[0] = u32::try_from(caps_out[0]).unwrap_or(0);
                            m.info.caps = 1;
                        }
                        m
                    })
                } else {
                    // Chamada que não é do contrato: o que veio de
                    // capabilities não fica aqui.
                    for h in &caps[..ncaps] {
                        let _ = ostd::cap::delete(Handle::from_raw(u32::try_from(*h).unwrap_or(0)));
                    }
                    Ok(Message::new(osvc::REPLY_BAD_MESSAGE, &[]))
                }
            }
            Err(_) => Ok(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
        };
        if let Ok(m) = built {
            let _ = ipc::send(self.reply, &m, 0);
            if m.info.caps == 1 {
                // A cópia que foi na resposta já é do cliente; a daqui sai.
                let _ =
                    ostd::cap::delete(Handle::from_raw(u32::try_from(caps_out[0]).unwrap_or(0)));
            }
        }
    }

    /// Hora de parede do `timed`, em segundos, sincronizada ou não: o `timed`
    /// só entrega a que passa do piso da imagem (ADR 0095, item 2).
    fn wall_secs(&mut self) -> Result<i64, TlsError> {
        let clock = self.clock.ok_or(TlsError::ClockUnsynced)?;
        let label = u64::from(crate::interface_id(b"optimus.time.Clock")) << 32;
        let deadline = ostd::time::now_ns().saturating_add(CLOCK_NS);
        let r =
            ipc::call(clock, &Message::new(label, &[]), deadline).map_err(|_| TlsError::Busy)?;
        match (r.msg.label, r.msg.payload()) {
            (osvc::REPLY_OK, &[unix_ns, ..]) => Ok(unix_ns.cast_signed().div_euclid(1_000_000_000)),
            // `Unavailable`: sem RTC, ou com ele abaixo do piso.
            (osvc::REPLY_ERR, _) => Err(TlsError::ClockUnsynced),
            _ => Err(TlsError::Busy),
        }
    }

    fn free_slot(&self) -> Option<usize> {
        (0..MAX_CONNS).find(|s| !self.conns.iter().any(|c| c.slot == *s))
    }

    fn find(&mut self, badge: u64, id: u32) -> Option<&mut Conn> {
        self.conns
            .iter_mut()
            .find(|c| c.id == id && c.badge == badge)
    }

    /// Cria a conexão; o que falhar no meio solta as capabilities de `held`.
    #[allow(clippy::too_many_arguments, reason = "o contrato `Tls.open`")]
    fn open_inner(
        &mut self,
        badge: u64,
        (net, rx, wake): (Handle, Handle, Handle),
        ip: u32,
        port: u16,
        name: &str,
        pin: &str,
        held: &mut Held,
    ) -> Result<Conn, TlsError> {
        if !is(net, ObjectType::Endpoint, Rights::SEND | Rights::GRANT)
            || !is(rx, ObjectType::MemoryObject, RW)
            || !is(wake, ObjectType::Notification, Rights::SIGNAL)
        {
            return Err(TlsError::BadRequest);
        }
        let pin = if pin.is_empty() {
            None
        } else {
            Some(parse_pin(pin).ok_or(TlsError::BadRequest)?)
        };
        if self.conns.len() >= MAX_CONNS
            || self.conns.iter().filter(|c| c.badge == badge).count() >= MAX_PER_CLIENT
        {
            return Err(TlsError::Limit);
        }
        let slot = self.free_slot().ok_or(TlsError::Limit)?;
        // Sem `pin` a cadeia vale pela hora: sem hora válida, não abre
        // (falha fechada, ADR 0070, item 9). Com `pin` o relógio não conta.
        let now = if pin.is_some() { 0 } else { self.wall_secs()? };
        let ip_bytes = ip.to_be_bytes();
        let server = if name.is_empty() {
            ServerName::Ip(&ip_bytes)
        } else {
            ServerName::Dns(name)
        };
        let base = VA_BASE + VA_STRIDE * slot as u64;
        // Os anéis com o `netd`: o `tlsd` cria o de recepção e entrega a ele.
        let nrx_obj = ostd::cap::create(
            self.quota,
            ObjectType::MemoryObject,
            ostd::ring::object_bytes(RING_BYTES),
        )
        .map_err(|_| TlsError::Quota)?;
        held.add(nrx_obj);
        let nrx = Consumer::create(
            nrx_obj,
            base + VA_NET_RX,
            RING_BYTES,
            NET_RX_KIND,
            self.ntfy,
        )
        .map_err(|_| TlsError::Busy)?;
        let nrx_rw = grant(nrx_obj, RW)?;
        let nwake = grant(self.ntfy, Rights::SIGNAL)?;
        let cli = SocketCliente::new(net);
        // O socket é do cliente; o `netd` o solta se este `tlsd` morrer
        // (ADR 0080).
        let holder = self.s.badge().map_err(|_| TlsError::Busy)?;
        let sock = match cli.open_for(
            &mut self.s.buffer,
            PROTO_TCP,
            Handle::from_raw(u32::try_from(nrx_rw).unwrap_or(0)),
            Handle::from_raw(u32::try_from(nwake).unwrap_or(0)),
            holder,
        ) {
            Ok(Ok(id)) => id,
            Ok(Err(e)) => return Err(wire(e)),
            Err(_) => return Err(TlsError::Busy),
        };
        // Daqui em diante o socket existe no `netd`: fecha se algo falhar.
        let r = self.open_rest(
            &cli,
            sock,
            base,
            (rx, wake),
            (ip, port),
            server,
            pin,
            now,
            held,
            nrx,
        );
        match r {
            Ok((sess, net_side, app_side, app_tx_obj)) => {
                let id = self.next_id;
                self.next_id = self.next_id.wrapping_add(1).max(1);
                Ok(Conn {
                    id,
                    slot,
                    badge,
                    net_ep: net,
                    net_sock: sock,
                    app_tx_obj,
                    ended_at: None,
                    closed: false,
                    sess,
                    net: net_side,
                    app: app_side,
                    _held: core::mem::take(held),
                })
            }
            Err(e) => {
                let _ = cli.close(&mut self.s.buffer, sock);
                Err(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments, reason = "o contrato `Tls.open`")]
    #[allow(clippy::type_complexity, reason = "as quatro peças da conexão")]
    fn open_rest(
        &mut self,
        cli: &SocketCliente,
        sock: u32,
        base: u64,
        (rx, wake): (Handle, Handle),
        (ip, port): (u32, u16),
        server: ServerName<'_>,
        pin: Option<[u8; 32]>,
        now: i64,
        held: &mut Held,
        nrx: Consumer,
    ) -> Result<(ostd::boxed::Box<Session>, NetSide, AppSide, Handle), TlsError> {
        let buf = &mut self.s.buffer;
        let io = |e: Error| {
            ostd::debug::print_fmt(format_args!("tlsd: chamada ao netd falhou: {e:?}"));
            TlsError::Busy
        };
        let ntx_obj = cli.tx_ring(buf, sock).map_err(io)?.map_err(wire)?;
        held.add(ntx_obj);
        let ntx_sig = cli.tx_signal(buf, sock).map_err(io)?.map_err(wire)?;
        held.add(ntx_sig);
        let ntx = Producer::open(ntx_obj, base + VA_NET_TX, RING_BYTES, ntx_sig, WAKE_BIT)
            .map_err(|_| TlsError::Busy)?;
        // A política `NetAccess` do cliente vale aqui: o `netd` confere o
        // destino pelo badge do endpoint dele. Sem endereço, o nome é o
        // destino: o `netd` o resolve e barra o *DNS rebinding* (T-852).
        if ip == 0 {
            let ServerName::Dns(host) = server else {
                return Err(TlsError::BadRequest);
            };
            cli.connect_name(buf, sock, host, port)
                .map_err(io)?
                .map_err(wire)?;
        } else {
            cli.connect(buf, sock, ip, port)
                .map_err(io)?
                .map_err(wire)?;
        }
        // Os anéis com o cliente.
        let arx = Producer::open(rx, base + VA_APP_RX, RING_BYTES, wake, WAKE_BIT)
            .map_err(|_| TlsError::BadRequest)?;
        let atx_obj = ostd::cap::create(
            self.quota,
            ObjectType::MemoryObject,
            ostd::ring::object_bytes(RING_BYTES),
        )
        .map_err(|_| TlsError::Quota)?;
        held.add(atx_obj);
        let atx = Consumer::create(
            atx_obj,
            base + VA_APP_TX,
            RING_BYTES,
            APP_TX_KIND,
            self.ntfy,
        )
        .map_err(|_| TlsError::Busy)?;
        let mut failed = false;
        let mut rng = |b: &mut [u8]| {
            if ostd::rand::secure_fill(b).is_err() {
                failed = true;
            }
        };
        let params = Params {
            name: server,
            anchors: self.anchors,
            now,
            pin,
            ocsp: OcspPolicy::Opportunistic,
        };
        let sess = Session::new(&params, ostd::time::now_ns(), &mut rng);
        if failed {
            return Err(TlsError::Busy);
        }
        Ok((
            ostd::boxed::Box::new(sess),
            NetSide { rx: nrx, tx: ntx },
            AppSide { tx: atx, rx: arx },
            atx_obj,
        ))
    }
}

impl TlsApi for Tls<'_> {
    fn open(
        &mut self,
        ctx: &Contexto,
        net: u64,
        rx: u64,
        wake: u64,
        ip: u32,
        port: u16,
        name: &str,
        pin: &str,
    ) -> Result<u32, TlsError> {
        let raw = |v: u64| u32::try_from(v).map(Handle::from_raw);
        let (Ok(net), Ok(rx), Ok(wake)) = (raw(net), raw(rx), raw(wake)) else {
            return Err(TlsError::BadRequest);
        };
        // Tudo o que o cliente entregou é daqui: sai se a abertura falhar,
        // fica com a conexão se der certo.
        let mut held = Held::default();
        held.add(net);
        held.add(rx);
        held.add(wake);
        let c = self.open_inner(ctx.badge, (net, rx, wake), ip, port, name, pin, &mut held)?;
        let id = c.id;
        ostd::debug::print_fmt(format_args!(
            "tlsd: conexão {id} aberta para o cliente {}",
            ctx.badge & 0xFFFF_FFFF
        ));
        self.conns.push(c);
        Ok(id)
    }

    fn tx_ring(&mut self, ctx: &Contexto, conn: u32) -> Result<u64, TlsError> {
        let obj = self
            .find(ctx.badge, conn)
            .ok_or(TlsError::BadRequest)?
            .app_tx_obj;
        grant(obj, RW)
    }

    fn tx_signal(&mut self, ctx: &Contexto, conn: u32) -> Result<u64, TlsError> {
        self.find(ctx.badge, conn).ok_or(TlsError::BadRequest)?;
        grant(self.ntfy, Rights::SIGNAL)
    }

    fn close(&mut self, ctx: &Contexto, conn: u32) -> Result<(), TlsError> {
        // Conexão que já acabou (e saiu daqui) também é "fechada".
        if let Some(c) = self.find(ctx.badge, conn) {
            c.sess.close(&mut c.net);
            c.closed = true;
        }
        Ok(())
    }
}
