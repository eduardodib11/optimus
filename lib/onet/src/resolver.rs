//! Resolvedor DNS do `netd` (T-639; ADR 0068, item 3, e ADR 0069, item 6).
//!
//! Consulta `A` por UDP ao servidor que o DHCP deu (no QEMU, o 10.0.2.3 do
//! *slirp*), com ID e porta de origem sorteados (imprevisíveis para quem não
//! vê o tráfego), retransmite, e repete por TCP quando a resposta vem
//! truncada. A resposta passa por [`crate::dns::parse_response`], que confere
//! ID, pergunta e cadeia; uma resposta falsa (ID errado, origem errada) é
//! ignorada e a consulta segue esperando a verdadeira. Há cache com TTL e
//! cache negativo (`NXDOMAIN` e "sem endereço" ficam 30 s).
//!
//! **DNS seguro (T-730; ADR 0076).** Com [`Resolver::set_secure`] o resolvedor
//! só fala por DoT: a consulta vai para uma fila ([`Resolver::dot_out_peek`])
//! que o `netd` leva ao enlace do `tlsd`, e a resposta volta por
//! [`Resolver::dot_message`], que a confere como entrada hostil (ID,
//! pergunta e cadeia). Uma consulta que não volta em 1 s é repetida, até 3
//! vezes. Sem enlace, ou esgotadas as tentativas, a resposta é
//! [`Answer::Unavailable`], salvo `claro=permite`, que volta ao UDP e TCP.
//!
//! **DNSSEC (T-854; ADR 0090, item 8).** Com [`Resolver::set_dnssec`] cada
//! nome passa pelo [`dnssec::Validator`]: além do endereço, o resolvedor
//! pergunta pelo mesmo transporte o que falta da cadeia até a âncora. O que
//! não se prova vira [`Answer::Bogus`]; sem hora de parede
//! ([`Resolver::set_wall`]) não há como conferir assinaturas e a consulta
//! falha fechada.
//!
//! Tudo é puro: o tempo e o sorteio entram como parâmetros e a rede pela
//! [`Stack`]. Quem usa o resultado (a tabela de sockets) decide a política.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::arp::Ip4;
use crate::dns::{self, MAX_ADDRS, MAX_UDP, Name, Reply};
use crate::dnssec::{self, Progress, Validator};
use crate::ports::Ephemeral;
use crate::stack::{Link, Stack};
use crate::tcp::{ConnId, Read, State};

/// Consultas em andamento.
pub const MAX_QUERIES: usize = 4;
/// Entradas do cache.
pub const CACHE_SLOTS: usize = 16;
/// Espera pela resposta antes de repetir (ns).
pub const RETRY_NS: u64 = 1_000_000_000;
/// Com o enlace caído, quanto uma consulta espera o próximo antes de desistir:
/// cobre a espera de 1 s do `tlsd` e o handshake (um servidor `DoH` pode
/// fechar a conexão a cada resposta).
pub const RELINK_NS: u64 = 3_000_000_000;
/// Envios por consulta, antes de desistir.
pub const MAX_TRIES: u8 = 3;
/// Quanto dura o cache negativo (ns).
pub const NEG_TTL_NS: u64 = 30_000_000_000;
/// Prazo da repetição por TCP (ns).
pub const TCP_WAIT_NS: u64 = 5_000_000_000;
/// A porta dos servidores DNS.
pub const DNS_PORT: u16 = 53;

/// O que a consulta deu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Endereços (de 1 a [`MAX_ADDRS`]).
    Addrs {
        /// Endereços IPv4.
        addrs: [Ip4; MAX_ADDRS],
        /// Quantos de `addrs` valem.
        n: usize,
        /// A cadeia do DNSSEC foi conferida até a âncora. `false`: zona sem
        /// assinatura, ou validação desligada.
        secure: bool,
    },
    /// O nome não existe.
    NxDomain,
    /// O nome existe e não tem endereço `A`.
    NoData,
    /// Sem resposta ou o servidor falhou.
    Failed,
    /// DNS seguro indisponível: sem enlace DoT e sem permissão para consultar
    /// em claro, ou o enlace não respondeu.
    Unavailable,
    /// O DNSSEC recusou a resposta.
    Bogus(dnssec::Reason),
}

/// Por que uma consulta não começou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    /// Nenhum servidor DNS conhecido (sem concessão DHCP).
    NoServer,
    /// Consultas demais em andamento.
    Busy,
    /// Sem porta de origem livre.
    NoPort,
}

#[derive(Clone, Copy)]
struct CacheEntry {
    name: Name,
    answer: Answer,
    expires: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Consulta no enlace DoT (T-730).
    Dot,
    Udp,
    TcpConnecting(ConnId),
    TcpWaiting(ConnId),
}

struct Query {
    name: Name,
    waiter: u32,
    id: u16,
    port: u16,
    stage: Stage,
    /// O servidor a quem a consulta foi: só dele a resposta vale.
    server: Ip4,
    sent: bool,
    tries: u8,
    /// Enlaces `DoT` novos que já pegaram esta pergunta sem resposta.
    relinks: u8,
    deadline: u64,
    /// A validação DNSSEC em curso, se ligada.
    chain: Option<Box<Validator>>,
    /// Resposta que chegou, ainda não tratada.
    got: Option<Got>,
    /// A consulta pronta para o TCP (com o tamanho na frente) e o que já
    /// voltou dele.
    framed: Vec<u8>,
    answer_buf: Vec<u8>,
}

/// O que uma resposta que casou com a consulta deixa a fazer.
#[derive(Clone, Copy)]
enum Got {
    /// A resposta final (sem DNSSEC) ou a ordem de repetir por TCP.
    Reply(Reply),
    /// Mais um elo entregue ao validador.
    Link,
}

impl Query {
    /// A consulta a mandar agora (o nome, ou o elo da cadeia que falta).
    fn wire(&self, out: &mut [u8]) -> Option<usize> {
        match &self.chain {
            Some(v) => {
                let (name, qtype) = v.pending();
                dnssec::build_query(self.id, name, qtype, out)
            }
            None => dns::build_query(self.id, &self.name, out),
        }
    }

    /// `msg` é a resposta à consulta: `true` se foi aceita.
    fn receive(&mut self, msg: &[u8]) -> bool {
        self.got = match &mut self.chain {
            Some(v) if v.truncated(msg, self.id) => Some(Got::Reply(Reply::Truncated)),
            Some(v) => v.accept(msg, self.id).then_some(Got::Link),
            None => dns::parse_response(msg, self.id, &self.name)
                .ok()
                .map(Got::Reply),
        };
        self.got.is_some()
    }
}

/// O que a validação DNSSEC guarda entre consultas.
struct Dnssec {
    /// Âncora no lugar da raiz verdadeira (`netd.dns`).
    anchor: Option<dnssec::RootKey>,
    cache: dnssec::Cache,
    /// Hora de parede, em segundos Unix.
    wall: Option<u32>,
}

/// O resolvedor.
pub struct Resolver {
    queries: [Option<Query>; MAX_QUERIES],
    cache: [Option<CacheEntry>; CACHE_SLOTS],
    done: Vec<(u32, Answer)>,
    /// DNS seguro ligado: só o DoT, ou o claro se `plain`.
    secure: bool,
    plain: bool,
    dot_up: bool,
    /// Consultas (sem o prefixo de tamanho) esperando o enlace.
    dot_out: Vec<Vec<u8>>,
    dnssec: Option<Box<Dnssec>>,
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new()
    }
}

impl Resolver {
    /// Resolvedor vazio.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            queries: [const { None }; MAX_QUERIES],
            cache: [None; CACHE_SLOTS],
            done: Vec::new(),
            secure: false,
            plain: true,
            dot_up: false,
            dot_out: Vec::new(),
            dnssec: None,
        }
    }

    /// Liga o DNS seguro. Com `plain` (`claro=permite`), a consulta sem
    /// enlace cai para o DNS do DHCP; sem ele, falha com
    /// [`Answer::Unavailable`] e nada sai em claro.
    pub const fn set_secure(&mut self, plain: bool) {
        self.secure = true;
        self.plain = plain;
    }

    /// Liga a validação DNSSEC, com as âncoras da raiz da IANA ou com
    /// `anchor` no lugar delas.
    pub fn set_dnssec(&mut self, anchor: Option<dnssec::RootKey>) {
        self.dnssec = Some(Box::new(Dnssec {
            anchor,
            cache: dnssec::Cache::new(),
            wall: None,
        }));
    }

    /// A hora de parede em segundos Unix (`None`: não há), que as validades
    /// das assinaturas pedem.
    pub fn set_wall(&mut self, unix: Option<u32>) {
        if let Some(d) = &mut self.dnssec {
            d.wall = unix;
        }
    }

    /// O enlace DoT está no ar.
    #[must_use]
    pub const fn dot_up(&self) -> bool {
        self.dot_up
    }

    /// Enlace no ar (`up`) ou caído. Um enlace novo recebe de novo as
    /// consultas que ainda esperam resposta (ADR 0076, item 4); o que estava
    /// na fila do enlace velho se perde.
    pub fn dot_link(&mut self, up: bool, now: u64) {
        self.dot_up = up;
        self.dot_out.clear();
        for q in self
            .queries
            .iter_mut()
            .flatten()
            .filter(|q| q.stage == Stage::Dot)
        {
            q.sent = false;
            q.deadline = now.saturating_add(if up { RETRY_NS } else { RELINK_NS });
            if up {
                if q.tries > 0 {
                    q.relinks = q.relinks.saturating_add(1);
                }
                q.tries = 0;
            }
        }
    }

    /// A próxima consulta para o enlace (mensagem DNS, sem o prefixo).
    #[must_use]
    pub fn dot_out_peek(&self) -> Option<&[u8]> {
        self.dot_out.first().map(Vec::as_slice)
    }

    /// Tira a consulta que [`Resolver::dot_out_peek`] mostrou.
    pub fn dot_out_pop(&mut self) {
        if !self.dot_out.is_empty() {
            self.dot_out.remove(0);
        }
    }

    /// Tira da fila as cópias de `msg`, já respondida: a repetição de uma
    /// consulta que o enlace ainda levava só atrasaria as seguintes.
    pub fn dot_out_drop(&mut self, msg: &[u8]) {
        self.dot_out.retain(|q| q != msg);
    }

    /// Uma mensagem inteira (sem o prefixo) que voltou do enlace. Confere o ID
    /// e a pergunta de cada consulta em andamento; o que não casa com
    /// nenhuma é resposta falsa ou atrasada e é descartado em silêncio.
    pub fn dot_message(&mut self, msg: &[u8]) {
        for q in self.queries.iter_mut().flatten() {
            if q.stage == Stage::Dot && q.got.is_none() && q.receive(msg) {
                return;
            }
        }
    }

    /// Põe a consulta `i` na fila do enlace.
    fn send_dot(&mut self, i: usize, now: u64) {
        let Some(q) = self.queries[i].as_mut() else {
            return;
        };
        let mut buf = [0u8; MAX_UDP];
        if let Some(n) = q.wire(&mut buf) {
            // Repetir o que ainda está na fila não põe outra cópia.
            if !self.dot_out.iter().any(|m| m == &buf[..n]) {
                self.dot_out.push(buf[..n].to_vec());
            }
            q.sent = true;
            q.tries += 1;
            q.deadline = now.saturating_add(RETRY_NS);
        }
    }

    /// O enlace não deu resposta: cai para o claro se `claro=permite`, senão
    /// desiste.
    #[allow(clippy::too_many_arguments, reason = "o que o passo do resolvedor tem")]
    fn dot_exhausted<L: Link>(
        &mut self,
        i: usize,
        stack: &mut Stack,
        link: &mut L,
        ports: &mut Ephemeral,
        servers: &[Ip4],
        now: u64,
        random: u32,
    ) {
        if self.plain
            && let Some(&server) = servers.first()
            && let Some(port) = ports.alloc(random)
        {
            if let Some(q) = self.queries[i].as_mut() {
                q.stage = Stage::Udp;
                q.port = port;
                q.server = server;
                q.sent = false;
                q.tries = 0;
                q.deadline = now;
            }
            self.send(i, stack, link, now);
        } else {
            self.finish(i, stack, ports, Answer::Unavailable);
        }
    }

    /// Consultas em andamento.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.queries.iter().flatten().count()
    }

    /// O cache tem resposta para `name` (positiva ou negativa) ainda válida.
    #[must_use]
    pub fn lookup(&self, name: &Name, now: u64) -> Option<Answer> {
        self.cache
            .iter()
            .flatten()
            .find(|e| e.expires > now && e.name == *name)
            .map(|e| e.answer)
    }

    fn remember(&mut self, name: Name, answer: Answer, ttl_ns: u64, now: u64) {
        if ttl_ns == 0 {
            return;
        }
        let entry = CacheEntry {
            name,
            answer,
            expires: now.saturating_add(ttl_ns),
        };
        // Mesma pergunta, vaga livre ou vencida, e por fim a que vence antes.
        let slot = self
            .cache
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| e.name == name))
            .or_else(|| self.cache.iter().position(Option::is_none))
            .or_else(|| {
                self.cache
                    .iter()
                    .position(|e| e.as_ref().is_some_and(|e| e.expires <= now))
            })
            .or_else(|| {
                self.cache
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, e)| e.as_ref().map_or(0, |e| e.expires))
                    .map(|(i, _)| i)
            });
        if let Some(i) = slot {
            self.cache[i] = Some(entry);
        }
    }

    /// Começa a consulta de `name` para `waiter` (a tabela dá o que ela quer
    /// de volta). `random` traz dois sorteios independentes: um para o ID e
    /// outro para a porta de origem.
    ///
    /// # Errors
    ///
    /// [`StartError`].
    #[allow(clippy::too_many_arguments, reason = "o que uma consulta precisa")]
    pub fn start<L: Link>(
        &mut self,
        stack: &mut Stack,
        link: &mut L,
        ports: &mut Ephemeral,
        servers: &[Ip4],
        name: Name,
        waiter: u32,
        now: u64,
        random: (u32, u32),
    ) -> Result<(), StartError> {
        let i = self
            .queries
            .iter()
            .position(Option::is_none)
            .ok_or(StartError::Busy)?;
        // Sem hora não há como saber se uma assinatura vale: falha fechada.
        if self.dnssec.as_ref().is_some_and(|d| d.wall.is_none()) {
            self.done.push((waiter, Answer::Unavailable));
            return Ok(());
        }
        let chain = self
            .dnssec
            .is_some()
            .then(|| Box::new(Validator::new(&name)));
        if self.secure && !self.dot_up {
            if !self.plain {
                // Sem enlace e sem `claro=permite`: nada sai em claro.
                self.done.push((waiter, Answer::Unavailable));
                return Ok(());
            }
        } else if self.secure {
            self.queries[i] = Some(Query {
                name,
                waiter,
                id: u16::try_from(random.0 & 0xFFFF).unwrap_or(0),
                port: 0,
                stage: Stage::Dot,
                server: [0; 4],
                sent: false,
                tries: 0,
                relinks: 0,
                deadline: now,
                chain,
                got: None,
                framed: Vec::new(),
                answer_buf: Vec::new(),
            });
            self.send_dot(i, now);
            return Ok(());
        }
        let server = *servers.first().ok_or(StartError::NoServer)?;
        let port = ports.alloc(random.1).ok_or(StartError::NoPort)?;
        self.queries[i] = Some(Query {
            name,
            waiter,
            id: u16::try_from(random.0 & 0xFFFF).unwrap_or(0),
            port,
            stage: Stage::Udp,
            server,
            sent: false,
            tries: 0,
            relinks: 0,
            deadline: now,
            chain,
            got: None,
            framed: Vec::new(),
            answer_buf: Vec::new(),
        });
        self.send(i, stack, link, now);
        Ok(())
    }

    /// Manda (ou repete) a consulta UDP. Sem MAC ou vaga ainda, o próximo
    /// passo tenta de novo sem gastar uma tentativa.
    fn send<L: Link>(&mut self, i: usize, stack: &mut Stack, link: &mut L, now: u64) {
        let Some(q) = self.queries[i].as_mut() else {
            return;
        };
        let mut buf = [0u8; MAX_UDP];
        let Some(n) = q.wire(&mut buf) else {
            return;
        };
        if stack
            .send_udp(link, q.port, q.server, DNS_PORT, &buf[..n], now)
            .is_ok()
        {
            q.sent = true;
            q.tries += 1;
            q.deadline = now.saturating_add(RETRY_NS);
        }
    }

    /// Um datagrama UDP que chegou: `true` se a porta é de uma consulta (o
    /// que não vale é ignorado em silêncio, sem "porta inalcançável", para
    /// não dizer a um atacante qual porta está em uso).
    pub fn udp(&mut self, src: Ip4, sport: u16, dport: u16, data: &[u8]) -> bool {
        let Some(q) = self
            .queries
            .iter_mut()
            .flatten()
            .find(|q| q.port == dport && q.stage == Stage::Udp)
        else {
            return false;
        };
        if src == q.server && sport == DNS_PORT && q.got.is_none() {
            q.receive(data);
        }
        true
    }

    fn finish(&mut self, i: usize, stack: &mut Stack, ports: &mut Ephemeral, answer: Answer) {
        if let Some(q) = self.queries[i].take() {
            if q.stage != Stage::Dot {
                ports.release(q.port);
            }
            if let Stage::TcpConnecting(c) | Stage::TcpWaiting(c) = q.stage {
                stack.tcp.abort(c);
            }
            self.done.push((q.waiter, answer));
        }
    }

    /// Chegou mais um elo: pergunta o seguinte ou conclui.
    #[allow(clippy::too_many_arguments, reason = "o que o passo do resolvedor tem")]
    fn advance<L: Link>(
        &mut self,
        i: usize,
        stack: &mut Stack,
        link: &mut L,
        ports: &mut Ephemeral,
        now: u64,
        random: u32,
    ) {
        let (Some(d), Some(q)) = (self.dnssec.as_mut(), self.queries[i].as_mut()) else {
            return;
        };
        let (Some(chain), Some(wall)) = (q.chain.as_mut(), d.wall) else {
            self.finish(i, stack, ports, Answer::Unavailable);
            return;
        };
        let own = d.anchor.as_ref().map(|a| [a.anchor()]);
        let anchors = own.as_ref().map_or(dnssec::ROOT_ANCHORS, |a| a.as_slice());
        match chain.step(anchors, &mut d.cache, wall) {
            Progress::Query(..) => {
                // ID novo para cada pergunta; duas no mesmo passo não repetem.
                let turn = u32::try_from(i).unwrap_or(0) * 8;
                q.id = u16::try_from(random.rotate_left(turn) & 0xFFFF).unwrap_or(0);
                q.sent = false;
                q.tries = 0;
                q.relinks = 0;
                q.deadline = now.saturating_add(RETRY_NS);
                // Depois de uma resposta por TCP, volta ao UDP.
                if let Stage::TcpConnecting(c) | Stage::TcpWaiting(c) = q.stage {
                    stack.tcp.abort(c);
                    q.stage = Stage::Udp;
                    q.framed.clear();
                    q.answer_buf.clear();
                }
                match q.stage {
                    Stage::Dot if self.dot_up => self.send_dot(i, now),
                    Stage::Udp => self.send(i, stack, link, now),
                    _ => {}
                }
            }
            Progress::Secure(reply) => self.apply(i, reply, true, stack, ports, now, random),
            Progress::Insecure(reply) => self.apply(i, reply, false, stack, ports, now, random),
            Progress::Bogus(why) => self.finish(i, stack, ports, Answer::Bogus(why)),
            Progress::Failed(_) => self.finish(i, stack, ports, Answer::Failed),
        }
    }

    #[allow(clippy::too_many_arguments, reason = "o que o passo do resolvedor tem")]
    fn apply(
        &mut self,
        i: usize,
        reply: Reply,
        secure: bool,
        stack: &mut Stack,
        ports: &mut Ephemeral,
        now: u64,
        random: u32,
    ) {
        let Some(name) = self.queries[i].as_ref().map(|q| q.name) else {
            return;
        };
        match reply {
            Reply::Addrs { addrs, n, ttl } => {
                let a = Answer::Addrs { addrs, n, secure };
                self.remember(name, a, u64::from(ttl) * 1_000_000_000, now);
                self.finish(i, stack, ports, a);
            }
            Reply::NxDomain => {
                self.remember(name, Answer::NxDomain, NEG_TTL_NS, now);
                self.finish(i, stack, ports, Answer::NxDomain);
            }
            Reply::NoData => {
                self.remember(name, Answer::NoData, NEG_TTL_NS, now);
                self.finish(i, stack, ports, Answer::NoData);
            }
            Reply::Failure(_) => self.finish(i, stack, ports, Answer::Failed),
            // Sem TCP dentro do DoT: uma resposta truncada ali é falha.
            Reply::Truncated
                if self.queries[i]
                    .as_ref()
                    .is_some_and(|q| q.stage == Stage::Dot) =>
            {
                self.finish(i, stack, ports, Answer::Failed);
            }
            Reply::Truncated => self.retry_over_tcp(i, stack, ports, now, random),
        }
    }

    /// A resposta não coube em UDP: repete a consulta por TCP.
    fn retry_over_tcp(
        &mut self,
        i: usize,
        stack: &mut Stack,
        ports: &mut Ephemeral,
        now: u64,
        random: u32,
    ) {
        let Some(q) = self.queries[i].as_mut() else {
            return;
        };
        let mut buf = [0u8; MAX_UDP];
        let Some(n) = q.wire(&mut buf) else {
            self.finish(i, stack, ports, Answer::Failed);
            return;
        };
        let Ok(conn) = stack.tcp.connect(q.server, DNS_PORT, now, random) else {
            self.finish(i, stack, ports, Answer::Failed);
            return;
        };
        q.framed.clear();
        q.framed
            .extend_from_slice(&u16::try_from(n).unwrap_or(0).to_be_bytes());
        q.framed.extend_from_slice(&buf[..n]);
        q.stage = Stage::TcpConnecting(conn);
        q.deadline = now.saturating_add(TCP_WAIT_NS);
    }

    /// Um passo: respostas que chegaram, retransmissões, o TCP e os prazos.
    /// `servers` são os do DHCP; a cada retransmissão vai ao seguinte.
    pub fn poll<L: Link>(
        &mut self,
        stack: &mut Stack,
        link: &mut L,
        ports: &mut Ephemeral,
        servers: &[Ip4],
        now: u64,
        random: u32,
    ) {
        for i in 0..MAX_QUERIES {
            let Some(q) = self.queries[i].as_mut() else {
                continue;
            };
            match q.got.take() {
                Some(Got::Reply(r)) => {
                    self.apply(i, r, false, stack, ports, now, random);
                    continue;
                }
                Some(Got::Link) => {
                    self.advance(i, stack, link, ports, now, random);
                    continue;
                }
                None => {}
            }
            match q.stage {
                Stage::Dot => {
                    if !q.sent {
                        // Uma resposta que não cabe no leitor derruba o enlace
                        // a cada envio: enlace novo não dá tentativas sem fim.
                        if q.relinks >= MAX_TRIES {
                            self.dot_exhausted(i, stack, link, ports, servers, now, random);
                        } else if self.dot_up {
                            self.send_dot(i, now);
                        } else if now >= q.deadline {
                            self.dot_exhausted(i, stack, link, ports, servers, now, random);
                        }
                    } else if now >= q.deadline {
                        if q.tries >= MAX_TRIES {
                            self.dot_exhausted(i, stack, link, ports, servers, now, random);
                        } else {
                            q.sent = false;
                            if self.dot_up {
                                self.send_dot(i, now);
                            } else {
                                q.deadline = now.saturating_add(RETRY_NS);
                            }
                        }
                    }
                }
                Stage::Udp => {
                    if !q.sent {
                        self.send(i, stack, link, now);
                    } else if now >= q.deadline {
                        if q.tries >= MAX_TRIES {
                            self.finish(i, stack, ports, Answer::Failed);
                        } else {
                            q.sent = false;
                            if !servers.is_empty() {
                                q.server = servers[usize::from(q.tries) % servers.len()];
                            }
                            self.send(i, stack, link, now);
                        }
                    }
                }
                Stage::TcpConnecting(c) => match stack.tcp.state(c) {
                    Some(State::Established) => {
                        let _ = stack.tcp.write(c, &q.framed, now);
                        q.stage = Stage::TcpWaiting(c);
                    }
                    Some(State::SynSent | State::SynRcvd) if now < q.deadline => {}
                    _ => self.finish(i, stack, ports, Answer::Failed),
                },
                Stage::TcpWaiting(c) => {
                    let mut tmp = [0u8; 512];
                    while let Ok(Read::Data(n)) = stack.tcp.read(c, &mut tmp) {
                        if q.answer_buf.len() + n > 2 + 65535 {
                            break;
                        }
                        q.answer_buf.extend_from_slice(&tmp[..n]);
                    }
                    let want = q
                        .answer_buf
                        .get(..2)
                        .map(|b| 2 + usize::from(u16::from_be_bytes([b[0], b[1]])));
                    if let Some(w) = want
                        && q.answer_buf.len() >= w
                    {
                        let msg = core::mem::take(&mut q.answer_buf);
                        q.receive(&msg[2..w]);
                        match q.got.take() {
                            Some(Got::Reply(Reply::Truncated)) | None => {
                                self.finish(i, stack, ports, Answer::Failed);
                            }
                            Some(Got::Reply(r)) => {
                                self.apply(i, r, false, stack, ports, now, random);
                            }
                            Some(Got::Link) => {
                                self.advance(i, stack, link, ports, now, random);
                            }
                        }
                    } else if now >= q.deadline {
                        self.finish(i, stack, ports, Answer::Failed);
                    }
                }
            }
        }
    }

    /// Cancela as consultas de `waiter` (o socket fechou).
    pub fn cancel(&mut self, waiter: u32, stack: &mut Stack, ports: &mut Ephemeral) {
        for i in 0..MAX_QUERIES {
            if self.queries[i].as_ref().is_some_and(|q| q.waiter == waiter) {
                self.finish(i, stack, ports, Answer::Failed);
            }
        }
        self.done.retain(|d| d.0 != waiter);
    }

    /// Tira as consultas que terminaram desde a última vez.
    pub fn take_done(&mut self) -> Vec<(u32, Answer)> {
        core::mem::take(&mut self.done)
    }
}

#[cfg(test)]
mod tests;
