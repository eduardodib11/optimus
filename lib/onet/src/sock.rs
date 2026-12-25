//! Sockets do `netd` (ADR 0068, itens 2 a 4 e 8): a tabela que liga os
//! anéis de cada cliente ao UDP e ao TCP da pilha, com a política de rede
//! (`NetAccess`, [`crate::policy`]) checada em cada `connect`.
//!
//! Tudo é puro, como o resto do `onet`: os anéis entram pelo trait [`Rings`]
//! (o `netd` os liga aos anéis SPSC do `ostd`, os testes usam anéis de
//! mentira) e o tempo entra como parâmetro.
//!
//! **Formato dos registros dos anéis.** `tx` (cliente → `netd`): registros
//! de tipo [`KIND_DATA`], um por datagrama UDP ou um pedaço do fluxo TCP.
//! `rx` (`netd` → cliente): [`KIND_DATA`] (idem) e [`KIND_EVENT`], com dois
//! bytes: o código (`EV_*`) e um argumento. O anel não é acoplado à janela do
//! TCP: o `netd` só lê do TCP o que cabe no `rx`, então a janela anunciada é
//! o espaço que sobra (item 4).

use alloc::vec::Vec;

use crate::arp::Ip4;
use crate::dns::{MAX_ADDRS, Name};
use crate::dnssec::RootKey;
use crate::policy::{Policy, Proto};
use crate::ports::Ephemeral;
use crate::resolver::{Answer, Resolver, StartError};
use crate::stack::{Link, SendError, Stack, Upper};
use crate::tcp::{ConnId, Error as TcpError, ListenId, Read, State};

/// Sockets abertos ao mesmo tempo, de todos os clientes.
pub const MAX_SOCKETS: usize = 16;
/// Maior carga de um registro (a do anel SPSC, 4096 menos o cabeçalho).
pub const MAX_RECORD: usize = 4088;
/// Maior registro de dados que o `netd` grava no `rx` (um MSS): registros
/// pequenos cabem melhor num anel quase cheio.
pub const MAX_RX_RECORD: usize = 1460;
/// Maior datagrama UDP (MTU menos IPv4 e UDP).
pub const MAX_DATAGRAM: usize = 1472;

/// Conexões que esperam `accept` por escuta.
pub const LISTEN_BACKLOG: usize = 4;

/// Registro de dados.
pub const KIND_DATA: u16 = 1;
/// Registro de evento no `rx`.
pub const KIND_EVENT: u16 = 2;
/// Evento: a conexão TCP abriu.
pub const EV_CONNECTED: u8 = 1;
/// Evento: o outro lado fechou e tudo foi lido (fim do fluxo).
pub const EV_PEER_CLOSED: u8 = 2;
/// Evento: a conexão acabou por erro; o argumento é um `EV_ERR_*`.
pub const EV_ERROR: u8 = 3;
/// Argumento de [`EV_ERROR`]: o outro lado recusou.
pub const EV_ERR_REFUSED: u8 = 1;
/// Argumento de [`EV_ERROR`]: o outro lado reiniciou a conexão.
pub const EV_ERR_RESET: u8 = 2;
/// Argumento de [`EV_ERROR`]: sem resposta.
pub const EV_ERR_TIMEOUT: u8 = 3;
/// Argumento de [`EV_ERROR`]: o anel de transmissão está corrompido.
pub const EV_ERR_RING: u8 = 4;
/// Evento no socket que escuta: há uma conexão esperando `accept`.
pub const EV_INCOMING: u8 = 4;
/// Argumento de [`EV_ERROR`]: o nome não resolveu (não existe, sem
/// endereço, ou o servidor DNS não respondeu).
pub const EV_ERR_NAME: u8 = 5;
/// Argumento de [`EV_ERROR`]: o nome resolveu só para endereços internos
/// (*DNS rebinding*), que a política não lista.
pub const EV_ERR_REBIND: u8 = 6;
/// Argumento de [`EV_ERROR`]: DNS seguro indisponível (T-730; ADR 0076,
/// item 6): sem enlace DoT e sem `claro=permite`, ou o enlace não respondeu.
pub const EV_ERR_DNS_SECURE: u8 = 7;

/// Por que uma operação de socket não vale (o `SocketError` do contrato).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A política do cliente não permite (ou não há política).
    Denied,
    /// Sockets demais abertos (do cliente ou da máquina).
    Limit,
    /// Sem memória para o socket.
    Quota,
    /// Pedido fora do formato, socket que não existe ou de outro cliente.
    BadRequest,
    /// Sem rota ou sem porta efêmera livre.
    NoRoute,
    /// Operação fora de hora (`connect` num socket já conectado).
    Busy,
}

/// O anel de transmissão corrompeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingError;

/// Os dois anéis de um socket.
pub trait Rings {
    /// Próximo registro do `tx`: copia a carga para `buf` e devolve
    /// `(tipo, bytes)`; `None` se está vazio.
    ///
    /// # Errors
    ///
    /// [`RingError`] se o anel está corrompido.
    fn pop(&mut self, buf: &mut [u8]) -> Result<Option<(u16, usize)>, RingError>;
    /// Cabe agora um registro de `len` bytes no `rx`.
    fn fits(&mut self, len: usize) -> bool;
    /// Grava um registro no `rx`; `false` se não coube.
    fn push(&mut self, kind: u16, data: &[u8]) -> bool;
}

/// Para onde vão as decisões de política (o `logd`, pelo log do kernel;
/// ADR 0068, item 8): cliente, destino e motivo, nunca os dados.
pub trait Audit {
    /// Uma decisão sobre `connect` a `ip:port`.
    fn decision(&mut self, client: u32, proto: Proto, ip: Ip4, port: u16, ok: bool, why: &str);
    /// Uma decisão sobre `connect` ao nome `name` (e `port`). O `ip` de uma
    /// resolução recusada por *rebinding* vai por [`Audit::decision`].
    fn name(&mut self, client: u32, proto: Proto, name: &[u8], port: u16, ok: bool, why: &str);
    /// Uma decisão sobre `listen` na porta local `port`.
    fn listen(&mut self, client: u32, port: u16, ok: bool, why: &str);
    /// Uma conexão de entrada de `peer`, na porta local `port`, aceita ou
    /// recusada (taxa, limite de sockets).
    fn accept(&mut self, client: u32, peer: (Ip4, u16), port: u16, ok: bool, why: &str);
    /// O que o DNSSEC disse do nome resolvido: conferido, zona sem assinatura
    /// ou o motivo da recusa (T-854).
    fn dnssec(&mut self, name: &[u8], verdict: &str) {
        let _ = (name, verdict);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    /// Aberto, sem destino.
    Idle,
    /// SYN enviado.
    Connecting,
    /// TCP aberto ou UDP com destino.
    Connected,
    /// TCP escutando.
    Listening,
    /// Esperando o DNS para decidir o endereço.
    Resolving,
    /// Acabou (erro ou fechado pelo outro lado e avisado): só `close`.
    Dead,
}

struct Sock<R> {
    owner: u32,
    proto: Proto,
    rings: R,
    st: St,
    conn: Option<ConnId>,
    lport: u16,
    peer: (Ip4, u16),
    /// Já avisou o fim do fluxo.
    eof_sent: bool,
    /// Datagrama que não saiu por falta de MAC ou de vaga: tenta de novo.
    held: Option<Vec<u8>>,
    /// Escuta (`St::Listening`) e a conexão que espera `accept`.
    listener: Option<ListenId>,
    pending: Option<ConnId>,
    /// O número do socket (o índice na tabela).
    slot: u32,
    /// O nome pedido por `connect_name`.
    name: Option<Name>,
    /// Badge de quem usa o socket em nome do dono (`open_for`; ADR 0080).
    holder: Option<u64>,
}

struct Client {
    id: u32,
    generation: u32,
    policy: Policy,
    open: u16,
    /// Balde de fichas da taxa de conexões novas, em milésimos de ficha.
    milli: u32,
    stamp: u64,
}

impl Client {
    /// Gasta uma ficha da taxa (`rate=` conexões por segundo, com rajada de
    /// uma volta inteira); `false` se acabaram.
    fn take_token(&mut self, now: u64) -> bool {
        let rate = u64::from(self.policy.max_rate());
        let cap = rate * 1000;
        let gain = now.saturating_sub(self.stamp).saturating_mul(rate) / 1_000_000;
        self.stamp = now;
        let milli = (u64::from(self.milli) + gain).min(cap);
        if milli >= 1000 {
            self.milli = u32::try_from(milli - 1000).unwrap_or(0);
            true
        } else {
            self.milli = u32::try_from(milli).unwrap_or(0);
            false
        }
    }
}

/// A tabela de sockets.
pub struct Table<R: Rings> {
    socks: Vec<Option<Sock<R>>>,
    clients: Vec<Client>,
    udp_ports: Ephemeral,
    resolver: Resolver,
    /// Respostas do cache do DNS, entregues na próxima volta.
    cached: Vec<(u32, Answer)>,
    /// O servidor DoT configurado (`netd.dns`): o único destino que a regra
    /// `dns=upstream` da política abre.
    upstream: Option<(Ip4, u16)>,
}

const fn split(badge: u64) -> (u32, u32) {
    ((badge & 0xFFFF_FFFF) as u32, (badge >> 32) as u32)
}

impl<R: Rings> Default for Table<R> {
    fn default() -> Self {
        Self::new()
    }
}

impl<R: Rings> Table<R> {
    /// Tabela vazia.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            socks: Vec::new(),
            clients: Vec::new(),
            udp_ports: Ephemeral::new(),
            resolver: Resolver::new(),
            cached: Vec::new(),
            upstream: None,
        }
    }

    /// Liga o DNS seguro (T-730; ADR 0076): `upstream` é o servidor DoT, e
    /// `plain` é `claro=permite`.
    pub const fn set_dns(&mut self, upstream: Option<(Ip4, u16)>, plain: bool) {
        self.upstream = upstream;
        self.resolver.set_secure(plain);
    }

    /// Liga a validação DNSSEC do resolvedor (`anchor`: no lugar da raiz).
    pub fn set_dnssec(&mut self, anchor: Option<RootKey>) {
        self.resolver.set_dnssec(anchor);
    }

    /// A hora de parede que o DNSSEC pede.
    pub fn set_wall(&mut self, unix: Option<u32>) {
        self.resolver.set_wall(unix);
    }

    /// O cliente do `badge` tem a regra `dns=upstream` (o enlace do DNS
    /// seguro é só do `tlsd`).
    #[must_use]
    pub fn dns_link_allowed(&mut self, badge: u64) -> bool {
        self.client_mut(badge)
            .is_some_and(|c| c.policy.dns_upstream())
    }

    /// O servidor DoT configurado.
    #[must_use]
    pub const fn upstream(&self) -> Option<(Ip4, u16)> {
        self.upstream
    }

    /// O enlace DoT está no ar.
    #[must_use]
    pub const fn dot_up(&self) -> bool {
        self.resolver.dot_up()
    }

    /// O enlace DoT subiu (`up`) ou caiu.
    pub fn dot_link(&mut self, up: bool, now: u64) {
        self.resolver.dot_link(up, now);
    }

    /// A próxima consulta DNS (sem o prefixo de tamanho) para o enlace.
    #[must_use]
    pub fn dot_out_peek(&self) -> Option<&[u8]> {
        self.resolver.dot_out_peek()
    }

    /// Tira a consulta que [`Table::dot_out_peek`] mostrou.
    pub fn dot_out_pop(&mut self) {
        self.resolver.dot_out_pop();
    }

    /// Tira da fila as cópias de uma consulta já respondida.
    pub fn dot_out_drop(&mut self, msg: &[u8]) {
        self.resolver.dot_out_drop(msg);
    }

    /// Uma mensagem DNS inteira que voltou do enlace.
    pub fn dot_message(&mut self, msg: &[u8]) {
        self.resolver.dot_message(msg);
    }

    /// O cliente do `badge` (serviço e geração) tem política registrada.
    #[must_use]
    pub fn knows(&self, badge: u64) -> bool {
        let (id, generation) = split(badge);
        self.clients
            .iter()
            .any(|c| c.id == id && c.generation == generation)
    }

    /// Registra a política do cliente do `badge`. Uma geração nova do mesmo
    /// serviço (o cliente reiniciou) fecha o que a anterior deixou aberto
    /// (ADR 0068, item 6). A política vazia ([`Policy::DENY`]) é "sem
    /// `NetAccess`".
    pub fn set_policy(&mut self, stack: &mut Stack, badge: u64, policy: Policy, now: u64) {
        let (id, generation) = split(badge);
        self.forget(stack, id, now);
        self.clients.push(Client {
            id,
            generation,
            policy,
            open: 0,
            milli: u32::from(policy.max_rate()) * 1000,
            stamp: now,
        });
    }

    /// Os badges dos clientes com socket aberto: quem o `netd` precisa
    /// saber se continua vivo.
    pub fn holders(&self) -> impl Iterator<Item = u64> + '_ {
        self.clients
            .iter()
            .filter(|c| c.open > 0)
            .map(|c| (u64::from(c.generation) << 32) | u64::from(c.id))
    }

    /// Marca o socket `sock` do cliente `badge` como usado por `holder`, o
    /// badge do intermediário (ADR 0080). Não dá direito nenhum a ele.
    ///
    /// # Errors
    ///
    /// [`Error::BadRequest`].
    pub fn set_holder(&mut self, badge: u64, sock: u32, holder: u64) -> Result<(), Error> {
        self.sock_mut(badge, sock).map(|s| s.holder = Some(holder))
    }

    /// Os badges dos intermediários com socket em uso; pode repetir.
    pub fn intermediaries(&self) -> impl Iterator<Item = u64> + '_ {
        self.socks.iter().flatten().filter_map(|s| s.holder)
    }

    /// O intermediário `holder` morreu: reinicia (RST) só os sockets que ele
    /// usava. Os donos seguem com a política e os demais (ADR 0080).
    pub fn drop_holder(&mut self, stack: &mut Stack, holder: u64, now: u64) -> usize {
        self.abort_where(stack, now, |s| s.holder == Some(holder))
    }

    /// O serviço `id` morreu: reinicia (RST) as conexões dele, solta os
    /// anéis e esquece a política (ADR 0068, item 6). Devolve quantos
    /// sockets fechou.
    pub fn forget(&mut self, stack: &mut Stack, id: u32, now: u64) -> usize {
        let closed = self.abort_where(stack, now, |s| s.owner == id);
        self.clients.retain(|c| c.id != id);
        closed
    }

    fn abort_where(
        &mut self,
        stack: &mut Stack,
        now: u64,
        dead: impl Fn(&Sock<R>) -> bool,
    ) -> usize {
        let mut closed = 0;
        for i in 0..self.socks.len() {
            if let Some(s) = self.socks[i].take_if(|s| dead(s)) {
                if let (Proto::Tcp, Some(conn)) = (s.proto, s.conn) {
                    stack.tcp.abort(conn);
                }
                drop(self.release(stack, s, now));
                closed += 1;
            }
        }
        closed
    }

    fn client_mut(&mut self, badge: u64) -> Option<&mut Client> {
        let (id, generation) = split(badge);
        self.clients
            .iter_mut()
            .find(|c| c.id == id && c.generation == generation)
    }

    fn sock_mut(&mut self, badge: u64, sock: u32) -> Result<&mut Sock<R>, Error> {
        let (id, _) = split(badge);
        self.socks
            .get_mut(usize::try_from(sock).map_err(|_| Error::BadRequest)?)
            .and_then(Option::as_mut)
            .filter(|s| s.owner == id)
            .ok_or(Error::BadRequest)
    }

    /// Abre um socket de `proto`. `make` cria os anéis dado o índice da vaga
    /// (o `netd` deriva dele onde mapeá-los) e roda só depois das conferências
    /// de política e de limite. Devolve o número do socket (o índice).
    ///
    /// # Errors
    ///
    /// [`Error::Denied`] sem política (ou sem `conns`), [`Error::Limit`] e o
    /// erro de `make`.
    pub fn open<F: FnOnce(usize) -> Result<R, Error>>(
        &mut self,
        badge: u64,
        proto: Proto,
        make: F,
    ) -> Result<u32, Error> {
        let (id, _) = split(badge);
        let c = self.client_mut(badge).ok_or(Error::Denied)?;
        if c.policy.max_sockets() == 0 {
            return Err(Error::Denied);
        }
        if c.open >= c.policy.max_sockets() {
            return Err(Error::Limit);
        }
        let slot = match self.socks.iter().position(Option::is_none) {
            Some(i) => i,
            None if self.socks.len() < MAX_SOCKETS => {
                self.socks.push(None);
                self.socks.len() - 1
            }
            None => return Err(Error::Limit),
        };
        let rings = make(slot)?;
        if let Some(c) = self.client_mut(badge) {
            c.open += 1;
        }
        self.socks[slot] = Some(Sock {
            owner: id,
            proto,
            rings,
            st: St::Idle,
            conn: None,
            lport: 0,
            peer: ([0; 4], 0),
            eof_sent: false,
            held: None,
            listener: None,
            pending: None,
            slot: u32::try_from(slot).map_err(|_| Error::Limit)?,
            name: None,
            holder: None,
        });
        u32::try_from(slot).map_err(|_| Error::Limit)
    }

    /// Os anéis do socket `sock` do cliente `badge`.
    ///
    /// # Errors
    ///
    /// [`Error::BadRequest`].
    pub fn rings_mut(&mut self, badge: u64, sock: u32) -> Result<&mut R, Error> {
        self.sock_mut(badge, sock).map(|s| &mut s.rings)
    }

    /// Há socket aberto (o `netd` olha os anéis com mais frequência).
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.socks.iter().any(Option::is_some)
    }

    /// Define o destino: UDP guarda o par, TCP começa a conexão (o evento
    /// [`EV_CONNECTED`] avisa a abertura). A política decide por endereço e
    /// porta; cada decisão vai para a auditoria.
    ///
    /// # Errors
    ///
    /// [`Error::Denied`], [`Error::BadRequest`], [`Error::Busy`] e
    /// [`Error::NoRoute`].
    #[allow(clippy::too_many_arguments, reason = "o que um connect precisa")]
    pub fn connect<A: Audit>(
        &mut self,
        stack: &mut Stack,
        audit: &mut A,
        badge: u64,
        sock: u32,
        ip: Ip4,
        port: u16,
        now: u64,
        random: u32,
    ) -> Result<(), Error> {
        let (id, _) = split(badge);
        let policy = self
            .client_mut(badge)
            .map(|c| c.policy)
            .ok_or(Error::Denied)?;
        let s = self.sock_mut(badge, sock)?;
        let proto = s.proto;
        if s.st != St::Idle {
            return Err(Error::Busy);
        }
        // Grupo, difusão e "este endereço" nunca são destino de um cliente.
        if port == 0 || ip == [0; 4] || ip[0] >= 224 {
            audit.decision(id, proto, ip, port, false, "destino inválido");
            return Err(Error::BadRequest);
        }
        // `dns=upstream` abre só o servidor DoT do `netd.dns` (ADR 0076).
        let dot = policy.dns_upstream() && proto == Proto::Tcp && self.upstream == Some((ip, port));
        if !dot && !policy.allows_ip(proto, ip, port) {
            audit.decision(id, proto, ip, port, false, "fora da política");
            return Err(Error::Denied);
        }
        if !self.client_mut(badge).is_some_and(|c| c.take_token(now)) {
            audit.decision(id, proto, ip, port, false, "taxa de conexões");
            return Err(Error::Limit);
        }
        audit.decision(
            id,
            proto,
            ip,
            port,
            true,
            if dot { "enlace DoT" } else { "política" },
        );
        let slot = usize::try_from(sock).map_err(|_| Error::BadRequest)?;
        self.begin(stack, slot, ip, port, now, random)
    }

    /// Começa a conexão (TCP) ou fixa o par (UDP) do socket `slot`, que já
    /// passou pela política.
    fn begin(
        &mut self,
        stack: &mut Stack,
        slot: usize,
        ip: Ip4,
        port: u16,
        now: u64,
        random: u32,
    ) -> Result<(), Error> {
        let proto = self
            .socks
            .get(slot)
            .and_then(Option::as_ref)
            .ok_or(Error::BadRequest)?
            .proto;
        match proto {
            Proto::Tcp => {
                let conn = stack
                    .tcp
                    .connect(ip, port, now, random)
                    .map_err(|_| Error::NoRoute)?;
                if let Some(s) = self.socks[slot].as_mut() {
                    s.conn = Some(conn);
                    s.st = St::Connecting;
                }
            }
            Proto::Udp => {
                let lport = self.udp_ports.alloc(random).ok_or(Error::NoRoute)?;
                if let Some(s) = self.socks[slot].as_mut() {
                    s.lport = lport;
                    s.st = St::Connected;
                }
            }
        }
        if let Some(s) = self.socks[slot].as_mut() {
            s.peer = (ip, port);
        }
        Ok(())
    }

    /// Como [`Table::connect`], mas por nome: a política é a do nome
    /// (`connect=<proto>:<nome>:<portas>`), o DNS decide o endereço e o
    /// resultado chega pelo `rx` (o evento [`EV_CONNECTED`] ou [`EV_ERROR`]
    /// com [`EV_ERR_NAME`] ou [`EV_ERR_REBIND`]). Um nome que resolve só
    /// para endereço interno (loopback, privado, *link-local*) é recusado,
    /// salvo se a política também lista aquele endereço: é o *DNS rebinding*
    /// (ADR 0068, item 3).
    ///
    /// # Errors
    ///
    /// [`Error::Denied`], [`Error::BadRequest`], [`Error::Busy`],
    /// [`Error::Limit`] (taxa, ou consultas demais) e [`Error::NoRoute`]
    /// (sem servidor DNS).
    #[allow(clippy::too_many_arguments, reason = "o que um connect precisa")]
    pub fn connect_name<A: Audit, L: Link>(
        &mut self,
        stack: &mut Stack,
        link: &mut L,
        audit: &mut A,
        badge: u64,
        sock: u32,
        text: &[u8],
        port: u16,
        now: u64,
        random: (u32, u32),
    ) -> Result<(), Error> {
        let (id, _) = split(badge);
        let policy = self
            .client_mut(badge)
            .map(|c| c.policy)
            .ok_or(Error::Denied)?;
        let s = self.sock_mut(badge, sock)?;
        let proto = s.proto;
        if s.st != St::Idle {
            return Err(Error::Busy);
        }
        let Some(name) = Name::new(text).filter(|_| port != 0) else {
            audit.name(id, proto, text, port, false, "nome inválido");
            return Err(Error::BadRequest);
        };
        if !policy.allows_name(proto, name.as_bytes(), port) {
            audit.name(id, proto, name.as_bytes(), port, false, "fora da política");
            return Err(Error::Denied);
        }
        if !self.client_mut(badge).is_some_and(|c| c.take_token(now)) {
            audit.name(id, proto, name.as_bytes(), port, false, "taxa de conexões");
            return Err(Error::Limit);
        }
        audit.name(id, proto, name.as_bytes(), port, true, "política");
        let slot = usize::try_from(sock).map_err(|_| Error::BadRequest)?;
        if let Some(s) = self.socks[slot].as_mut() {
            s.peer = ([0; 4], port);
            s.name = Some(name);
        }
        if let Some(answer) = self.resolver.lookup(&name, now) {
            // O cache responde na hora; o resultado vira evento na volta.
            self.set_resolving(slot);
            self.resolver_done_push(slot, answer);
            return Ok(());
        }
        let (dns, n) = stack.dns_servers();
        self.resolver
            .start(
                stack,
                link,
                &mut self.udp_ports,
                &dns[..n],
                name,
                sock,
                now,
                random,
            )
            .map_err(|e| match e {
                StartError::Busy => Error::Limit,
                StartError::NoServer | StartError::NoPort => Error::NoRoute,
            })?;
        self.set_resolving(slot);
        Ok(())
    }

    fn set_resolving(&mut self, slot: usize) {
        if let Some(s) = self.socks[slot].as_mut() {
            s.st = St::Resolving;
        }
    }

    /// O resultado do DNS (do cache) entra na fila do resolvedor.
    fn resolver_done_push(&mut self, slot: usize, answer: Answer) {
        self.cached.push((u32::try_from(slot).unwrap_or(0), answer));
    }

    /// Aplica o resultado do DNS ao socket `slot`: conecta ao primeiro
    /// endereço que a política aceita, ou avisa o erro.
    fn resolved<A: Audit>(
        &mut self,
        stack: &mut Stack,
        audit: &mut A,
        slot: u32,
        answer: Answer,
        now: u64,
        random: u32,
    ) {
        let Ok(i) = usize::try_from(slot) else { return };
        let Some(s) = self.socks.get(i).and_then(Option::as_ref) else {
            return;
        };
        if s.st != St::Resolving {
            return;
        }
        let (owner, proto, port) = (s.owner, s.proto, s.peer.1);
        let policy = self
            .clients
            .iter()
            .find(|c| c.id == owner)
            .map_or(Policy::DENY, |c| c.policy);
        let fail = |this: &mut Self, why: u8| {
            if let Some(s) = this.socks[i].as_mut() {
                s.st = St::Dead;
                event(s, EV_ERROR, why);
            }
        };
        let Answer::Addrs { addrs, n, secure } = answer else {
            if let Answer::Bogus(reason) = answer
                && let Some(name) = s.name
            {
                audit.dnssec(name.as_bytes(), reason.text());
            }
            let why = if answer == Answer::Unavailable {
                EV_ERR_DNS_SECURE
            } else {
                EV_ERR_NAME
            };
            fail(self, why);
            return;
        };
        let pick = addrs[..n.min(MAX_ADDRS)]
            .iter()
            .copied()
            .find(|&ip| !internal(ip) || policy.allows_ip(proto, ip, port));
        let Some(ip) = pick else {
            audit.decision(owner, proto, addrs[0], port, false, "rebinding");
            fail(self, EV_ERR_REBIND);
            return;
        };
        if let Some(name) = s.name {
            let verdict = if secure { "DNSSEC ok" } else { "sem DNSSEC" };
            audit.dnssec(name.as_bytes(), verdict);
        }
        audit.decision(owner, proto, ip, port, true, "nome resolvido");
        if let Some(s) = self.socks[i].as_mut() {
            s.st = St::Idle;
        }
        if self.begin(stack, i, ip, port, now, random).is_err() {
            fail(self, EV_ERR_NAME);
        }
    }

    /// Põe o socket TCP a escutar em `port`. Só vale com `listen=tcp:` na
    /// política do cliente (SDD 10.2): a entrada é bloqueada por padrão.
    ///
    /// # Errors
    ///
    /// [`Error::Denied`], [`Error::BadRequest`] (porta 0, socket UDP),
    /// [`Error::Busy`] (socket já em uso, ou porta ocupada).
    pub fn listen<A: Audit>(
        &mut self,
        stack: &mut Stack,
        audit: &mut A,
        badge: u64,
        sock: u32,
        port: u16,
    ) -> Result<(), Error> {
        let (id, _) = split(badge);
        let policy = self
            .client_mut(badge)
            .map(|c| c.policy)
            .ok_or(Error::Denied)?;
        let s = self.sock_mut(badge, sock)?;
        if s.proto != Proto::Tcp || port == 0 {
            return Err(Error::BadRequest);
        }
        if s.st != St::Idle {
            return Err(Error::Busy);
        }
        if !policy.allows_listen(port) {
            audit.listen(id, port, false, "fora da política");
            return Err(Error::Denied);
        }
        let l = stack
            .tcp
            .listen(port, LISTEN_BACKLOG)
            .map_err(|_| Error::Busy)?;
        audit.listen(id, port, true, "política");
        let s = self.sock_mut(badge, sock)?;
        s.listener = Some(l);
        s.lport = port;
        s.st = St::Listening;
        Ok(())
    }

    /// Liga a conexão que espera no socket `listener` ao socket `sock` (um
    /// TCP recém-aberto do mesmo cliente). A taxa de conexões novas vale
    /// aqui também: acima dela a conexão é reiniciada.
    ///
    /// # Errors
    ///
    /// [`Error::BadRequest`], [`Error::Busy`] (nada esperando, ou `sock` em
    /// uso) e [`Error::Limit`] (taxa).
    pub fn accept<A: Audit>(
        &mut self,
        stack: &mut Stack,
        audit: &mut A,
        badge: u64,
        listener: u32,
        sock: u32,
        now: u64,
    ) -> Result<(), Error> {
        let (id, _) = split(badge);
        let l = self.sock_mut(badge, listener)?;
        if l.st != St::Listening {
            return Err(Error::BadRequest);
        }
        let port = l.lport;
        let s = self.sock_mut(badge, sock)?;
        if s.proto != Proto::Tcp || listener == sock {
            return Err(Error::BadRequest);
        }
        if s.st != St::Idle {
            return Err(Error::Busy);
        }
        let l = self.sock_mut(badge, listener)?;
        let conn = l.pending.take().ok_or(Error::Busy)?;
        let peer = stack.tcp.remote(conn).unwrap_or(([0; 4], 0));
        if !self.client_mut(badge).is_some_and(|c| c.take_token(now)) {
            stack.tcp.abort(conn);
            audit.accept(id, peer, port, false, "taxa de conexões");
            return Err(Error::Limit);
        }
        audit.accept(id, peer, port, true, "escuta aprovada");
        let s = self.sock_mut(badge, sock)?;
        s.conn = Some(conn);
        s.peer = peer;
        s.lport = port;
        s.st = St::Connected;
        Ok(())
    }

    /// Fecha o socket e devolve os anéis (que o chamador solta).
    ///
    /// # Errors
    ///
    /// [`Error::BadRequest`].
    pub fn close(
        &mut self,
        stack: &mut Stack,
        badge: u64,
        sock: u32,
        now: u64,
    ) -> Result<R, Error> {
        self.sock_mut(badge, sock)?;
        let slot = usize::try_from(sock).map_err(|_| Error::BadRequest)?;
        let s = self.socks[slot].take().ok_or(Error::BadRequest)?;
        Ok(self.release(stack, s, now))
    }

    /// Solta o que o socket prende na pilha e no cliente.
    fn release(&mut self, stack: &mut Stack, s: Sock<R>, now: u64) -> R {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == s.owner) {
            c.open = c.open.saturating_sub(1);
        }
        if s.st == St::Resolving {
            self.resolver.cancel(s.slot, stack, &mut self.udp_ports);
            self.cached.retain(|c| c.0 != s.slot);
        }
        if let Some(l) = s.listener {
            // Reinicia o que ninguém aceitou.
            stack.tcp.unlisten(l);
        }
        match (s.proto, s.conn) {
            (Proto::Tcp, Some(conn)) => match stack.tcp.state(conn) {
                // Dados que o cliente não leu ficam perdidos: RST.
                Some(State::Established | State::CloseWait) if stack.tcp.recv_ready(conn) > 0 => {
                    stack.tcp.abort(conn);
                }
                Some(_) => stack.tcp.close(conn, now),
                None => {}
            },
            (Proto::Udp, _) if s.lport != 0 => self.udp_ports.release(s.lport),
            _ => {}
        }
        s.rings
    }

    /// Um passo dos sockets: leva os registros do `tx` ao UDP e ao TCP e o
    /// que chegou ao `rx`. Chamado a cada volta do laço do `netd`.
    pub fn pump<L: Link, A: Audit>(
        &mut self,
        stack: &mut Stack,
        link: &mut L,
        audit: &mut A,
        now: u64,
        random: u32,
    ) {
        // O DNS primeiro: um nome que resolveu vira conexão nesta volta.
        let (dns, n) = stack.dns_servers();
        self.resolver
            .poll(stack, link, &mut self.udp_ports, &dns[..n], now, random);
        let mut done = core::mem::take(&mut self.cached);
        done.extend(self.resolver.take_done());
        for (slot, answer) in done {
            self.resolved(stack, audit, slot, answer, now, random);
        }
        for i in 0..self.socks.len() {
            let Some(mut s) = self.socks[i].take() else {
                continue;
            };
            match s.proto {
                Proto::Tcp => pump_tcp(&mut s, stack, now),
                Proto::Udp => pump_udp(&mut s, stack, link, now),
            }
            self.socks[i] = Some(s);
        }
    }
}

/// Endereço que um nome público não deveria dar: o próprio host, rede
/// privada, *link-local*, "este" endereço, grupo e reservado.
const fn internal(ip: Ip4) -> bool {
    ip[0] == 0
        || ip[0] == 10
        || ip[0] == 127
        || (ip[0] == 100 && ip[1] >= 64 && ip[1] < 128)
        || (ip[0] == 169 && ip[1] == 254)
        || (ip[0] == 172 && ip[1] >= 16 && ip[1] < 32)
        || (ip[0] == 192 && ip[1] == 168)
        || ip[0] >= 224
}

fn event<R: Rings>(s: &mut Sock<R>, code: u8, arg: u8) {
    let _ = s.rings.push(KIND_EVENT, &[code, arg]);
}

const fn tcp_error(e: Option<TcpError>) -> u8 {
    match e {
        Some(TcpError::Refused) => EV_ERR_REFUSED,
        Some(TcpError::TimedOut) => EV_ERR_TIMEOUT,
        _ => EV_ERR_RESET,
    }
}

fn pump_listen<R: Rings>(s: &mut Sock<R>, stack: &mut Stack) {
    if s.pending.is_none()
        && let Some(l) = s.listener
        && let Some(conn) = stack.tcp.accept(l)
    {
        s.pending = Some(conn);
        event(s, EV_INCOMING, 0);
    }
}

fn pump_tcp<R: Rings>(s: &mut Sock<R>, stack: &mut Stack, now: u64) {
    if s.st == St::Listening {
        pump_listen(s, stack);
        return;
    }
    let Some(conn) = s.conn else { return };
    match s.st {
        St::Connecting => match stack.tcp.state(conn) {
            Some(State::Established | State::CloseWait) => {
                s.st = St::Connected;
                event(s, EV_CONNECTED, 0);
            }
            Some(State::SynSent | State::SynRcvd) => {}
            _ => {
                let why = tcp_error(stack.tcp.error(conn));
                stack.tcp.abort(conn);
                s.conn = None;
                s.st = St::Dead;
                event(s, EV_ERROR, why);
            }
        },
        St::Connected => {
            let mut buf = [0u8; MAX_RECORD];
            // Cliente → rede: só tira do anel o que cabe de uma vez no
            // buffer de envio; o resto espera no anel (contrapressão).
            while stack.tcp.send_space(conn) >= MAX_RECORD {
                match s.rings.pop(&mut buf) {
                    Ok(Some((KIND_DATA, n))) => {
                        let _ = stack.tcp.write(conn, &buf[..n], now);
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(RingError) => {
                        stack.tcp.abort(conn);
                        s.conn = None;
                        s.st = St::Dead;
                        event(s, EV_ERROR, EV_ERR_RING);
                        return;
                    }
                }
            }
            // Rede → cliente: só lê do TCP o que cabe no `rx`.
            loop {
                let ready = stack.tcp.recv_ready(conn);
                if ready == 0 {
                    break;
                }
                let want = ready.min(MAX_RX_RECORD);
                if !s.rings.fits(want) {
                    break;
                }
                match stack.tcp.read(conn, &mut buf[..want]) {
                    Ok(Read::Data(n)) => {
                        let _ = s.rings.push(KIND_DATA, &buf[..n]);
                    }
                    _ => break,
                }
            }
            if stack.tcp.recv_ready(conn) == 0 && !s.eof_sent {
                let mut one = [0u8; 1];
                match stack.tcp.read(conn, &mut one) {
                    Ok(Read::Eof) => {
                        s.eof_sent = true;
                        event(s, EV_PEER_CLOSED, 0);
                    }
                    Ok(Read::Data(_) | Read::WouldBlock) => {}
                    Err(e) => {
                        stack.tcp.abort(conn);
                        s.conn = None;
                        s.st = St::Dead;
                        event(s, EV_ERROR, tcp_error(Some(e)));
                    }
                }
            }
        }
        St::Idle | St::Dead | St::Listening | St::Resolving => {}
    }
}

fn pump_udp<R: Rings, L: Link>(s: &mut Sock<R>, stack: &mut Stack, link: &mut L, now: u64) {
    if s.st != St::Connected {
        return;
    }
    let mut buf = [0u8; MAX_RECORD];
    loop {
        let (ip, port) = s.peer;
        // Um datagrama que esperava MAC ou vaga vai antes dos novos.
        let len = if let Some(h) = s.held.take() {
            buf[..h.len()].copy_from_slice(&h);
            h.len()
        } else {
            match s.rings.pop(&mut buf) {
                Ok(Some((KIND_DATA, n))) => n,
                Ok(Some(_)) => continue,
                Ok(None) | Err(RingError) => return,
            }
        };
        match stack.send_udp(link, s.lport, ip, port, &buf[..len], now) {
            Err(SendError::Pending | SendError::Busy) => {
                s.held = Some(buf[..len].to_vec());
                return;
            }
            // Sem rota ou grande demais: o datagrama se perde, como no UDP.
            Ok(()) | Err(SendError::NoRoute | SendError::TooBig) => {}
        }
    }
}

impl<R: Rings> Upper for Table<R> {
    fn udp(&mut self, src: Ip4, sport: u16, dport: u16, data: &[u8]) -> bool {
        if self.resolver.udp(src, sport, dport, data) {
            return true;
        }
        let found = self.socks.iter_mut().flatten().find(|s| {
            s.proto == Proto::Udp
                && s.st == St::Connected
                && s.lport == dport
                && s.peer == (src, sport)
        });
        match found {
            Some(s) => {
                if s.rings.fits(data.len()) {
                    let _ = s.rings.push(KIND_DATA, data);
                }
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests;
