//! O enlace do DNS seguro no `netd` (T-730; ADR 0076).
//!
//! O `tlsd` mantém uma sessão TLS com o servidor `DoT` e a entrega ao `netd`
//! por dois anéis (`socket.oidl`, `attach_dns`): o `netd` escreve as
//! consultas no anel que o `tlsd` cria e lê as respostas do anel que ele
//! mesmo cria. Os dois levam bytes do fluxo `DoT` (RFC 7858): aqui se põe o
//! prefixo de 2 bytes de tamanho em cada consulta e se juntam as respostas
//! com o `odot::FrameReader`. O `tlsd` é um cano e não lê DNS; quem confere ID,
//! pergunta e cadeia é o resolvedor do `onet`, que trata a resposta como
//! entrada hostil.
//!
//! Com `doh=` no `netd.dns` (T-853; ADR 0090, item 7) os mesmos anéis levam
//! HTTP/1.1: cada consulta vai num `POST` do `ohttp::doh`, um por vez, e o
//! `tlsd` segue sem ler nada.
//!
//! O `netd` nunca chama o `tlsd`: o grafo de chamadas síncronas tem uma
//! direção só (ADR 0076, item 1).

use odot::FrameReader;
use ohttp::doh;
use onet::dnscfg::{DnsConfig, DohPath};
use onet::sock::Table;
use ostd::boxed::Box;
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::vec;
use ostd::vec::Vec;

use crate::rings::SockRings;

/// Bytes de dados de cada anel do enlace.
pub const RING_BYTES: u32 = 8192;
/// `kind` do anel de respostas, que o `netd` cria (ADR 0036).
const RESP_KIND: u16 = 0x0E12;
/// Onde os dois anéis ficam mapeados.
const VA_RESP: u64 = 0x30_0300_0000;
const VA_QUERIES: u64 = 0x30_0300_8000;
/// Bit que o `netd` sinaliza na `Notification` do `tlsd`.
const WAKE_BIT: u64 = 1;
/// Registros dos anéis.
const KIND_DATA: u16 = 1;
const KIND_EVENT: u16 = 2;
/// Evento do `tlsd` no anel de respostas: a sessão fechou ou falhou.
const EV_ENDED: u8 = 2;
/// Evento do `netd` no anel de consultas: o fluxo das respostas perdeu o
/// compasso (prefixo de tamanho absurdo); o `tlsd` refaz a sessão.
const EV_RESET: u8 = 1;
/// Buffer de uma resposta: 8 KiB e o prefixo. A cadeia do DNSSEC traz
/// `DNSKEY` e negações que passam de 1 KiB.
const ANSWER_BUF: usize = 2 + 8192;
/// Maior consulta que o resolvedor monta (um datagrama DNS clássico).
const MAX_QUERY: usize = onet::dns::MAX_UDP;
/// Maior `POST` do `DoH`: a consulta e a cabeça HTTP.
const MAX_REQUEST: usize = MAX_QUERY + 384;
/// Espera pela resposta de um `POST` antes de refazer a sessão: o tempo em
/// que o resolvedor desiste da consulta.
const DOH_WAIT_NS: u64 = 3_000_000_000;

/// Por que o enlace não subiu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachError {
    /// Capabilities fora do combinado.
    BadRequest,
    /// Sem memória para o anel de respostas.
    Quota,
}

/// Um enlace: os dois anéis e as capabilities que os seguram.
struct Link {
    /// Quem o criou (o badge do `tlsd`); só ele pega os anéis.
    badge: u64,
    id: u32,
    queries: Producer,
    responses: Consumer,
    q_obj: Handle,
    wake: Handle,
    r_obj: Handle,
}

impl Drop for Link {
    fn drop(&mut self) {
        // Os mapeamentos saem com `queries` e `responses` (campos); as
        // capabilities ficam por conta daqui.
        for h in [self.q_obj, self.wake, self.r_obj] {
            let _ = ostd::cap::delete(h);
        }
    }
}

/// O lado HTTP do enlace, quando o servidor é `DoH`.
struct Doh {
    path: DohPath,
    host: [u8; 80],
    host_len: usize,
    reader: doh::Reader<Box<[u8]>, Box<[u8]>>,
    /// Prazo do pedido sem resposta; `None` não há pedido em voo.
    deadline: Option<u64>,
    /// A consulta em voo.
    sent: Vec<u8>,
    /// Uma recusa do servidor vai ao log só uma vez.
    warned: bool,
}

impl Doh {
    fn new(cfg: &DnsConfig) -> Option<Box<Self>> {
        let up = cfg.upstream?;
        let mut host = [0; 80];
        let host_len = up.authority(&mut host)?.len();
        Some(Box::new(Self {
            path: up.doh?,
            host,
            host_len,
            // No heap: 12 KiB na pilha derrubam o `netd`.
            reader: doh::Reader::new(
                vec![0; doh::MAX_HEAD].into_boxed_slice(),
                vec![0; doh::MAX_ANSWER].into_boxed_slice(),
            ),
            deadline: None,
            sent: Vec::new(),
            warned: false,
        }))
    }

    /// Enlace novo ou caído: nada em voo.
    fn reset(&mut self) {
        self.reader.clear();
        self.deadline = None;
    }

    /// Bytes que o servidor mandou. `false`: a conexão não serve mais.
    fn receive(&mut self, data: &[u8], table: &mut Table<SockRings>) -> bool {
        // Resposta sem pedido é erro do servidor (ou um aviso de que vai
        // fechar).
        if self.deadline.is_none() {
            return false;
        }
        match self.reader.push(data) {
            Ok(false) => true,
            Ok(true) => {
                if let Some(msg) = self.reader.message() {
                    table.dot_message(msg);
                    table.dot_out_drop(&self.sent);
                } else if !self.warned {
                    self.warned = true;
                    ostd::debug::print_fmt(format_args!(
                        "netd: dns: DoH recusou (status {})",
                        self.reader.status().unwrap_or(0)
                    ));
                }
                let keep = !self.reader.closes();
                self.reset();
                keep
            }
            Err(_) => false,
        }
    }

    /// Manda a próxima consulta, se não há outra em voo. `false`: a resposta
    /// venceu o prazo.
    fn send(&mut self, table: &mut Table<SockRings>, queries: &mut Producer, now: u64) -> bool {
        if let Some(at) = self.deadline {
            return now < at;
        }
        let Some(q) = table.dot_out_peek() else {
            return true;
        };
        let host = core::str::from_utf8(&self.host[..self.host_len]).unwrap_or("");
        let mut frame = [0u8; MAX_REQUEST];
        // Nome que não cabe num `Host` não é mandado: a consulta vence
        // sozinha.
        if let Ok(n) = doh::write_query(host, self.path.as_str(), q, &mut frame) {
            if !queries.fits(n) || queries.push(KIND_DATA, &frame[..n]).is_err() {
                return true;
            }
            self.deadline = Some(now.saturating_add(DOH_WAIT_NS));
            self.sent = q.to_vec();
        }
        table.dot_out_pop();
        true
    }
}

/// O estado do DNS seguro do `netd`.
pub struct DnsLink {
    cfg: DnsConfig,
    link: Option<Link>,
    next_id: u32,
    reader: FrameReader<ANSWER_BUF>,
    /// `Some` se o servidor é `DoH`; senão o fluxo é `DoT`.
    doh: Option<Box<Doh>>,
}

impl DnsLink {
    /// Sem enlace, com a configuração de `netd.dns`.
    #[must_use]
    pub fn new(cfg: DnsConfig) -> Self {
        let doh = Doh::new(&cfg);
        Self {
            cfg,
            doh,
            link: None,
            next_id: 1,
            reader: FrameReader::new(),
        }
    }

    /// A configuração.
    #[must_use]
    pub const fn config(&self) -> &DnsConfig {
        &self.cfg
    }

    /// O nome do servidor em ASCII, ou vazio.
    #[must_use]
    pub fn name_bytes(&self) -> &[u8] {
        self.cfg
            .upstream
            .as_ref()
            .and_then(|d| d.name.as_ref())
            .map_or(&[], |n| n.as_bytes())
    }

    /// O SHA-256 do SPKI do servidor, ou vazio.
    #[must_use]
    pub fn pin_bytes(&self) -> &[u8] {
        self.cfg
            .upstream
            .as_ref()
            .and_then(|d| d.pin.as_ref())
            .map_or(&[], |p| p.as_slice())
    }

    /// Como o resolvedor consulta agora (`Config.dns_mode`): 0 seguro, 1
    /// indisponível com servidor configurado (o enlace ainda não subiu), 2 em
    /// claro, 3 indisponível por falta de servidor configurado.
    #[must_use]
    pub fn mode(&self, table: &Table<SockRings>) -> u8 {
        if table.dot_up() {
            0
        } else if self.cfg.plain {
            2
        } else if self.cfg.upstream.is_some() {
            1
        } else {
            3
        }
    }

    /// O enlace do `badge` com este `id` existe: devolve o anel de respostas.
    #[must_use]
    pub fn responses_object(&self, badge: u64, id: u32) -> Option<Handle> {
        self.link
            .as_ref()
            .filter(|l| l.badge == badge && l.id == id)
            .map(|l| l.r_obj)
    }

    /// Liga o enlace que o `tlsd` ofereceu: `q_obj` é o anel de consultas
    /// (que o `tlsd` criou) e `wake` a `Notification` dele. Um enlace novo
    /// substitui o anterior. Em erro as duas capabilities continuam com
    /// quem chama.
    ///
    /// # Errors
    ///
    /// [`AttachError`].
    #[allow(clippy::too_many_arguments, reason = "o que um `attach_dns` precisa")]
    pub fn attach(
        &mut self,
        table: &mut Table<SockRings>,
        quota: Handle,
        ntfy: Handle,
        badge: u64,
        q_obj: Handle,
        wake: Handle,
        now: u64,
    ) -> Result<u32, AttachError> {
        let q_ok = ostd::cap::info(q_obj).is_ok_and(|i| {
            i.object_type == ObjectType::MemoryObject
                && i.rights
                    .contains(Rights::MAP | Rights::READ | Rights::WRITE)
        });
        let wake_ok = ostd::cap::info(wake).is_ok_and(|i| {
            i.object_type == ObjectType::Notification && i.rights.contains(Rights::SIGNAL)
        });
        if !q_ok || !wake_ok {
            return Err(AttachError::BadRequest);
        }
        // O enlace velho sai antes: os dois usam as mesmas vagas de mapeamento.
        self.down(table, now, false);
        let r_obj = ostd::cap::create(
            quota,
            ObjectType::MemoryObject,
            ostd::ring::object_bytes(RING_BYTES),
        )
        .map_err(|_| AttachError::Quota)?;
        let built = Consumer::create(r_obj, VA_RESP, RING_BYTES, RESP_KIND, ntfy).and_then(|r| {
            Producer::open(q_obj, VA_QUERIES, RING_BYTES, wake, WAKE_BIT).map(|q| (r, q))
        });
        let Ok((responses, queries)) = built else {
            let _ = ostd::cap::delete(r_obj);
            return Err(AttachError::BadRequest);
        };
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.reader.clear();
        if let Some(d) = &mut self.doh {
            d.reset();
        }
        self.link = Some(Link {
            badge,
            id,
            queries,
            responses,
            q_obj,
            wake,
            r_obj,
        });
        table.dot_link(true, now);
        Ok(id)
    }

    /// Derruba o enlace (`reset`: avisa o `tlsd` antes, no anel de
    /// consultas).
    fn down(&mut self, table: &mut Table<SockRings>, now: u64, reset: bool) {
        if let Some(mut l) = self.link.take() {
            if reset {
                let _ = l.queries.push(KIND_EVENT, &[EV_RESET, 0]);
            }
            drop(l);
            table.dot_link(false, now);
        }
    }

    /// Um passo: as respostas que chegaram vão ao resolvedor e as consultas
    /// dele vão para o enlace. Chamado a cada volta do laço.
    pub fn step(&mut self, table: &mut Table<SockRings>, now: u64) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        let mut buf = [0u8; 4096];
        let mut broken = false;
        let mut ended = false;
        'rx: loop {
            match link.responses.pop(&mut buf) {
                Ok(Some((KIND_DATA, n))) => {
                    if let Some(d) = &mut self.doh {
                        if !d.receive(&buf[..n], table) {
                            broken = true;
                            break;
                        }
                        continue;
                    }
                    let mut at = 0;
                    while at < n {
                        let Ok(used) = self.reader.feed(&buf[at..n]) else {
                            broken = true;
                            break 'rx;
                        };
                        at += used;
                        if let Some(msg) = self.reader.message() {
                            table.dot_message(msg);
                            self.reader.clear();
                        } else if used == 0 {
                            break;
                        }
                    }
                }
                Ok(Some((KIND_EVENT, 2))) if buf[0] == EV_ENDED || buf[0] == 3 => {
                    ended = true;
                    break;
                }
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    broken = true;
                    break;
                }
            }
        }
        if !broken && !ended {
            if let Some(d) = &mut self.doh {
                broken = !d.send(table, &mut link.queries, now);
            } else {
                let mut frame = [0u8; 2 + MAX_QUERY];
                while let Some(q) = table.dot_out_peek() {
                    let n = q.len().min(MAX_QUERY);
                    frame[..2].copy_from_slice(&u16::try_from(n).unwrap_or(0).to_be_bytes());
                    frame[2..2 + n].copy_from_slice(&q[..n]);
                    if !link.queries.fits(2 + n)
                        || link.queries.push(KIND_DATA, &frame[..2 + n]).is_err()
                    {
                        break;
                    }
                    table.dot_out_pop();
                }
            }
        }
        if broken || ended {
            self.down(table, now, broken);
        }
    }
}
