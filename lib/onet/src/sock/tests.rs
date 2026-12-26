//! Os sockets contra uma segunda pilha, ligadas por uma "rede" de mentira.

use alloc::collections::VecDeque;
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use super::*;
use crate::eth::Mac;
use crate::ip4::Config;
use crate::stack::NoUpper;
use crate::tcp::{Error as TcpError, State};

const CLI: Ip4 = [10, 0, 2, 15];
const SRV: Ip4 = [10, 0, 2, 2];
const BADGE: u64 = (1 << 32) | 7;

/// Anéis de mentira: o teste escreve no `tx` e lê o `rx`.
#[derive(Default)]
struct Mem {
    tx: VecDeque<(u16, Vec<u8>)>,
    rx: Vec<(u16, Vec<u8>)>,
    rx_bytes: usize,
    cap: usize,
    corrupt: bool,
}

#[derive(Clone)]
struct Fake(Rc<RefCell<Mem>>);

impl Fake {
    fn new(cap: usize) -> Self {
        Self(Rc::new(RefCell::new(Mem {
            cap,
            ..Mem::default()
        })))
    }

    fn send(&self, data: &[u8]) {
        self.0.borrow_mut().tx.push_back((KIND_DATA, data.to_vec()));
    }

    fn events(&self) -> Vec<(u8, u8)> {
        let m = self.0.borrow();
        m.rx.iter()
            .filter(|(k, _)| *k == KIND_EVENT)
            .map(|(_, d)| (d[0], d[1]))
            .collect()
    }

    fn data(&self) -> Vec<u8> {
        let m = self.0.borrow();
        m.rx.iter()
            .filter(|(k, _)| *k == KIND_DATA)
            .flat_map(|(_, d)| d.clone())
            .collect()
    }

    /// O cliente lê (e esvazia) o `rx`.
    fn drain(&self) -> Vec<u8> {
        let d = self.data();
        let mut m = self.0.borrow_mut();
        m.rx.retain(|(k, _)| *k != KIND_DATA);
        m.rx_bytes = 0;
        d
    }
}

impl Rings for Fake {
    fn pop(&mut self, buf: &mut [u8]) -> Result<Option<(u16, usize)>, RingError> {
        let mut m = self.0.borrow_mut();
        if m.corrupt {
            return Err(RingError);
        }
        Ok(m.tx.pop_front().map(|(k, d)| {
            buf[..d.len()].copy_from_slice(&d);
            (k, d.len())
        }))
    }

    fn fits(&mut self, len: usize) -> bool {
        let m = self.0.borrow();
        m.rx_bytes + len <= m.cap
    }

    fn push(&mut self, kind: u16, data: &[u8]) -> bool {
        if !self.fits(data.len()) {
            return false;
        }
        let mut m = self.0.borrow_mut();
        m.rx_bytes += data.len();
        m.rx.push((kind, data.to_vec()));
        true
    }
}

#[derive(Default)]
struct Wire(Vec<Vec<u8>>);

impl Link for Wire {
    fn send(&mut self, frame: &[u8]) -> bool {
        self.0.push(frame.to_vec());
        true
    }
}

/// Registra as decisões.
#[derive(Default)]
struct Log {
    dec: Vec<(u32, Proto, Ip4, u16, bool)>,
    /// `listen` e `accept`: (cliente, porta local, aceito, motivo).
    entrada: Vec<(u32, u16, bool, String)>,
    /// `connect` por nome: (cliente, nome, porta, aceito, motivo).
    nomes: Vec<(u32, String, u16, bool, String)>,
}

impl Audit for Log {
    fn decision(&mut self, client: u32, proto: Proto, ip: Ip4, port: u16, ok: bool, _: &str) {
        self.dec.push((client, proto, ip, port, ok));
    }

    fn listen(&mut self, client: u32, port: u16, ok: bool, why: &str) {
        self.entrada
            .push((client, port, ok, format!("listen: {why}")));
    }

    fn name(&mut self, client: u32, _: Proto, name: &[u8], port: u16, ok: bool, why: &str) {
        self.nomes.push((
            client,
            String::from_utf8_lossy(name).into_owned(),
            port,
            ok,
            why.to_string(),
        ));
    }

    fn accept(&mut self, client: u32, _: (Ip4, u16), port: u16, ok: bool, why: &str) {
        self.entrada
            .push((client, port, ok, format!("accept: {why}")));
    }
}

/// O outro lado: eco de UDP (porta 7) e de TCP (porta 7).
#[derive(Default)]
struct Echo {
    udp: Vec<(Ip4, u16, u16, Vec<u8>)>,
}

impl Upper for Echo {
    fn udp(&mut self, src: Ip4, sport: u16, dport: u16, data: &[u8]) -> bool {
        self.udp.push((src, sport, dport, data.to_vec()));
        true
    }
}

struct Net {
    a: Stack,
    b: Stack,
    wa: Wire,
    wb: Wire,
    echo: Echo,
    listen: usize,
    conns: Vec<usize>,
    t: Table<Fake>,
    now: u64,
    /// O que o servidor DNS (SRV:53) sabe: nome e endereço.
    zone: Vec<(&'static str, Ip4)>,
    log: Log,
}

impl Net {
    fn new() -> Self {
        let mut a = Stack::new(Mac([2, 0, 0, 0, 0, 1]));
        let mut b = Stack::new(Mac([2, 0, 0, 0, 0, 2]));
        let cfg = |ip| Config {
            ip,
            mask: [255, 255, 255, 0],
            gateway: SRV,
        };
        let (mut wa, mut wb) = (Wire::default(), Wire::default());
        a.set_config(&mut wa, cfg(CLI));
        b.set_config(&mut wb, cfg(SRV));
        a.set_dns(&[SRV]);
        let listen = b.tcp.listen(7, 4).unwrap();
        Self {
            a,
            b,
            wa,
            wb,
            echo: Echo::default(),
            listen,
            conns: Vec::new(),
            t: Table::new(),
            now: 1_000_000,
            zone: Vec::new(),
            log: Log::default(),
        }
    }

    fn allow(&mut self, text: &str) {
        let p = Policy::parse(text).unwrap();
        self.t.set_policy(&mut self.a, BADGE, p, self.now);
    }

    /// Roda `ms` milissegundos: os sockets, as duas pilhas e os quadros.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.now += 1_000_000;
            self.t
                .pump(&mut self.a, &mut self.wa, &mut self.log, self.now, 0x77);
            self.a.tick(&mut self.wa, self.now);
            self.b.tick(&mut self.wb, self.now);
            while let Some(c) = self.b.tcp.accept(self.listen) {
                self.conns.push(c);
            }
            let mut buf = [0u8; 4096];
            for &c in &self.conns {
                while let Ok(Read::Data(n)) = self.b.tcp.read(c, &mut buf) {
                    let _ = self.b.tcp.write(c, &buf[..n], self.now);
                }
            }
            // UDP: o eco devolve o datagrama.
            for (src, sport, dport, d) in core::mem::take(&mut self.echo.udp) {
                let d = if dport == 53 {
                    dns_answer(&d, &self.zone)
                } else {
                    d
                };
                let _ = self
                    .b
                    .send_udp(&mut self.wb, dport, src, sport, &d, self.now);
            }
            self.b.flush_tcp(&mut self.wb, self.now);
            for f in core::mem::take(&mut self.wa.0) {
                self.b.input(&mut self.wb, &mut self.echo, &f, self.now);
            }
            for f in core::mem::take(&mut self.wb.0) {
                self.a.input(&mut self.wa, &mut self.t, &f, self.now);
            }
        }
    }
}

fn open(n: &mut Net, proto: Proto) -> (u32, Fake) {
    let r = Fake::new(8192);
    let id = n.t.open(BADGE, proto, |_| Ok(r.clone())).unwrap();
    (id, r)
}

fn connect(n: &mut Net, id: u32, port: u16) -> Result<(), Error> {
    let mut log = Log::default();
    n.t.connect(&mut n.a, &mut log, BADGE, id, SRV, port, n.now, 0x1234)
}

#[test]
fn sem_politica_nao_abre_socket() {
    let mut n = Net::new();
    assert_eq!(
        n.t.open(BADGE, Proto::Tcp, |_| Ok(Fake::new(64))).err(),
        Some(Error::Denied)
    );
    n.t.set_policy(&mut n.a, BADGE, Policy::DENY, n.now);
    assert_eq!(
        n.t.open(BADGE, Proto::Tcp, |_| Ok(Fake::new(64))).err(),
        Some(Error::Denied)
    );
    assert!(n.t.knows(BADGE) && !n.t.knows(BADGE + 1 + (1 << 32)));
}

#[test]
fn tcp_com_politica_conecta_e_ecoa() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect(&mut n, id, 7), Ok(()));
    n.run(50);
    assert_eq!(r.events(), [(EV_CONNECTED, 0)]);
    let dados: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
    r.send(&dados[..1500]);
    r.send(&dados[1500..]);
    n.run(200);
    assert_eq!(r.drain(), dados);
}

#[test]
fn destino_fora_da_politica_e_negado_e_auditado() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7;connect=udp:10.0.2.3:53");
    let (id, _) = open(&mut n, Proto::Tcp);
    let mut log = Log::default();
    let mut go = |n: &mut Net, ip, port| {
        n.t.connect(&mut n.a, &mut log, BADGE, id, ip, port, n.now, 1)
    };
    assert_eq!(go(&mut n, SRV, 8), Err(Error::Denied));
    assert_eq!(go(&mut n, [10, 0, 2, 3], 7), Err(Error::Denied));
    assert_eq!(go(&mut n, [0; 4], 7), Err(Error::BadRequest));
    assert_eq!(go(&mut n, [255; 4], 7), Err(Error::BadRequest));
    // O que a política nega não gerou SYN nenhum.
    assert!(n.a.tcp.pop_out().is_none());
    assert_eq!(go(&mut n, SRV, 7), Ok(()));
    assert_eq!(go(&mut n, SRV, 7), Err(Error::Busy));
    let ok: Vec<bool> = log.dec.iter().map(|d| d.4).collect();
    assert_eq!(ok, [false, false, false, false, true]);
    assert_eq!(log.dec[0], (7, Proto::Tcp, SRV, 8, false));
}

#[test]
fn udp_vai_e_volta_so_do_par_conectado() {
    let mut n = Net::new();
    n.allow("connect=udp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Udp);
    assert_eq!(connect(&mut n, id, 7), Ok(()));
    r.send(b"ola");
    n.run(100);
    assert_eq!(r.drain(), b"ola");
    // Datagrama de outra porta de origem não entra.
    let lport = n.t.socks[0].as_ref().unwrap().lport;
    assert!(!n.t.udp(SRV, 9999, lport, b"intruso"));
    assert!(n.t.udp(SRV, 7, lport, b"certo"));
    assert_eq!(r.drain(), b"certo");
}

#[test]
fn conexao_recusada_vira_evento_de_erro() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:*");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect(&mut n, id, 8), Ok(()));
    n.run(200);
    assert_eq!(r.events(), [(EV_ERROR, EV_ERR_REFUSED)]);
}

#[test]
fn limite_de_sockets_e_de_outro_cliente() {
    let mut n = Net::new();
    n.allow("connect=tcp:*:*;conns=2");
    let (a, _) = open(&mut n, Proto::Tcp);
    let (b, _) = open(&mut n, Proto::Tcp);
    assert_eq!(
        n.t.open(BADGE, Proto::Tcp, |_| Ok(Fake::new(64))).err(),
        Some(Error::Limit)
    );
    n.t.close(&mut n.a, BADGE, a, n.now).unwrap();
    assert!(n.t.open(BADGE, Proto::Tcp, |_| Ok(Fake::new(64))).is_ok());
    // Outro serviço não mexe nos sockets do primeiro.
    let outro = (1 << 32) | 9;
    n.t.set_policy(
        &mut n.a,
        outro,
        Policy::parse("connect=tcp:*:*").unwrap(),
        n.now,
    );
    let mut log = Log::default();
    let r = n.t.connect(&mut n.a, &mut log, outro, b, SRV, 7, n.now, 1);
    assert_eq!(r, Err(Error::BadRequest));
    assert_eq!(
        n.t.close(&mut n.a, outro, b, n.now).err(),
        Some(Error::BadRequest)
    );
    // Número que não existe.
    assert_eq!(
        n.t.close(&mut n.a, BADGE, 99, n.now).err(),
        Some(Error::BadRequest)
    );
}

#[test]
fn geracao_nova_do_cliente_fecha_o_que_ficou() {
    let mut n = Net::new();
    n.allow("connect=tcp:*:*;conns=1");
    let _ = open(&mut n, Proto::Tcp);
    assert_eq!(
        n.t.open(BADGE, Proto::Tcp, |_| Ok(Fake::new(64))).err(),
        Some(Error::Limit)
    );
    // O cliente reiniciou: geração 2, mesma política.
    let novo = (2 << 32) | 7;
    assert!(!n.t.knows(novo));
    n.t.set_policy(
        &mut n.a,
        novo,
        Policy::parse("connect=tcp:*:*;conns=1").unwrap(),
        n.now,
    );
    assert!(n.t.open(novo, Proto::Tcp, |_| Ok(Fake::new(64))).is_ok());
    // O badge velho não vale mais.
    assert_eq!(
        n.t.open(BADGE, Proto::Tcp, |_| Ok(Fake::new(64))).err(),
        Some(Error::Denied)
    );
}

#[test]
fn anel_cheio_fecha_a_janela_e_nada_se_perde() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7");
    let r = Fake::new(2000);
    let id = n.t.open(BADGE, Proto::Tcp, |_| Ok(r.clone())).unwrap();
    assert_eq!(connect(&mut n, id, 7), Ok(()));
    n.run(50);
    let dados: Vec<u8> = (0..6000u32).map(|i| (i * 7 % 253) as u8).collect();
    for c in dados.chunks(1000) {
        r.send(c);
    }
    let mut got = Vec::new();
    for _ in 0..100 {
        n.run(20);
        // O cliente só lê de vez em quando: o anel (2000 bytes) enche e o TCP
        // segura o resto.
        assert!(r.data().len() <= 2000);
        got.extend(r.drain());
    }
    assert_eq!(got, dados);
}

#[test]
fn close_depois_de_dados_nao_lidos_reinicia() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect(&mut n, id, 7), Ok(()));
    n.run(50);
    r.send(b"abc");
    n.run(30);
    let rings = n.t.close(&mut n.a, BADGE, id, n.now).unwrap();
    drop(rings);
    n.run(300);
    // O socket e a conexão se foram dos dois lados.
    assert!(n.t.socks.iter().all(Option::is_none));
    assert!(n.a.tcp.pop_out().is_none());
}

#[test]
fn anel_de_transmissao_corrompido_derruba_so_aquele_socket() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    let (_, bom) = open(&mut n, Proto::Tcp);
    assert_eq!(connect(&mut n, id, 7), Ok(()));
    n.run(50);
    r.0.borrow_mut().corrupt = true;
    n.run(5);
    assert!(r.events().contains(&(EV_ERROR, EV_ERR_RING)));
    assert!(bom.events().is_empty());
    let _ = NoUpper;
}

/// Quem está do outro lado (`b`) conecta a `CLI:port`; o convidado (`a`)
/// só vê o que a política deixar escutar.
fn dial(n: &mut Net, port: u16) -> usize {
    n.b.tcp.connect(CLI, port, n.now, 0x5555).unwrap()
}

#[test]
fn entrada_sem_listen_e_reiniciada() {
    let mut n = Net::new();
    n.allow("connect=tcp:*:*;listen=tcp:8080");
    let c = dial(&mut n, 22);
    n.run(100);
    // Ninguém escuta na 22: a pilha responde RST e nada chega a socket algum.
    assert!(matches!(
        n.b.tcp.state(c),
        None | Some(State::Closed | State::TimeWait)
    ));
    assert_eq!(n.b.tcp.error(c), Some(TcpError::Refused));
}

#[test]
fn listen_so_nas_portas_da_politica() {
    let mut n = Net::new();
    n.allow("connect=tcp:*:*;listen=tcp:8080");
    let (a, _) = open(&mut n, Proto::Tcp);
    let (u, _) = open(&mut n, Proto::Udp);
    let mut log = Log::default();
    assert_eq!(
        n.t.listen(&mut n.a, &mut log, BADGE, a, 22),
        Err(Error::Denied)
    );
    assert_eq!(
        n.t.listen(&mut n.a, &mut log, BADGE, u, 8080),
        Err(Error::BadRequest)
    );
    assert_eq!(n.t.listen(&mut n.a, &mut log, BADGE, a, 8080), Ok(()));
    assert_eq!(
        n.t.listen(&mut n.a, &mut log, BADGE, a, 8080),
        Err(Error::Busy)
    );
    let ok: Vec<bool> = log.entrada.iter().map(|e| e.2).collect();
    assert_eq!(ok, [false, true]);
}

#[test]
fn sem_listen_na_politica_nada_escuta() {
    let mut n = Net::new();
    n.allow("connect=tcp:*:*");
    let (a, _) = open(&mut n, Proto::Tcp);
    let mut log = Log::default();
    assert_eq!(
        n.t.listen(&mut n.a, &mut log, BADGE, a, 8080),
        Err(Error::Denied)
    );
    assert_eq!(log.entrada.len(), 1);
}

#[test]
fn listen_aceita_e_ecoa() {
    let mut n = Net::new();
    n.allow("connect=tcp:*:*;listen=tcp:8080;conns=3");
    let (l, lr) = open(&mut n, Proto::Tcp);
    let mut log = Log::default();
    n.t.listen(&mut n.a, &mut log, BADGE, l, 8080).unwrap();
    let c = dial(&mut n, 8080);
    n.run(100);
    assert_eq!(lr.events(), [(EV_INCOMING, 0)]);
    let (s, sr) = open(&mut n, Proto::Tcp);
    n.t.accept(&mut n.a, &mut log, BADGE, l, s, n.now).unwrap();
    assert_eq!(
        n.t.accept(&mut n.a, &mut log, BADGE, l, s, n.now),
        Err(Error::Busy)
    );
    n.b.tcp.write(c, b"oi", n.now).unwrap();
    n.run(100);
    assert_eq!(sr.drain(), b"oi");
    sr.send(b"de volta");
    n.run(100);
    let mut buf = [0u8; 32];
    let Ok(Read::Data(k)) = n.b.tcp.read(c, &mut buf) else {
        panic!("sem dado");
    };
    assert_eq!(&buf[..k], b"de volta");
    assert_eq!(log.entrada.last().unwrap().3, "accept: escuta aprovada");
    // Fechar a escuta libera a porta.
    n.t.close(&mut n.a, BADGE, l, n.now).unwrap();
    let (l2, _) = open(&mut n, Proto::Tcp);
    assert_eq!(n.t.listen(&mut n.a, &mut log, BADGE, l2, 8080), Ok(()));
}

#[test]
fn taxa_de_conexoes_contem_so_quem_passa() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:*;rate=2;conns=8");
    // Outro serviço, com a mesma política, não gasta as fichas do primeiro.
    let outro = (1 << 32) | 9;
    n.t.set_policy(
        &mut n.a,
        outro,
        Policy::parse("connect=tcp:10.0.2.2:*;rate=2").unwrap(),
        n.now,
    );
    let mut log = Log::default();
    let mut tenta = |n: &mut Net, badge| {
        let r = Fake::new(64);
        let id = n.t.open(badge, Proto::Tcp, |_| Ok(r.clone())).unwrap();
        n.t.connect(&mut n.a, &mut log, badge, id, SRV, 7, n.now, 1)
    };
    // Rajada de duas; a terceira, no mesmo instante, passou do limite.
    assert_eq!(tenta(&mut n, BADGE), Ok(()));
    assert_eq!(tenta(&mut n, BADGE), Ok(()));
    assert_eq!(tenta(&mut n, BADGE), Err(Error::Limit));
    // O outro segue livre.
    assert_eq!(tenta(&mut n, outro), Ok(()));
    // Meio segundo depois volta uma ficha.
    n.now += 500_000_000;
    assert_eq!(tenta(&mut n, BADGE), Ok(()));
    assert_eq!(tenta(&mut n, BADGE), Err(Error::Limit));
    assert!(log.dec.iter().any(|d| !d.4));
}

/// Resposta do servidor DNS de mentira: eco da pergunta e, se o nome está na
/// zona, o registro `A`; senão `NXDOMAIN`.
fn dns_answer(q: &[u8], zone: &[(&str, Ip4)]) -> Vec<u8> {
    let mut at = 12;
    let mut name = String::new();
    while q[at] != 0 {
        let l = usize::from(q[at]);
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(core::str::from_utf8(&q[at + 1..at + 1 + l]).unwrap());
        at += 1 + l;
    }
    let mut m = q[..at + 5].to_vec();
    match zone.iter().find(|z| z.0 == name) {
        Some((_, ip)) => {
            m[2..4].copy_from_slice(&0x8180u16.to_be_bytes());
            m[6..8].copy_from_slice(&1u16.to_be_bytes());
            m.extend([0xC0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
            m.extend(ip);
        }
        None => m[2..4].copy_from_slice(&0x8183u16.to_be_bytes()),
    }
    m
}

fn connect_name(n: &mut Net, id: u32, name: &str, port: u16) -> Result<(), Error> {
    let mut log = Log::default();
    let r = n.t.connect_name(
        &mut n.a,
        &mut n.wa,
        &mut log,
        BADGE,
        id,
        name.as_bytes(),
        port,
        n.now,
        (0x1234, 0x5678),
    );
    n.log.nomes.extend(log.nomes);
    r
}

#[test]
fn connect_por_nome_resolve_e_conecta() {
    let mut n = Net::new();
    n.zone.push(("eco.exemplo.com", SRV));
    // O nome resolve para um endereço interno (o do servidor de teste), que a
    // política lista também: passa.
    n.allow("connect=tcp:eco.exemplo.com:7;connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "Eco.Exemplo.com", 7), Ok(()));
    n.run(300);
    assert_eq!(r.events(), [(EV_CONNECTED, 0)]);
    r.send(b"oi por nome");
    n.run(100);
    assert_eq!(r.drain(), b"oi por nome");
    // A segunda vez vem do cache: nenhuma consulta nova sai.
    let (id2, r2) = open(&mut n, Proto::Tcp);
    let antes = n.t.resolver.pending();
    assert_eq!(connect_name(&mut n, id2, "eco.exemplo.com", 7), Ok(()));
    assert_eq!(antes, n.t.resolver.pending());
    n.run(100);
    assert_eq!(r2.events(), [(EV_CONNECTED, 0)]);
}

#[test]
fn nome_fora_da_politica_nao_gera_consulta() {
    let mut n = Net::new();
    n.allow("connect=tcp:eco.exemplo.com:7");
    let (id, _) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "outro.com", 7), Err(Error::Denied));
    // Porta fora da regra.
    assert_eq!(
        connect_name(&mut n, id, "eco.exemplo.com", 8),
        Err(Error::Denied)
    );
    assert_eq!(
        connect_name(&mut n, id, "nome inválido", 7),
        Err(Error::BadRequest)
    );
    assert_eq!(n.t.resolver.pending(), 0);
    n.run(50);
    assert!(n.echo.udp.is_empty());
    assert!(n.log.nomes.iter().all(|e| !e.3));
}

#[test]
fn dns_rebinding_e_recusado() {
    let mut n = Net::new();
    // Um nome "público" que passou a apontar para o host, a rede interna e o
    // roteador: nenhum endereço vale sem uma regra de IP.
    n.zone.push(("mal.exemplo.com", [127, 0, 0, 1]));
    n.zone.push(("lan.exemplo.com", [192, 168, 1, 10]));
    n.allow("connect=tcp:*.exemplo.com:*");
    for nome in ["mal.exemplo.com", "lan.exemplo.com"] {
        let (id, r) = open(&mut n, Proto::Tcp);
        assert_eq!(connect_name(&mut n, id, nome, 80), Ok(()));
        n.run(200);
        assert_eq!(r.events(), [(EV_ERROR, EV_ERR_REBIND)], "{nome}");
    }
    // Nenhum SYN saiu.
    assert!(n.a.tcp.pop_out().is_none());
}

#[test]
fn nome_inexistente_vira_evento_de_erro() {
    let mut n = Net::new();
    n.allow("connect=tcp:*.exemplo.com:*");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "nao.exemplo.com", 80), Ok(()));
    n.run(200);
    assert_eq!(r.events(), [(EV_ERROR, EV_ERR_NAME)]);
}

#[test]
fn fechar_socket_cancela_a_consulta() {
    let mut n = Net::new();
    n.allow("connect=tcp:*.exemplo.com:*");
    let (id, _) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "a.exemplo.com", 80), Ok(()));
    assert_eq!(n.t.resolver.pending(), 1);
    n.t.close(&mut n.a, BADGE, id, n.now).unwrap();
    assert_eq!(n.t.resolver.pending(), 0);
}

// ---- DNS seguro (T-730; ADR 0076) -----------------------------------------

/// Leva as consultas que o resolvedor pôs na fila do enlace e responde com a
/// `zone` (o que o servidor DoT faria).
fn dot_serve(n: &mut Net) {
    while let Some(q) = n.t.dot_out_peek().map(<[u8]>::to_vec) {
        n.t.dot_out_pop();
        n.t.dot_message(&dns_answer(&q, &n.zone));
    }
}

fn run_dot(n: &mut Net, ms: u64) {
    for _ in 0..ms {
        n.run(1);
        dot_serve(n);
    }
}

#[test]
fn connect_por_nome_resolve_por_dot_sem_udp() {
    let mut n = Net::new();
    n.t.set_dns(Some((SRV, 853)), false);
    n.t.dot_link(true, n.now);
    n.zone.push(("eco.exemplo.com", SRV));
    n.allow("connect=tcp:eco.exemplo.com:7;connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "eco.exemplo.com", 7), Ok(()));
    run_dot(&mut n, 300);
    assert_eq!(r.events(), [(EV_CONNECTED, 0)]);
    // A consulta nunca saiu em UDP para o DNS do DHCP.
    assert!(n.echo.udp.is_empty());
}

#[test]
fn sem_enlace_e_sem_claro_o_cliente_recebe_o_argumento_7() {
    let mut n = Net::new();
    n.t.set_dns(Some((SRV, 853)), false);
    n.zone.push(("eco.exemplo.com", SRV));
    n.allow("connect=tcp:eco.exemplo.com:7;connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "eco.exemplo.com", 7), Ok(()));
    n.run(50);
    assert_eq!(r.events(), [(EV_ERROR, EV_ERR_DNS_SECURE)]);
    assert!(n.echo.udp.is_empty());
    // Nome que a política não lista continua negado na hora.
    let (id2, _) = open(&mut n, Proto::Tcp);
    assert_eq!(
        connect_name(&mut n, id2, "outro.com", 7),
        Err(Error::Denied)
    );
}

#[test]
fn enlace_que_nao_responde_da_o_argumento_7() {
    let mut n = Net::new();
    n.t.set_dns(Some((SRV, 853)), false);
    n.t.dot_link(true, n.now);
    n.allow("connect=tcp:*.exemplo.com:*");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "mudo.exemplo.com", 80), Ok(()));
    n.run(3_200);
    assert_eq!(r.events(), [(EV_ERROR, EV_ERR_DNS_SECURE)]);
    assert!(n.echo.udp.is_empty());
}

#[test]
fn claro_permite_sem_enlace_volta_ao_udp_do_dhcp() {
    let mut n = Net::new();
    n.t.set_dns(Some((SRV, 853)), true);
    n.zone.push(("eco.exemplo.com", SRV));
    n.allow("connect=tcp:eco.exemplo.com:7;connect=tcp:10.0.2.2:7");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect_name(&mut n, id, "eco.exemplo.com", 7), Ok(()));
    n.run(300);
    assert_eq!(r.events(), [(EV_CONNECTED, 0)]);
}

#[test]
fn regra_dns_upstream_abre_so_o_servidor_dot() {
    let mut n = Net::new();
    n.t.set_dns(Some((SRV, 853)), false);
    n.allow("dns=upstream");
    let (id, _) = open(&mut n, Proto::Tcp);
    // Outra porta, outro endereço e UDP: negados.
    assert_eq!(connect(&mut n, id, 80), Err(Error::Denied));
    let mut log = Log::default();
    assert_eq!(
        n.t.connect(&mut n.a, &mut log, BADGE, id, [10, 0, 2, 9], 853, n.now, 1),
        Err(Error::Denied)
    );
    let (udp, _) = open(&mut n, Proto::Udp);
    assert_eq!(connect(&mut n, udp, 853), Err(Error::Denied));
    // O servidor configurado passa, e só ele.
    assert_eq!(connect(&mut n, id, 853), Ok(()));
}

#[test]
fn sem_servidor_configurado_dns_upstream_nao_abre_nada() {
    let mut n = Net::new();
    n.allow("dns=upstream");
    let (id, _) = open(&mut n, Proto::Tcp);
    assert_eq!(connect(&mut n, id, 853), Err(Error::Denied));
}

#[test]
fn cliente_morto_tem_os_sockets_reiniciados() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7;conns=2");
    let (id, r) = open(&mut n, Proto::Tcp);
    assert_eq!(connect(&mut n, id, 7), Ok(()));
    n.run(50);
    assert_eq!(n.t.holders().collect::<Vec<_>>(), [BADGE]);
    // Morreu (o serviço 7): nada fica, nem a política.
    assert_eq!(n.t.forget(&mut n.a, 7, n.now), 1);
    assert!(!n.t.is_active());
    assert!(!n.t.knows(BADGE));
    assert_eq!(n.t.holders().count(), 0);
    n.run(50);
    drop(r);
}

#[test]
fn intermediario_morto_solta_so_os_sockets_dele() {
    let mut n = Net::new();
    n.allow("connect=tcp:10.0.2.2:7;conns=2");
    let (usado, r1) = open(&mut n, Proto::Tcp);
    let (proprio, r2) = open(&mut n, Proto::Tcp);
    let tlsd = (3 << 32) | 9;
    assert_eq!(n.t.set_holder(BADGE, usado, tlsd), Ok(()));
    assert_eq!(connect(&mut n, usado, 7), Ok(()));
    n.run(50);
    assert_eq!(n.t.intermediaries().collect::<Vec<_>>(), [tlsd]);
    // Outra geração não é este intermediário.
    assert_eq!(n.t.drop_holder(&mut n.a, (4 << 32) | 9, n.now), 0);
    assert_eq!(n.t.drop_holder(&mut n.a, tlsd, n.now), 1);
    assert!(n.t.knows(BADGE));
    assert_eq!(n.t.intermediaries().count(), 0);
    assert!(n.t.rings_mut(BADGE, usado).is_err());
    assert!(n.t.rings_mut(BADGE, proprio).is_ok());
    drop((r1, r2));
}
