extern crate std;

use std::vec::Vec;

use super::*;
use crate::dnssec;
use crate::eth::Mac;
use crate::ip4::Config;
use crate::stack::Upper;
use crate::tcp::Read;

const CLI: Ip4 = [10, 0, 2, 15];
const SRV: Ip4 = [10, 0, 2, 3];

#[derive(Default)]
struct Wire(Vec<Vec<u8>>);

impl Link for Wire {
    fn send(&mut self, frame: &[u8]) -> bool {
        self.0.push(frame.to_vec());
        true
    }
}

/// O cliente entrega o UDP ao resolvedor.
struct Cli<'a>(&'a mut Resolver);

impl Upper for Cli<'_> {
    fn udp(&mut self, src: Ip4, sport: u16, dport: u16, data: &[u8]) -> bool {
        self.0.udp(src, sport, dport, data)
    }
}

/// O servidor guarda o que recebe.
#[derive(Default)]
struct Srv {
    got: Vec<(Ip4, u16, u16, Vec<u8>)>,
}

impl Upper for Srv {
    fn udp(&mut self, src: Ip4, sport: u16, dport: u16, data: &[u8]) -> bool {
        self.got.push((src, sport, dport, data.to_vec()));
        true
    }
}

struct Net {
    a: Stack,
    b: Stack,
    wa: Wire,
    wb: Wire,
    r: Resolver,
    ports: Ephemeral,
    srv: Srv,
    now: u64,
    tcp: usize,
}

fn name(t: &str) -> Name {
    Name::new(t.as_bytes()).unwrap()
}

impl Net {
    fn new() -> Self {
        let mut a = Stack::new(Mac([2, 0, 0, 0, 0, 1]));
        let mut b = Stack::new(Mac([2, 0, 0, 0, 0, 2]));
        let (mut wa, mut wb) = (Wire::default(), Wire::default());
        let cfg = |ip| Config {
            ip,
            mask: [255, 255, 255, 0],
            gateway: SRV,
        };
        a.set_config(&mut wa, cfg(CLI));
        b.set_config(&mut wb, cfg(SRV));
        let tcp = b.tcp.listen(DNS_PORT, 2).unwrap();
        let mut n = Self {
            a,
            b,
            wa,
            wb,
            r: Resolver::new(),
            ports: Ephemeral::new(),
            srv: Srv::default(),
            now: 1_000_000,
            tcp,
        };
        n.run(5);
        n
    }

    /// Roda `ms` milissegundos: o resolvedor, as duas pilhas e os quadros.
    fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.now += 1_000_000;
            self.r.poll(
                &mut self.a,
                &mut self.wa,
                &mut self.ports,
                &[SRV],
                self.now,
                7,
            );
            self.a.tick(&mut self.wa, self.now);
            self.b.tick(&mut self.wb, self.now);
            self.b.flush_tcp(&mut self.wb, self.now);
            for f in core::mem::take(&mut self.wa.0) {
                self.b.input(&mut self.wb, &mut self.srv, &f, self.now);
            }
            for f in core::mem::take(&mut self.wb.0) {
                self.a
                    .input(&mut self.wa, &mut Cli(&mut self.r), &f, self.now);
            }
        }
    }

    fn start(&mut self, n: &str, waiter: u32, random: (u32, u32)) -> Result<(), StartError> {
        self.r.start(
            &mut self.a,
            &mut self.wa,
            &mut self.ports,
            &[SRV],
            name(n),
            waiter,
            self.now,
            random,
        )
    }

    /// A última consulta que o servidor recebeu: porta de origem e bytes.
    fn query(&self) -> (u16, Vec<u8>) {
        let (_, sport, dport, d) = self.srv.got.last().unwrap().clone();
        assert_eq!(dport, DNS_PORT);
        (sport, d)
    }

    /// O servidor responde a `to_port`, da porta `sport`.
    fn reply_from(&mut self, to_port: u16, sport: u16, msg: &[u8]) {
        let _ = self
            .b
            .send_udp(&mut self.wb, sport, CLI, to_port, msg, self.now);
    }
}

/// Resposta à consulta `q`: eco do cabeçalho e da pergunta, e `addrs`.
fn answer_to(q: &[u8], flags: u16, ttl: u32, addrs: &[Ip4]) -> Vec<u8> {
    let mut m = q.to_vec();
    m[2..4].copy_from_slice(&flags.to_be_bytes());
    m[6..8].copy_from_slice(&u16::try_from(addrs.len()).unwrap().to_be_bytes());
    for a in addrs {
        m.extend([0xC0, 12, 0, 1, 0, 1]);
        m.extend(ttl.to_be_bytes());
        m.extend([0, 4]);
        m.extend(a);
    }
    m
}

fn done(n: &mut Net) -> Vec<(u32, Answer)> {
    n.r.take_done()
}

#[test]
fn resolve_e_guarda_no_cache() {
    let mut n = Net::new();
    n.start("exemplo.com", 3, (0x1111, 0x2222)).unwrap();
    n.run(20);
    let (port, q) = n.query();
    n.reply_from(port, DNS_PORT, &answer_to(&q, 0x8180, 60, &[[9, 9, 9, 9]]));
    n.run(20);
    let d = done(&mut n);
    assert_eq!(d.len(), 1);
    let (w, Answer::Addrs { addrs, n: k, .. }) = d[0] else {
        panic!("{d:?}");
    };
    assert_eq!((w, k, addrs[0]), (3, 1, [9, 9, 9, 9]));
    assert!(n.r.lookup(&name("exemplo.com"), n.now).is_some());
    assert_eq!(n.r.pending(), 0);
    // O TTL de 60 s acaba.
    n.now += 61_000_000_000;
    assert!(n.r.lookup(&name("exemplo.com"), n.now).is_none());
}

#[test]
fn resposta_com_id_errado_e_ignorada() {
    let mut n = Net::new();
    n.start("exemplo.com", 1, (0x1111, 0x2222)).unwrap();
    n.run(20);
    let (port, q) = n.query();
    // O ID da consulta é o sorteado (0x1111): a falsa leva outro.
    assert_eq!(u16::from_be_bytes([q[0], q[1]]), 0x1111);
    let mut falsa = answer_to(&q, 0x8180, 60, &[[6, 6, 6, 6]]);
    falsa[0] ^= 0xFF;
    n.reply_from(port, DNS_PORT, &falsa);
    n.run(20);
    assert!(done(&mut n).is_empty());
    assert_eq!(n.r.pending(), 1);
    assert!(n.r.lookup(&name("exemplo.com"), n.now).is_none());
    // A verdadeira ainda vale.
    n.reply_from(port, DNS_PORT, &answer_to(&q, 0x8180, 60, &[[1, 2, 3, 4]]));
    n.run(20);
    let d = done(&mut n);
    assert!(matches!(d[0].1, Answer::Addrs { addrs, .. } if addrs[0] == [1, 2, 3, 4]));
}

#[test]
fn resposta_de_porta_de_origem_errada_e_ignorada() {
    let mut n = Net::new();
    n.start("exemplo.com", 1, (0x1111, 0x2222)).unwrap();
    n.run(20);
    let (port, q) = n.query();
    // Mesmo ID e pergunta, mas de uma porta de origem que não é a 53.
    n.reply_from(port, 5353, &answer_to(&q, 0x8180, 60, &[[6, 6, 6, 6]]));
    n.run(20);
    assert!(done(&mut n).is_empty());
}

#[test]
fn porta_e_id_vem_do_sorteio() {
    let mut n = Net::new();
    n.start("a.com", 1, (0xAAAA, 0)).unwrap();
    n.start("b.com", 2, (0xBBBB, 1)).unwrap();
    n.run(20);
    let ids: Vec<u16> = n
        .srv
        .got
        .iter()
        .map(|g| u16::from_be_bytes([g.3[0], g.3[1]]))
        .collect();
    assert_eq!(ids, [0xAAAA, 0xBBBB]);
    // Portas de origem diferentes, na faixa efêmera.
    let ports: Vec<u16> = n.srv.got.iter().map(|g| g.1).collect();
    assert_ne!(ports[0], ports[1]);
    assert!(ports.iter().all(|&p| p >= crate::ports::FIRST));
}

#[test]
fn sem_resposta_repete_e_desiste() {
    let mut n = Net::new();
    n.start("exemplo.com", 5, (1, 2)).unwrap();
    n.run(100);
    assert_eq!(n.srv.got.len(), 1);
    n.run(1000);
    assert_eq!(n.srv.got.len(), 2);
    n.run(1000);
    assert_eq!(n.srv.got.len(), 3);
    n.run(1100);
    assert_eq!(done(&mut n), [(5, Answer::Failed)]);
    assert_eq!(n.r.pending(), 0);
    // A porta voltou para a tabela.
    assert!(!n.ports.in_use(n.srv.got[0].1));
}

#[test]
fn nxdomain_fica_no_cache_negativo() {
    let mut n = Net::new();
    n.start("nao.existe", 1, (1, 2)).unwrap();
    n.run(20);
    let (port, q) = n.query();
    n.reply_from(port, DNS_PORT, &answer_to(&q, 0x8183, 0, &[]));
    n.run(20);
    assert_eq!(done(&mut n), [(1, Answer::NxDomain)]);
    assert_eq!(
        n.r.lookup(&name("nao.existe"), n.now),
        Some(Answer::NxDomain)
    );
    n.now += NEG_TTL_NS + 1;
    assert!(n.r.lookup(&name("nao.existe"), n.now).is_none());
}

#[test]
fn resposta_truncada_repete_por_tcp() {
    let mut n = Net::new();
    n.start("grande.com", 9, (0x4242, 3)).unwrap();
    n.run(20);
    let (port, q) = n.query();
    n.reply_from(port, DNS_PORT, &answer_to(&q, 0x8380, 0, &[]));
    n.run(50);
    // O servidor aceita a conexão e responde pelo TCP, com o tamanho na frente.
    let c = n.b.tcp.accept(n.tcp).expect("conexão TCP não chegou");
    let mut buf = [0u8; 600];
    let mut got = Vec::new();
    for _ in 0..50 {
        n.run(5);
        if let Ok(Read::Data(k)) = n.b.tcp.read(c, &mut buf) {
            got.extend_from_slice(&buf[..k]);
        }
        if got.len() >= 2 && got.len() >= 2 + usize::from(u16::from_be_bytes([got[0], got[1]])) {
            break;
        }
    }
    let len = usize::from(u16::from_be_bytes([got[0], got[1]]));
    assert_eq!(got.len(), 2 + len);
    let query = &got[2..];
    assert_eq!(u16::from_be_bytes([query[0], query[1]]), 0x4242);
    let resp = answer_to(query, 0x8180, 120, &[[7, 7, 7, 7], [8, 8, 8, 8]]);
    let mut framed = u16::try_from(resp.len()).unwrap().to_be_bytes().to_vec();
    framed.extend(&resp);
    n.b.tcp.write(c, &framed, n.now).unwrap();
    n.run(100);
    let d = done(&mut n);
    let Some(&(9, Answer::Addrs { addrs, n: k, .. })) = d.first() else {
        panic!("{d:?}");
    };
    assert_eq!((k, addrs[0], addrs[1]), (2, [7, 7, 7, 7], [8, 8, 8, 8]));
}

#[test]
fn sem_servidor_e_consultas_demais() {
    let mut n = Net::new();
    let r = n.r.start(
        &mut n.a,
        &mut n.wa,
        &mut n.ports,
        &[],
        name("a.com"),
        1,
        n.now,
        (1, 1),
    );
    assert_eq!(r, Err(StartError::NoServer));
    for i in 0..MAX_QUERIES {
        let i = u32::try_from(i).unwrap();
        n.start(&std::format!("h{i}.com"), 1, (i, 9 + i)).unwrap();
    }
    assert_eq!(n.start("x.com", 1, (1, 1)), Err(StartError::Busy));
}

#[test]
fn cancelar_solta_a_consulta() {
    let mut n = Net::new();
    n.start("exemplo.com", 4, (1, 2)).unwrap();
    n.run(20);
    n.r.cancel(4, &mut n.a, &mut n.ports);
    assert_eq!(n.r.pending(), 0);
    assert!(done(&mut n).is_empty());
}

// ---- DNS seguro (T-730; ADR 0076) -----------------------------------------

/// Resolvedor com o DNS seguro ligado, sem rede: o DoT não usa a pilha.
fn secure(plain: bool) -> (Net, u64) {
    let mut n = Net::new();
    n.r.set_secure(plain);
    let now = n.now;
    (n, now)
}

fn dot_query(n: &mut Net) -> Vec<u8> {
    let q = n.r.dot_out_peek().expect("consulta na fila").to_vec();
    n.r.dot_out_pop();
    q
}

#[test]
fn dot_resolve_pelo_enlace_e_guarda_no_cache() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("dot.optimus.test", 4, (0x2222, 0x3333)).unwrap();
    let q = dot_query(&mut n);
    assert_eq!(u16::from_be_bytes([q[0], q[1]]), 0x2222);
    // Nada saiu em UDP.
    assert!(n.srv.got.is_empty());
    n.r.dot_message(&answer_to(&q, 0x8180, 60, &[[10, 9, 9, 9]]));
    n.run(5);
    let d = done(&mut n);
    let [(4, Answer::Addrs { addrs, n: 1, .. })] = d[..] else {
        panic!("{d:?}");
    };
    assert_eq!(addrs[0], [10, 9, 9, 9]);
    assert!(n.r.lookup(&name("dot.optimus.test"), n.now).is_some());
    assert_eq!(n.r.pending(), 0);
}

#[test]
fn dot_recusa_resposta_com_id_trocado_e_segue_esperando() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("falso.optimus.test", 1, (0x4444, 0)).unwrap();
    let q = dot_query(&mut n);
    let mut falsa = answer_to(&q, 0x8180, 60, &[[6, 6, 6, 6]]);
    falsa[0] = !falsa[0];
    falsa[1] = !falsa[1];
    n.r.dot_message(&falsa);
    // Pergunta de outro nome com o ID certo também não vale.
    n.r.dot_message(&answer_to(&q, 0x8180, 60, &[[6, 6, 6, 6]])[..8]);
    n.run(5);
    assert!(done(&mut n).is_empty());
    assert_eq!(n.r.pending(), 1);
    assert!(n.r.lookup(&name("falso.optimus.test"), n.now).is_none());
    // A verdadeira ainda vale.
    n.r.dot_message(&answer_to(&q, 0x8180, 60, &[[1, 2, 3, 4]]));
    n.run(5);
    assert!(matches!(done(&mut n)[..], [(1, Answer::Addrs { .. })]));
}

#[test]
fn dot_repete_a_consulta_e_desiste_sem_cair_para_o_claro() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("mudo.optimus.test", 2, (0x5555, 0)).unwrap();
    let mut vezes = 0;
    for _ in 0..40 {
        n.run(100);
        while n.r.dot_out_peek().is_some() {
            let q = dot_query(&mut n);
            assert_eq!(u16::from_be_bytes([q[0], q[1]]), 0x5555);
            vezes += 1;
        }
    }
    // Três envios (1 s entre eles) e então o argumento 7: nada em UDP.
    assert_eq!(vezes, usize::from(MAX_TRIES));
    assert_eq!(done(&mut n), [(2, Answer::Unavailable)]);
    assert!(n.srv.got.is_empty());
}

#[test]
fn a_fila_nao_guarda_repeticoes_e_solta_as_respondidas() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("lento.optimus.test", 2, (0x5555, 0)).unwrap();
    let q = dot_query(&mut n);
    // O enlace leva a consulta e demora: a repetição entra uma vez só.
    n.run(1_100);
    n.run(1_000);
    assert_eq!(n.r.dot_out_peek(), Some(&q[..]));
    n.r.dot_out_drop(&q);
    assert!(n.r.dot_out_peek().is_none());
}

#[test]
fn consulta_espera_a_reconexao_do_enlace() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("exemplo.com", 8, (0xAAAA, 0)).unwrap();
    let q = dot_query(&mut n);
    n.r.dot_link(false, n.now);
    // Mais de um envio sem enlace novo: a consulta ainda espera.
    n.run(2_000);
    assert!(done(&mut n).is_empty());
    n.r.dot_link(true, n.now);
    n.run(5);
    assert_eq!(dot_query(&mut n), q);
    n.r.dot_link(false, n.now);
    n.run(3_100);
    assert_eq!(done(&mut n), [(8, Answer::Unavailable)]);
}

#[test]
fn claro_nega_sem_enlace_falha_na_hora_e_sem_trafego() {
    let (mut n, _) = secure(false);
    n.start("exemplo.com", 9, (0x6666, 0x7777)).unwrap();
    n.run(5);
    assert_eq!(done(&mut n), [(9, Answer::Unavailable)]);
    assert!(n.srv.got.is_empty() && n.r.dot_out_peek().is_none());
    assert_eq!(n.r.pending(), 0);
}

#[test]
fn claro_permite_sem_enlace_volta_ao_udp() {
    let (mut n, _) = secure(true);
    n.start("exemplo.com", 9, (0x6666, 0x7777)).unwrap();
    n.run(20);
    let (port, q) = n.query();
    n.reply_from(port, DNS_PORT, &answer_to(&q, 0x8180, 60, &[[9, 9, 9, 9]]));
    n.run(20);
    assert!(matches!(done(&mut n)[..], [(9, Answer::Addrs { .. })]));
}

#[test]
fn claro_permite_cai_para_o_udp_quando_o_enlace_nao_responde() {
    let (mut n, now) = secure(true);
    n.r.dot_link(true, now);
    n.start("exemplo.com", 5, (0x8888, 0x9999)).unwrap();
    n.run(3_100);
    // O enlace calou: três envios, e então o UDP.
    assert!(n.r.dot_out_peek().is_some());
    let (port, q) = n.query();
    n.reply_from(port, DNS_PORT, &answer_to(&q, 0x8180, 60, &[[7, 7, 7, 7]]));
    n.run(20);
    assert!(matches!(done(&mut n)[..], [(5, Answer::Addrs { .. })]));
}

#[test]
fn enlace_novo_recebe_de_novo_as_consultas_pendentes() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("exemplo.com", 8, (0xAAAA, 0)).unwrap();
    let primeira = dot_query(&mut n);
    // O enlace cai e outro sobe: a consulta volta à fila, com o mesmo ID.
    n.r.dot_link(false, n.now);
    assert!(n.r.dot_out_peek().is_none());
    n.r.dot_link(true, n.now);
    n.run(5);
    assert_eq!(dot_query(&mut n), primeira);
    n.r.dot_message(&answer_to(&primeira, 0x8180, 60, &[[1, 1, 1, 1]]));
    n.run(5);
    assert!(matches!(done(&mut n)[..], [(8, Answer::Addrs { .. })]));
}

#[test]
fn enlace_que_cai_a_cada_envio_nao_prende_a_consulta() {
    // Uma resposta maior que o leitor do netd refaz a sessão sem parar.
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("enorme.optimus.test", 6, (0xBBBB, 0)).unwrap();
    let mut envios = 0;
    for _ in 0..10 {
        n.run(5);
        while n.r.dot_out_peek().is_some() {
            dot_query(&mut n);
            envios += 1;
        }
        n.r.dot_link(false, n.now);
        n.r.dot_link(true, n.now);
    }
    n.run(5);
    assert_eq!(envios, usize::from(MAX_TRIES));
    assert!(matches!(done(&mut n)[..], [(6, Answer::Unavailable)]));
    assert_eq!(n.r.pending(), 0);
}

#[test]
fn dot_nxdomain_vira_cache_negativo() {
    let (mut n, now) = secure(false);
    n.r.dot_link(true, now);
    n.start("nao.existe.optimus.test", 3, (0xBBBB, 0)).unwrap();
    let q = dot_query(&mut n);
    n.r.dot_message(&answer_to(&q, 0x8183, 0, &[]));
    n.run(5);
    assert_eq!(done(&mut n), [(3, Answer::NxDomain)]);
    assert_eq!(
        n.r.lookup(&name("nao.existe.optimus.test"), n.now),
        Some(Answer::NxDomain)
    );
}

// DNSSEC (T-854): as zonas de teste de `dnssec/gerar.py`.

const ZONES: &[u8] = include_bytes!("../../testdata/dnssec/zonas.bin");
const WALL: u32 = 1_798_145_800;
const ANCHOR: dnssec::RootKey = dnssec::RootKey {
    key_tag: 49957,
    alg: 13,
    digest: [
        0xef, 0x2e, 0x3d, 0x9f, 0x10, 0x1b, 0x5e, 0xd3, 0x91, 0x45, 0x10, 0x2b, 0x8f, 0x8f, 0x70,
        0x28, 0x05, 0x4d, 0x71, 0x55, 0x6a, 0xad, 0xc7, 0xdf, 0x09, 0xbb, 0x0c, 0x15, 0x57, 0xf9,
        0x67, 0x0d,
    ],
};

/// A resposta guardada à pergunta de `q`, com o ID dela.
fn zone_reply(q: &[u8]) -> Vec<u8> {
    // Pergunta: depois do cabeçalho, antes do registro OPT (11 bytes).
    let question = &q[12..q.len() - 11];
    let mut rest = ZONES;
    while let [a, b, tail @ ..] = rest {
        let (m, tail) = tail.split_at(usize::from(u16::from_be_bytes([*a, *b])));
        if m[12..].starts_with(question) {
            let mut m = m.to_vec();
            m[..2].copy_from_slice(&q[..2]);
            return m;
        }
        rest = tail;
    }
    panic!("sem resposta para {question:?}");
}

fn dnssec_net(wall: Option<u32>) -> Net {
    let (mut n, now) = secure(false);
    n.r.set_dnssec(Some(ANCHOR));
    n.r.set_wall(wall);
    n.r.dot_link(true, now);
    n
}

/// Resolve pelo enlace, respondendo cada elo; devolve a resposta e quantas
/// consultas saíram.
fn chain(n: &mut Net, host: &str) -> (Answer, usize) {
    n.start(host, 4, (0x2222, 0x3333)).unwrap();
    let mut asked = 0;
    for _ in 0..40 {
        while n.r.dot_out_peek().is_some() {
            let q = dot_query(n);
            asked += 1;
            n.r.dot_message(&zone_reply(&q));
        }
        n.run(1);
        if let [(4, answer)] = done(n)[..] {
            return (answer, asked);
        }
    }
    panic!("sem resposta");
}

#[test]
fn dnssec_segue_a_cadeia_pelo_enlace() {
    let mut n = dnssec_net(Some(WALL));
    let (answer, asked) = chain(&mut n, "eco.optimus.test");
    let Answer::Addrs {
        addrs,
        n: 1,
        secure: true,
    } = answer
    else {
        panic!("{answer:?}");
    };
    assert_eq!(addrs[0], [10, 0, 2, 2]);
    // A, DNSKEY da raiz, DS e DNSKEY de `test` e de `optimus.test`.
    assert_eq!(asked, 6);
    // As zonas já conferidas não são perguntadas de novo.
    assert_eq!(chain(&mut n, "apelido.optimus.test").1, 1);
}

#[test]
fn dnssec_recusa_e_marca() {
    let mut n = dnssec_net(Some(WALL));
    assert_eq!(
        chain(&mut n, "adulterada.optimus.test").0,
        Answer::Bogus(dnssec::Reason::BadSignature)
    );
    assert_eq!(n.r.lookup(&name("adulterada.optimus.test"), n.now), None);
    assert_eq!(chain(&mut n, "nada.optimus.test").0, Answer::NxDomain);
    assert!(matches!(
        chain(&mut n, "a.livre.test").0,
        Answer::Addrs { secure: false, .. }
    ));
}

#[test]
fn dnssec_sem_hora_falha_fechado() {
    let mut n = dnssec_net(None);
    n.start("eco.optimus.test", 4, (1, 2)).unwrap();
    assert_eq!(done(&mut n), [(4, Answer::Unavailable)]);
    assert!(n.r.dot_out_peek().is_none());
}

#[test]
fn dnssec_tambem_vale_em_claro_por_udp() {
    let mut n = Net::new();
    n.r.set_dnssec(Some(ANCHOR));
    n.r.set_wall(Some(WALL));
    n.start("eco.optimus.test", 4, (0x2222, 0x3333)).unwrap();
    let mut answered = 0;
    for _ in 0..40 {
        n.run(3);
        if let [(4, answer)] = done(&mut n)[..] {
            assert!(
                matches!(answer, Answer::Addrs { secure: true, .. }),
                "{answer:?}"
            );
            return;
        }
        while answered < n.srv.got.len() {
            let (_, port, _, q) = n.srv.got[answered].clone();
            answered += 1;
            let reply = zone_reply(&q);
            n.reply_from(port, DNS_PORT, &reply);
        }
    }
    panic!("sem resposta");
}
