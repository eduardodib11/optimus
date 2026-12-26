//! O serviço de sockets do `netd` (T-637; ADR 0068): serve `Socket` e
//! `Config` num endpoint só, entre as voltas da pilha. Cada chamada vem com o
//! badge do cliente (serviço e geração); a política dele (`NetAccess`) o
//! `netd` pede ao `svcmgr` na primeira chamada. Sem política, nada abre.
//!
//! O laço é um só (ADR 0060, como o `storaged`): a cada volta esvazia o anel
//! de recepção da placa, leva os dados dos sockets, dá a vez ao relógio da
//! pilha e bloqueia em `recv` com prazo curto, que é o que dorme.

use onet::dnscfg::DnsConfig;
use onet::policy::{Policy, Proto};
use onet::sock::{self, Audit, Table};
use onet::stack::{Stack, Upper};
use ostd::boxed::Box;
use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::svc::Session;
use ostd::vec::Vec;

use crate::dnslink::{AttachError, DnsLink};
use crate::netconfig_servidor::{
    self as cfg, Config, ConfigError, ID_CONFIG, NetStatus, despacha_config,
};
use crate::probe::Probes;
use crate::rings::SockRings;
use crate::socket_servidor::{DnsUpstream, ID_SOCKET, Socket, SocketError, despacha_socket};
use crate::{FRAME_KIND, LIVE_EVERY_NS, Nic, TxLink, interface_id};

/// Versão menor que o `netd` serve em `Socket@1` e `Config@1` (T-730; ADR
/// 0076; `Socket@1.2`, ADR 0080): o servidor gerado recusa o método de uma versão acima desta.
const MINOR_SOCKET: u16 = 2;
const MINOR_CONFIG: u16 = 1;

/// Prazo de cada volta: curto com socket aberto e movimento, mais longo
/// quando o socket está parado (uma conexão que espera resposta não pode
/// roubar a CPU de quem trabalha, sob TCG), e longo sem socket.
const BUSY_NS: u64 = 2_000_000;
const QUIET_NS: u64 = 10_000_000;
const IDLE_NS: u64 = 10_000_000;
/// Voltas sem quadro nem chamada até o prazo passar de `BUSY_NS` a `QUIET_NS`.
const QUIET_AFTER: u32 = 20;
/// De quanto em quanto tempo perguntar ao `svcmgr` se os clientes com
/// socket aberto ainda vivem, e o prazo da pergunta (o `svcmgr` ocupado não
/// para a pilha; a volta seguinte pergunta de novo).
const SWEEP_NS: u64 = 500_000_000;
const SWEEP_CALL_NS: u64 = 20_000_000;
/// Prazo da pergunta da hora ao `timed` (e ao `svcmgr`, para religar).
const CLOCK_NS: u64 = 100_000_000;
/// De quanto em quanto a hora guardada é perguntada de novo.
const CLOCK_REFRESH_NS: u64 = 60_000_000_000;

/// As decisões de política vão para o log do kernel, que o `logd` guarda
/// (ADR 0068, item 8): cliente, destino e motivo, nunca os dados.
struct Printer;

impl Audit for Printer {
    fn dnssec(&mut self, name: &[u8], verdict: &str) {
        // O motivo antes do nome: o log do kernel corta a linha em 64 bytes.
        ostd::debug::print_fmt(format_args!(
            "netd: dns: {verdict}: {}",
            core::str::from_utf8(name).unwrap_or("?")
        ));
    }

    fn decision(&mut self, client: u32, proto: Proto, ip: [u8; 4], port: u16, ok: bool, why: &str) {
        let p = match proto {
            Proto::Tcp => "tcp",
            Proto::Udp => "udp",
        };
        let v = if ok { "permitido" } else { "negado" };
        ostd::debug::print_fmt(format_args!(
            "netd: política: cliente {client} {p} {}.{}.{}.{}:{port} {v} ({why})",
            ip[0], ip[1], ip[2], ip[3]
        ));
    }

    fn name(&mut self, client: u32, proto: Proto, name: &[u8], port: u16, ok: bool, why: &str) {
        let p = match proto {
            Proto::Tcp => "tcp",
            Proto::Udp => "udp",
        };
        let v = if ok { "permitido" } else { "negado" };
        ostd::debug::print_fmt(format_args!(
            "netd: política: cliente {client} {p} nome {}:{port} {v} ({why})",
            core::str::from_utf8(name).unwrap_or("?")
        ));
    }

    fn listen(&mut self, client: u32, port: u16, ok: bool, why: &str) {
        let v = if ok { "permitido" } else { "negado" };
        ostd::debug::print_fmt(format_args!(
            "netd: firewall: cliente {client} listen tcp/{port} {v} ({why})"
        ));
    }

    fn accept(&mut self, client: u32, peer: ([u8; 4], u16), port: u16, ok: bool, why: &str) {
        let v = if ok { "aceita" } else { "recusada" };
        ostd::debug::print_fmt(format_args!(
            "netd: firewall: cliente {client} entrada {}.{}.{}.{}:{} em tcp/{port} {v} ({why})",
            peer.0[0], peer.0[1], peer.0[2], peer.0[3], peer.1
        ));
    }
}

/// Probes da imagem de teste e a tabela de sockets, juntas como quem recebe
/// UDP.
struct Both<'a> {
    probes: &'a mut Probes,
    table: &'a mut Table<SockRings>,
}

impl Upper for Both<'_> {
    fn udp(&mut self, src: [u8; 4], sport: u16, dport: u16, data: &[u8]) -> bool {
        self.probes.udp(src, sport, dport, data) || self.table.udp(src, sport, dport, data)
    }
}

/// A pilha, a placa e os sockets.
pub struct Net<'a> {
    s: &'a mut Session,
    nic: Nic,
    /// Na heap: a pilha tem uns 11 KiB e a pilha de 64 KiB do processo não
    /// aguenta as cópias de um valor desses entre as funções de partida.
    stack: Box<Stack>,
    /// Na heap, como a pilha: o `Net` passa por valor entre as funções de
    /// partida e a pilha de 64 KiB do processo não aguenta várias cópias.
    table: Box<Table<SockRings>>,
    probes: Box<Probes>,
    /// O enlace do DNS seguro (T-730; ADR 0076).
    dns: Box<DnsLink>,
    quota: Handle,
    ntfy: Handle,
    ep: Handle,
    reply: Handle,
    /// `optimus.time.Clock@1`, para as validades do DNSSEC (T-854).
    clock: Option<Handle>,
    /// Hora do `timed` menos o relógio monotônico, em ns.
    wall_offset: Option<u64>,
    /// Quando perguntar a hora de novo.
    next_clock: u64,
    /// Voltas seguidas sem quadro recebido nem chamada de cliente.
    quiet: u32,
    /// O driver de rede caiu e o `netd` tenta religar (T-731).
    down: bool,
    /// Quando verificar o driver (ou tentar religar) de novo.
    next_live: u64,
    /// Próxima conferência dos clientes vivos.
    sweep_at: u64,
}

const fn wire(e: sock::Error) -> SocketError {
    match e {
        sock::Error::Denied => SocketError::Denied,
        sock::Error::Limit => SocketError::Limit,
        sock::Error::Quota => SocketError::Quota,
        sock::Error::BadRequest => SocketError::BadRequest,
        sock::Error::NoRoute => SocketError::NoRoute,
        sock::Error::Busy => SocketError::Busy,
    }
}

fn random() -> u32 {
    let mut r = [0u8; 4];
    let _ = ostd::rand::secure_fill(&mut r);
    u32::from_le_bytes(r)
}

fn grant(h: Handle, rights: Rights) -> Result<u64, SocketError> {
    ostd::cap::mint(h, rights, 0, None)
        .map(|c| u64::from(c.raw()))
        .map_err(|_| SocketError::Quota)
}

impl<'a> Net<'a> {
    /// Pergunta a hora ao `timed`, em ns Unix. Serve a do RTC, mesmo sem
    /// sincronização: as assinaturas do DNSSEC valem por dias.
    fn ask_clock(&mut self) -> Option<u64> {
        let iface = interface_id(b"optimus.time.Clock");
        let deadline = ostd::time::now_ns().saturating_add(CLOCK_NS);
        let clock = match self.clock {
            Some(c) => c,
            None => self.s.connect_svc_until(iface, 0, deadline).ok()?.ok()?,
        };
        self.clock = Some(clock);
        let msg = Message::new(u64::from(iface) << 32, &[]);
        let unix = ipc::call(clock, &msg, deadline).ok().and_then(|r| {
            match (r.msg.label == osvc::REPLY_OK, r.msg.payload()) {
                (true, &[unix_ns, ..]) => Some(unix_ns),
                _ => None,
            }
        });
        if unix.is_none() {
            // O `timed` reiniciado revoga o endpoint: religa na próxima.
            let _ = ostd::cap::delete(clock);
            self.clock = None;
        }
        unix
    }

    /// Hora de parede em segundos: a do `timed` levada pelo relógio
    /// monotônico. Enquanto o `timed` não responde vale a última resposta,
    /// para uma falha dele não derrubar as resoluções em curso.
    fn wall_secs(&mut self) -> Option<u32> {
        let now = ostd::time::now_ns();
        if self.wall_offset.is_none() || now >= self.next_clock {
            if let Some(unix) = self.ask_clock() {
                self.wall_offset = Some(unix.saturating_sub(now));
            }
            self.next_clock = now.saturating_add(CLOCK_REFRESH_NS);
        }
        let unix = now.saturating_add(self.wall_offset?);
        u32::try_from(unix / 1_000_000_000).ok()
    }

    /// Junta as partes. `ep` é o endpoint provido (`Socket@1`).
    pub fn new(
        s: &'a mut Session,
        nic: Nic,
        quota: Handle,
        ntfy: Handle,
        ep: Handle,
        dns: DnsConfig,
    ) -> Result<Self, Error> {
        let reply = ostd::cap::create(quota, ObjectType::Reply, 0)?;
        let mut stack = Box::new(Stack::new(nic.mac));
        // O segredo do ISN do TCP e os `xid` do DHCP vêm do DRBG do kernel; o
        // endereço, a rota e o DNS, do servidor DHCP (T-633).
        let mut seed = [0u8; 16];
        let _ = ostd::rand::secure_fill(&mut seed);
        stack.seed(seed);
        stack.start_dhcp();
        stack.start_ipv6();
        let mut table = Box::new(Table::new());
        // O resolvedor só fala por DoT ou DoH: sem `netd.dns`, nada sai em claro.
        table.set_dns(dns.upstream.map(|d| (d.ip, d.port)), dns.plain);
        // Toda resposta passa pelo DNSSEC (T-854; ADR 0090, item 8).
        table.set_dnssec(dns.anchor);
        Ok(Self {
            s,
            nic,
            stack,
            table,
            probes: Box::new(Probes::new()),
            dns: Box::new(DnsLink::new(dns)),
            quota,
            ntfy,
            ep,
            reply,
            clock: None,
            wall_offset: None,
            next_clock: 0,
            quiet: 0,
            down: false,
            next_live: 0,
            sweep_at: 0,
        })
    }

    /// T-731 (ADR 0067, item 4): se o `svcmgr` reinicia o driver de rede, o
    /// anel de transmissão e o endpoint que o `netd` guarda morrem com ele.
    /// A cada `LIVE_EVERY_NS` o `netd` chama `info`; se o driver caiu, tenta
    /// religar a cada volta do prazo até o driver novo chamar `ready`. A
    /// pilha (endereço, rota, ARP e conexões) fica como está: os quadros
    /// perdidos na queda voltam por retransmissão.
    fn watch_driver(&mut self, now: u64) {
        if now < self.next_live {
            return;
        }
        self.next_live = now.saturating_add(LIVE_EVERY_NS);
        if !self.down {
            if self.nic.alive(self.s) {
                return;
            }
            self.down = true;
            ostd::debug::print("netd: driver de rede caiu");
        }
        if let Some(nic) = self.nic.reattach(self.s, self.quota, self.ntfy) {
            core::mem::replace(&mut self.nic, nic).release();
            self.down = false;
            ostd::debug::print("netd: religou ao driver de rede");
        }
    }

    /// Uma volta: quadros recebidos, dados dos sockets e relógio.
    fn turn(&mut self, now: u64) -> Result<bool, &'static str> {
        let mut moved = false;
        let mut frame = [0u8; onet::eth::MAX_FRAME];
        loop {
            match self.nic.rx.pop(&mut frame) {
                Ok(Some((FRAME_KIND, n))) => {
                    moved = true;
                    let mut up = Both {
                        probes: &mut self.probes,
                        table: &mut self.table,
                    };
                    let link = &mut TxLink(&mut self.nic.tx);
                    let ev = self.stack.input(link, &mut up, &frame[..n], now);
                    self.probes.event(ev);
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => return Err("anel de recepção corrompido"),
            }
        }
        self.table.pump(
            &mut self.stack,
            &mut TxLink(&mut self.nic.tx),
            &mut Printer,
            now,
            random(),
        );
        self.dns.step(&mut self.table, now);
        self.stack.tick(&mut TxLink(&mut self.nic.tx), now);
        if crate::TESTE {
            self.probes
                .step(&mut self.stack, &mut TxLink(&mut self.nic.tx), now);
        }
        Ok(moved)
    }

    /// Fecha os sockets de quem morreu sem esperar outro `open` (T-736; ADR
    /// 0068, item 6). O `netd` não vê a morte sozinho: pergunta ao `svcmgr`.
    /// Sem resposta, nada muda.
    fn sweep(&mut self, now: u64) {
        if now < self.sweep_at {
            return;
        }
        self.sweep_at = now.saturating_add(SWEEP_NS);
        let holders: Vec<u64> = self.table.holders().collect();
        for badge in holders {
            match self.dead(badge) {
                Ok(true) => {
                    let id = badge & 0xFFFF_FFFF;
                    let n = self
                        .table
                        .forget(&mut self.stack, u32::try_from(id).unwrap_or(0), now);
                    self.stack.flush_tcp(&mut TxLink(&mut self.nic.tx), now);
                    ostd::debug::print_fmt(format_args!(
                        "netd: cliente {id} morto: {n} socket(s) fechado(s)"
                    ));
                }
                Ok(false) => {}
                // O `svcmgr` não respondeu: os demais ficariam na fila.
                Err(_) => return,
            }
        }
        // Quem usa o socket em nome do dono (ADR 0080).
        let mut others: Vec<u64> = self.table.intermediaries().collect();
        others.sort_unstable();
        others.dedup();
        for badge in others {
            match self.dead(badge) {
                Ok(true) => {
                    let id = badge & 0xFFFF_FFFF;
                    let n = self.table.drop_holder(&mut self.stack, badge, now);
                    self.stack.flush_tcp(&mut TxLink(&mut self.nic.tx), now);
                    ostd::debug::print_fmt(format_args!(
                        "netd: intermediario {id} morto: {n} socket(s)"
                    ));
                }
                Ok(false) => {}
                Err(_) => return,
            }
        }
    }

    /// A instância do `badge` já não é a viva, segundo o `svcmgr`.
    fn dead(&mut self, badge: u64) -> Result<bool, Error> {
        let (id, generation) = (badge & 0xFFFF_FFFF, badge >> 32);
        let Ok(id) = u32::try_from(id) else {
            return Ok(false);
        };
        let until = ostd::time::now_ns().saturating_add(SWEEP_CALL_NS);
        let live = self.s.instance_until(id, until)?;
        Ok(u64::from(live) != generation)
    }

    /// Roda até um erro do kernel ou do anel da placa.
    pub fn run(&mut self) -> Result<(), &'static str> {
        loop {
            self.watch_driver(ostd::time::now_ns());
            if self.turn(ostd::time::now_ns())? {
                self.quiet = 0;
            } else {
                self.quiet = self.quiet.saturating_add(1);
            }
            self.sweep(ostd::time::now_ns());
            let wait = if !self.table.is_active() {
                IDLE_NS
            } else if self.quiet < QUIET_AFTER {
                BUSY_NS
            } else {
                QUIET_NS
            };
            let deadline = ostd::time::now_ns().saturating_add(wait);
            match ipc::recv(self.ep, self.reply, deadline) {
                Ok(rec) => {
                    self.quiet = 0;
                    self.serve(&rec);
                }
                Err(Error::TimedOut | Error::PeerClosed) => {}
                Err(_) => return Err("recepção de chamadas"),
            }
        }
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
        let mut corpo = [0u8; 64];
        let mut saida = [0u8; 192];
        let mut caps_out = [0u64; 1];
        let built = match ipc::copia(&mut self.s.buffer, &rec.msg, &mut corpo) {
            Ok(n) => {
                let label = rec.msg.label;
                let id = (label >> 32) as u32;
                let despacho = if id == ID_SOCKET {
                    let e = crate::socket_servidor::Entrada {
                        rotulo: label,
                        badge: rec.badge,
                        corpo: &corpo[..n],
                        caps: &caps[..ncaps],
                    };
                    despacha_socket(self, MINOR_SOCKET, &e, &mut saida, &mut caps_out)
                        .map(|d| (d.rotulo, d.corpo, d.caps))
                } else if id == ID_CONFIG {
                    let e = cfg::Entrada {
                        rotulo: label,
                        badge: rec.badge,
                        corpo: &corpo[..n],
                        caps: &caps[..ncaps],
                    };
                    despacha_config(self, MINOR_CONFIG, &e, &mut saida, &mut caps_out)
                        .map(|d| (d.rotulo, d.corpo, d.caps))
                } else {
                    None
                };
                match despacho {
                    Some((rotulo, len, ncap)) => {
                        ipc::monta(&mut self.s.buffer, rotulo, &saida[..len]).map(|mut m| {
                            if ncap == 1 {
                                self.s.buffer.get().caps[0] =
                                    u32::try_from(caps_out[0]).unwrap_or(0);
                                m.info.caps = 1;
                            }
                            m
                        })
                    }
                    None => Ok(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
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

    /// A política do cliente do `badge`: a registrada, ou a que o `svcmgr`
    /// tem no manifesto dele (texto vazio: sem `NetAccess`, nega tudo).
    fn ensure_policy(&mut self, badge: u64) -> Result<(), SocketError> {
        if self.table.knows(badge) {
            return Ok(());
        }
        let id = u32::try_from(badge & 0xFFFF_FFFF).map_err(|_| SocketError::BadRequest)?;
        let mut buf = [0u8; osvc::MAX_POLICY];
        let policy = match self.s.net_policy(id, &mut buf) {
            Ok(n) if n > 0 => core::str::from_utf8(&buf[..n])
                .ok()
                .and_then(|t| Policy::parse(t).ok())
                .unwrap_or_else(|| {
                    ostd::debug::print_fmt(format_args!(
                        "netd: política: cliente {id} com texto inválido, negado"
                    ));
                    Policy::DENY
                }),
            // O `svcmgr` recusou: sem política. Outro erro (prazo) não
            // vira negação guardada: o cliente tenta de novo.
            Ok(_) | Err(Error::AccessDenied | Error::InvalidArgument) => Policy::DENY,
            Err(_) => return Err(SocketError::Busy),
        };
        let now = ostd::time::now_ns();
        self.table.set_policy(&mut self.stack, badge, policy, now);
        Ok(())
    }

    /// O enlace do DNS seguro só é do cliente com a regra `dns=upstream`.
    fn dns_allowed(&mut self, badge: u64) -> Result<(), SocketError> {
        self.ensure_policy(badge)?;
        if self.table.dns_link_allowed(badge) {
            Ok(())
        } else {
            ostd::debug::print_fmt(format_args!(
                "netd: política: cliente {} sem dns=upstream, enlace negado",
                badge & 0xFFFF_FFFF
            ));
            Err(SocketError::Denied)
        }
    }

    fn attach_dns_inner(
        &mut self,
        badge: u64,
        q: Handle,
        wake: Handle,
    ) -> Result<u32, SocketError> {
        self.dns_allowed(badge)?;
        if self.dns.config().upstream.is_none() {
            return Err(SocketError::NoRoute);
        }
        let now = ostd::time::now_ns();
        let r = self
            .dns
            .attach(&mut self.table, self.quota, self.ntfy, badge, q, wake, now);
        match r {
            Ok(id) => {
                ostd::debug::print_fmt(format_args!("netd: dns: enlace seguro {id} no ar"));
                Ok(id)
            }
            Err(AttachError::BadRequest) => Err(SocketError::BadRequest),
            Err(AttachError::Quota) => Err(SocketError::Quota),
        }
    }

    fn open_inner(
        &mut self,
        badge: u64,
        proto: u8,
        rx: Handle,
        wake: Handle,
    ) -> Result<u32, SocketError> {
        let proto = match proto {
            0 => Proto::Udp,
            1 => Proto::Tcp,
            _ => return Err(SocketError::BadRequest),
        };
        self.ensure_policy(badge)?;
        let (quota, ntfy) = (self.quota, self.ntfy);
        let r = self.table.open(badge, proto, |slot| {
            SockRings::create(quota, ntfy, slot, rx, wake)
        });
        if r == Err(sock::Error::Denied) {
            ostd::debug::print_fmt(format_args!(
                "netd: política: cliente {} sem NetAccess, socket negado",
                badge & 0xFFFF_FFFF
            ));
        }
        r.map_err(wire)
    }
}

impl Socket for Net<'_> {
    fn open(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        proto: u8,
        rx: u64,
        wake: u64,
    ) -> Result<u32, SocketError> {
        let (Ok(rx), Ok(wake)) = (u32::try_from(rx), u32::try_from(wake)) else {
            return Err(SocketError::BadRequest);
        };
        let (rx, wake) = (Handle::from_raw(rx), Handle::from_raw(wake));
        let r = self.open_inner(ctx.badge, proto, rx, wake);
        if r.is_err() {
            // Nada ficou com o socket: as capabilities do cliente saem daqui.
            let _ = ostd::cap::delete(rx);
            let _ = ostd::cap::delete(wake);
        }
        r
    }

    fn tx_ring(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        sock: u32,
    ) -> Result<u64, SocketError> {
        let obj = self
            .table
            .rings_mut(ctx.badge, sock)
            .map_err(wire)?
            .tx_object();
        grant(obj, Rights::MAP | Rights::READ | Rights::WRITE)
    }

    fn tx_signal(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        sock: u32,
    ) -> Result<u64, SocketError> {
        self.table.rings_mut(ctx.badge, sock).map_err(wire)?;
        grant(self.ntfy, Rights::SIGNAL)
    }

    fn connect(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        sock: u32,
        ip: u32,
        port: u16,
    ) -> Result<(), SocketError> {
        let now = ostd::time::now_ns();
        self.table
            .connect(
                &mut self.stack,
                &mut Printer,
                ctx.badge,
                sock,
                ip.to_be_bytes(),
                port,
                now,
                random(),
            )
            .map_err(wire)?;
        // O SYN sai já, sem esperar a próxima volta.
        self.stack.flush_tcp(&mut TxLink(&mut self.nic.tx), now);
        Ok(())
    }

    fn connect_name(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        sock: u32,
        name: &str,
        port: u16,
    ) -> Result<(), SocketError> {
        let wall = self.wall_secs();
        let now = ostd::time::now_ns();
        self.table.set_wall(wall);
        self.table
            .connect_name(
                &mut self.stack,
                &mut TxLink(&mut self.nic.tx),
                &mut Printer,
                ctx.badge,
                sock,
                name.as_bytes(),
                port,
                now,
                (random(), random()),
            )
            .map_err(wire)?;
        // A consulta DNS sai já.
        self.stack.flush_tcp(&mut TxLink(&mut self.nic.tx), now);
        Ok(())
    }

    fn attach_dns(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        queries: u64,
        wake: u64,
    ) -> Result<u32, SocketError> {
        let (Ok(q), Ok(w)) = (u32::try_from(queries), u32::try_from(wake)) else {
            return Err(SocketError::BadRequest);
        };
        let (q, w) = (Handle::from_raw(q), Handle::from_raw(w));
        let r = self.attach_dns_inner(ctx.badge, q, w);
        if r.is_err() {
            // Nada ficou com o enlace: as capabilities do `tlsd` saem daqui.
            let _ = ostd::cap::delete(q);
            let _ = ostd::cap::delete(w);
        }
        r
    }

    fn dns_ring(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        link: u32,
    ) -> Result<u64, SocketError> {
        self.dns_allowed(ctx.badge)?;
        let obj = self
            .dns
            .responses_object(ctx.badge, link)
            .ok_or(SocketError::BadRequest)?;
        grant(obj, Rights::MAP | Rights::READ | Rights::WRITE)
    }

    fn dns_signal(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        link: u32,
    ) -> Result<u64, SocketError> {
        self.dns_allowed(ctx.badge)?;
        self.dns
            .responses_object(ctx.badge, link)
            .ok_or(SocketError::BadRequest)?;
        grant(self.ntfy, Rights::SIGNAL)
    }

    fn dns_upstream(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
    ) -> Result<DnsUpstream, SocketError> {
        self.dns_allowed(ctx.badge)?;
        let up = self.dns.config().upstream.ok_or(SocketError::NoRoute)?;
        Ok(DnsUpstream {
            ip: u32::from_be_bytes(up.ip),
            port: up.port,
        })
    }

    fn dns_name(&mut self, ctx: &crate::socket_servidor::Contexto) -> Result<&[u8], SocketError> {
        self.dns_allowed(ctx.badge)?;
        self.dns.config().upstream.ok_or(SocketError::NoRoute)?;
        Ok(self.dns.name_bytes())
    }

    fn dns_pin(&mut self, ctx: &crate::socket_servidor::Contexto) -> Result<&[u8], SocketError> {
        self.dns_allowed(ctx.badge)?;
        self.dns.config().upstream.ok_or(SocketError::NoRoute)?;
        Ok(self.dns.pin_bytes())
    }

    fn open_for(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        proto: u8,
        rx: u64,
        wake: u64,
        holder: u64,
    ) -> Result<u32, SocketError> {
        let sock = self.open(ctx, proto, rx, wake)?;
        self.table
            .set_holder(ctx.badge, sock, holder)
            .map_err(wire)?;
        Ok(sock)
    }

    fn listen(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        sock: u32,
        port: u16,
    ) -> Result<(), SocketError> {
        self.table
            .listen(&mut self.stack, &mut Printer, ctx.badge, sock, port)
            .map_err(wire)
    }

    fn accept(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        listener: u32,
        sock: u32,
    ) -> Result<(), SocketError> {
        let now = ostd::time::now_ns();
        let r = self
            .table
            .accept(
                &mut self.stack,
                &mut Printer,
                ctx.badge,
                listener,
                sock,
                now,
            )
            .map_err(wire);
        // Uma conexão recusada vira RST agora.
        self.stack.flush_tcp(&mut TxLink(&mut self.nic.tx), now);
        r
    }

    fn close(
        &mut self,
        ctx: &crate::socket_servidor::Contexto,
        sock: u32,
    ) -> Result<(), SocketError> {
        let now = ostd::time::now_ns();
        let rings = self
            .table
            .close(&mut self.stack, ctx.badge, sock, now)
            .map_err(wire)?;
        drop(rings);
        self.stack.flush_tcp(&mut TxLink(&mut self.nic.tx), now);
        Ok(())
    }
}

impl Config for Net<'_> {
    fn status(&mut self, _: &cfg::Contexto) -> Result<NetStatus, ConfigError> {
        let c = self.stack.config();
        let ip = |a: [u8; 4]| u32::from_be_bytes(a);
        let m = self.stack.mac().0;
        Ok(NetStatus {
            mac: u64::from_le_bytes([m[0], m[1], m[2], m[3], m[4], m[5], 0, 0]),
            ip: ip(c.ip),
            mask: ip(c.mask),
            gateway: ip(c.gateway),
            dns: 0,
        })
    }

    fn dns_mode(&mut self, _: &cfg::Contexto) -> Result<u8, ConfigError> {
        Ok(self.dns.mode(&self.table))
    }
}
