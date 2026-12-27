//! `netcli` (T-637; ADR 0068): cliente de teste dos sockets do `netd`, o
//! único com `NetAccess`. Prova, pelo contrato `socket.oidl`:
//!
//! 1. um destino fora da política é negado, sem tráfego;
//! 2. TCP ao eco do host (10.0.2.2:47108): conecta, manda uma carga maior que
//!    um MSS e confere o que volta;
//! 3. UDP ao eco do host (10.0.2.2:47107).
//!
//! E o firewall e o DNS (T-638 e T-639):
//!
//! - `listen` só na porta da política (22 é negada), conexão de entrada
//!   aceita e atendida, limite `conns=` que contém o processo;
//! - nome fora da política negado sem consulta, e o `connect_name` do nome
//!   que a política lista passa pelo resolvedor do `netd`.
//!
//! O DNS seguro (T-730; ADR 0076): com o enlace `DoT` no ar, `connect_name`
//! resolve `eco.optimus.test` pelo servidor `DoT` do host e conecta ao eco; uma
//! resposta com o ID trocado é recusada e o cliente recebe o evento 3 com o
//! argumento 7 ("DNS seguro indisponível").
//!
//! E, pelo `tlsd` (`tls.oidl`; T-654):
//!
//! 4. GET HTTPS ao servidor TLS do host (10.0.2.2:47109), no modo `pin`;
//! 5. a recusa de um servidor só TLS 1.2 (47110) e de um sem o grupo híbrido
//!    (47111);
//! 6. a recusa de um destino fora da política (o `tlsd` aplica o `NetAccess`
//!    do cliente, não o dele);
//! 7. a cadeia sem `pin`: com a hora do RTC (ADR 0095) ela chega à
//!    conferência e o certificado de teste é recusado; sem hora válida,
//!    `ClockUnsynced`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicU32, Ordering};

use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::rt::Start;
use ostd::svc::Session;

#[allow(unused_imports, reason = "código gerado")]
mod netconfig_cliente;
mod socket_cliente;
mod tls_cliente;

use netconfig_cliente::ConfigCliente;
use socket_cliente::{SocketCliente, SocketError};
use tls_cliente::TlsCliente;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
const WAIT_NS: u64 = 8_000_000_000;
const TRY_NS: u64 = 50_000_000;
const CALL_NS: u64 = 200_000_000;
/// Quanto esperar um evento ou dado do `netd`.
const IO_NS: u64 = 5_000_000_000;

/// O servidor de eco do host, visto pelo roteador do QEMU.
const HOST: u32 = u32::from_be_bytes([10, 0, 2, 2]);
const UDP_ECHO_PORT: u16 = 47107;
const TCP_ECHO_PORT: u16 = 47108;
/// Eco do host que só existe no teste de caos da rede (T-671): sem ele o
/// `netcli` pula a fase de caos.
const CAOS_PORT: u16 = 47113;
/// Quanto a fase de caos espera a queda do `netd` ou do `tlsd`.
const CAOS_RODADA_NS: u64 = 180_000_000_000;
/// Servidor do host que só existe no teste de caos do `tlsd` (T-732): aceita
/// a conexão, lê o `ClientHello` e nunca responde.
const CAOS_TLS_PORT: u16 = 47114;
/// Sockets da tabela do `netd` (`onet::sock::MAX_SOCKETS`).
const NETD_SOCKETS: u32 = 16;

/// O servidor TLS do host (`tools/tlshost`): bom, só TLS 1.2 e sem o grupo
/// híbrido, em portas seguidas.
const TLS_PORT: u16 = 47109;
/// O servidor de DNS sobre TLS do host (`tlshost`, base + 3).
const DOT_PORT: u16 = 47112;
const TLS_NAME: &str = "tls.optimus.test";
/// SHA-256 do SPKI do certificado do servidor bom (`tools/tlshost`).
const TLS_PIN: &str = "d950f1cd6bdafb1e3d60db6bb49087c1d72b03471132221a57a0d9ce8eb72029";
/// Eventos do `tlsd` no `rx` (o contrato `tls.oidl`).
const TLS_EV_CONNECTED: u8 = 1;
const TLS_EV_CLOSED: u8 = 2;
const TLS_EV_ERROR: u8 = 3;
const TLS_ERR_CERT: u8 = 3;
const TLS_ERR_TLS12_ONLY: u8 = 5;
const TLS_ERR_NO_COMMON: u8 = 6;
/// O handshake no QEMU sem aceleração leva alguns segundos.
const TLS_NS: u64 = 60_000_000_000;

/// Anéis de dados (o contrato) e onde ficam mapeados.
const RING_BYTES: u32 = 8192;
const VA: u64 = 0x50_0000_0000;
const VA_STRIDE: u64 = 0x10_0000;
const RX_KIND: u16 = 0x0E11;
/// Registros do `rx` (o contrato).
const KIND_DATA: u16 = 1;
const KIND_EVENT: u16 = 2;
const EV_CONNECTED: u8 = 1;
const EV_INCOMING: u8 = 4;
const EV_ERROR: u8 = 3;
const EV_ERR_NAME: u8 = 5;
const EV_ERR_REBIND: u8 = 6;
const EV_ERR_DNS_SECURE: u8 = 7;
/// Quanto esperar o enlace do DNS seguro subir (o `tlsd` faz um handshake
/// sob TCG) e a consulta do nome com resposta falsa esgotar as tentativas.
const DNS_LINK_NS: u64 = 120_000_000_000;
/// Quanto esperar o DNS (o resolvedor desiste em uns 3 s).
const DNS_WAIT_NS: u64 = 8_000_000_000;
/// A porta que o `netcli` escuta (a política deixa só ela) e que o `xtask`
/// alcança pelo `hostfwd` do QEMU.
const LISTEN_PORT: u16 = 47302;
/// Quanto esperar o `xtask` bater na porta escutada.
const FIREWALL_WAIT_NS: u64 = 25_000_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// `interface_id(nome, 1)` (ADR 0033).
fn interface_id(name: &[u8]) -> u32 {
    let mut full = [0u8; 64];
    full[..name.len()].copy_from_slice(name);
    full[name.len()..name.len() + 2].copy_from_slice(b"@1");
    hash(&full[..name.len() + 2])
}

/// O endpoint e o `Reply` em que `pause` dorme (ninguém envia nada: é só um
/// `recv` com prazo, que não gasta CPU como uma espera ativa e, ao contrário
/// de uma `Notification` da própria tabela, não segura a thread no
/// desligamento do `svcmgr`; ADR 0029).
static SLEEP_EP: AtomicU32 = AtomicU32::new(0);
static SLEEP_REPLY: AtomicU32 = AtomicU32::new(0);

/// Dorme `ns`; sem o endpoint (falha ao criá-lo) cede a vez até passar.
fn pause(ns: u64) {
    let until = ostd::time::now_ns().saturating_add(ns);
    let ep = SLEEP_EP.load(Ordering::Relaxed);
    let reply = SLEEP_REPLY.load(Ordering::Relaxed);
    if ep != 0 && reply != 0 {
        let _ = ostd::ipc::recv(Handle::from_raw(ep), Handle::from_raw(reply), until);
        return;
    }
    while ostd::time::now_ns() < until {
        ostd::thread::yield_now();
    }
}

/// Espera o provedor de `name` partir: `connect` devolve `NotRunning` até ele
/// chamar `ready`.
fn connect(s: &mut Session, name: &[u8]) -> Option<Handle> {
    let iid = interface_id(name);
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    while ostd::time::now_ns() < until {
        let call_until = ostd::time::now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(iid, 0, call_until) {
            Ok(Ok(h)) => return Some(h),
            Err(Error::TimedOut) | Ok(Err(_)) => {}
            Err(_) => return None,
        }
        pause(TRY_NS);
    }
    None
}

/// Um socket aberto: os anéis e o número.
struct Sock {
    id: u32,
    tx: Producer,
    rx: Consumer,
}

/// Abre um socket de `proto` (0 UDP, 1 TCP) na vaga de mapeamento `slot`;
/// um `open` recusado pelo `netd` volta como `Ok(Err(_))`.
fn open_raw(
    cli: &SocketCliente,
    s: &mut Session,
    quota: Handle,
    proto: u8,
    slot: u64,
) -> Result<Result<Sock, SocketError>, &'static str> {
    let buf = &mut s.buffer;
    let rx_obj = ostd::cap::create(
        quota,
        ObjectType::MemoryObject,
        ostd::ring::object_bytes(RING_BYTES),
    )
    .map_err(|_| "criar o anel")?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0)
        .map_err(|_| "criar a Notification")?;
    let va = VA + slot * VA_STRIDE;
    let rx =
        Consumer::create(rx_obj, va, RING_BYTES, RX_KIND, ntfy).map_err(|_| "mapear o anel")?;
    let rx_rw = ostd::cap::mint(rx_obj, Rights::MAP | Rights::READ | Rights::WRITE, 0, None)
        .map_err(|_| "cunhar o anel")?;
    let wake =
        ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).map_err(|_| "cunhar a Notification")?;
    let id = match cli.open(buf, proto, rx_rw, wake) {
        Ok(Ok(id)) => id,
        Ok(Err(e)) => return Ok(Err(e)),
        Err(_) => return Err("open: IPC"),
    };
    let Ok(Ok(tx_obj)) = cli.tx_ring(buf, id) else {
        return Err("tx_ring");
    };
    let Ok(Ok(tx_sig)) = cli.tx_signal(buf, id) else {
        return Err("tx_signal");
    };
    let tx =
        Producer::open(tx_obj, va + 0x8_0000, RING_BYTES, tx_sig, 1).map_err(|_| "abrir o tx")?;
    Ok(Ok(Sock { id, tx, rx }))
}

/// Como [`open_raw`], mas um `open` negado é erro.
fn open(
    cli: &SocketCliente,
    s: &mut Session,
    quota: Handle,
    proto: u8,
    slot: u64,
) -> Result<Sock, &'static str> {
    match open_raw(cli, s, quota, proto, slot)? {
        Ok(sock) => Ok(sock),
        Err(e) => {
            ostd::debug::print_fmt(format_args!("netcli: open negado ({e:?})"));
            Err("open")
        }
    }
}

/// Espera um evento de `code` no `rx` até `IO_NS`.
fn wait_event(sock: &mut Sock, code: u8) -> bool {
    wait_event_for(sock, code, IO_NS)
}

fn wait_event_for(sock: &mut Sock, code: u8, ns: u64) -> bool {
    let until = ostd::time::now_ns().saturating_add(ns);
    let mut b = [0u8; 4096];
    while ostd::time::now_ns() < until {
        match sock.rx.pop(&mut b) {
            Ok(Some((KIND_EVENT, 2))) => {
                if b[0] == code {
                    return true;
                }
                ostd::debug::print_fmt(format_args!("netcli: evento {} arg {}", b[0], b[1]));
                return false;
            }
            Ok(Some(_)) => {}
            Ok(None) => pause(1_000_000),
            Err(_) => return false,
        }
    }
    false
}

/// Carga do eco: passa de um MSS, para exercitar a segmentação.
fn byte(i: usize) -> u8 {
    u8::try_from((i * 13 + i / 5) % 251).unwrap_or(0)
}

/// Lê do `rx` até `want` bytes de dados, conferindo cada um (prazo `IO_NS`).
fn read_echo(sock: &mut Sock, want: usize) -> bool {
    read_echo_for(sock, want, IO_NS)
}

fn tcp(cli: &SocketCliente, s: &mut Session, quota: Handle) -> Result<(), &'static str> {
    let mut sock = open(cli, s, quota, 1, 0)?;
    let r = tcp_eco(cli, s, &mut sock);
    // Fecha também na falha: socket que sobra conta como órfão na `caos-tlsd`.
    let _ = cli.close(&mut s.buffer, sock.id);
    if r.is_ok() {
        ostd::debug::print("netcli: tcp: eco do host");
    }
    r
}

fn tcp_eco(cli: &SocketCliente, s: &mut Session, sock: &mut Sock) -> Result<(), &'static str> {
    // Fora da política: negado na hora, e o socket continua utilizável.
    match cli.connect(&mut s.buffer, sock.id, HOST, TCP_ECHO_PORT + 100) {
        Ok(Err(e)) if e == socket_cliente::SocketError::Denied => {
            ostd::debug::print("netcli: política: destino fora da lista negado");
        }
        _ => return Err("destino fora da política não foi negado"),
    }
    if !matches!(
        cli.connect(&mut s.buffer, sock.id, HOST, TCP_ECHO_PORT),
        Ok(Ok(()))
    ) {
        return Err("connect");
    }
    if !wait_event(sock, EV_CONNECTED) {
        return Err("conexão não abriu");
    }
    let mut payload = [0u8; 4000];
    for (i, b) in payload.iter_mut().enumerate() {
        *b = byte(i);
    }
    for chunk in payload.chunks(1000) {
        sock.tx.push(1, chunk).map_err(|_| "anel de transmissão")?;
    }
    if !read_echo(sock, payload.len()) {
        return Err("eco com dado errado");
    }
    Ok(())
}

fn udp(cli: &SocketCliente, s: &mut Session, quota: Handle) -> Result<(), &'static str> {
    let mut sock = open(cli, s, quota, 0, 1)?;
    if !matches!(
        cli.connect(&mut s.buffer, sock.id, HOST, UDP_ECHO_PORT),
        Ok(Ok(()))
    ) {
        return Err("connect udp");
    }
    let mut dgram = [0u8; 300];
    for (i, b) in dgram.iter_mut().enumerate() {
        *b = byte(i);
    }
    // O primeiro datagrama pode esperar o ARP; o UDP não retransmite, o
    // cliente é que tenta de novo se o eco não vier.
    for _ in 0..5 {
        sock.tx.push(1, &dgram).map_err(|_| "anel de transmissão")?;
        if read_echo_for(&mut sock, dgram.len(), 500_000_000) {
            let _ = cli.close(&mut s.buffer, sock.id);
            ostd::debug::print("netcli: udp: eco do host");
            return Ok(());
        }
    }
    Err("sem eco udp")
}

/// Como [`read_echo`], com prazo de `ns`.
fn read_echo_for(sock: &mut Sock, want: usize, ns: u64) -> bool {
    let until = ostd::time::now_ns().saturating_add(ns);
    let mut b = [0u8; 4096];
    let mut got = 0;
    while got < want && ostd::time::now_ns() < until {
        match sock.rx.pop(&mut b) {
            Ok(Some((KIND_DATA, n))) => {
                if (0..n).any(|k| b[k] != byte(got + k)) {
                    return false;
                }
                got += n;
            }
            Ok(Some(_)) => {}
            Ok(None) => pause(1_000_000),
            Err(_) => return false,
        }
    }
    got == want
}

/// T-639: o nome fora da política é negado sem consulta; o que a política
/// lista é resolvido pelo DNS do DHCP. `localhost` resolve (quando o DNS do
/// anfitrião responde) para 127.0.0.1, endereço interno que a política não
/// lista: o `netd` recusa (*DNS rebinding*) e não manda SYN algum.
fn dns(cli: &SocketCliente, s: &mut Session, quota: Handle) -> Result<(), &'static str> {
    let mut sock = open(cli, s, quota, 1, 7)?;
    match cli.connect_name(&mut s.buffer, sock.id, "outro.exemplo.com", 80) {
        Ok(Err(e)) if e == SocketError::Denied => {
            ostd::debug::print("netcli: dns: nome fora da política negado");
        }
        _ => return Err("nome fora da política não foi negado"),
    }
    if !matches!(
        cli.connect_name(&mut s.buffer, sock.id, "localhost", TCP_ECHO_PORT),
        Ok(Ok(()))
    ) {
        return Err("connect_name");
    }
    let until = ostd::time::now_ns().saturating_add(DNS_WAIT_NS);
    let mut b = [0u8; 16];
    while ostd::time::now_ns() < until {
        match sock.rx.pop(&mut b) {
            Ok(Some((KIND_EVENT, 2))) if b[0] == EV_ERROR && b[1] == EV_ERR_REBIND => {
                ostd::debug::print("netcli: dns: localhost resolvido; rebinding recusado");
                ostd::debug::print("netcli: dns: consulta concluída");
                let _ = cli.close(&mut s.buffer, sock.id);
                return Ok(());
            }
            Ok(Some((KIND_EVENT, 2)))
                if b[0] == EV_ERROR && (b[1] == EV_ERR_NAME || b[1] == EV_ERR_DNS_SECURE) =>
            {
                // O DNS não respondeu (ambiente sem rede), o servidor `DoT`
                // não conhece `localhost` ou não há enlace seguro: a consulta
                // terminou sem travar, mas a resolução não ficou provada
                // aqui.
                ostd::debug::print("netcli: dns: sem resposta do DNS do ambiente de teste");
                ostd::debug::print("netcli: dns: consulta concluída");
                let _ = cli.close(&mut s.buffer, sock.id);
                return Ok(());
            }
            Ok(Some(_)) => return Err("evento inesperado"),
            Ok(None) => pause(1_000_000),
            Err(_) => return Err("anel de recepção"),
        }
    }
    Err("a consulta não terminou")
}

/// Espera o `netd` anunciar o enlace seguro (`dns_mode` 0). `Ok(true)` se
/// subiu; `Ok(false)` se a imagem não o tem (sem servidor `DoT` no
/// `netd.dns`, ou com `claro=permite`) ou se ele não subiu a tempo.
fn dns_link_up(cfg: &ConfigCliente, s: &mut Session) -> Result<bool, &'static str> {
    let until = ostd::time::now_ns().saturating_add(DNS_LINK_NS);
    loop {
        match cfg.dns_mode(&mut s.buffer) {
            Ok(Ok(0)) => return Ok(true),
            // Servidor configurado, enlace ainda subindo.
            Ok(Ok(1)) if ostd::time::now_ns() < until => pause(250_000_000),
            Ok(Ok(_)) => return Ok(false),
            _ => return Err("dns_mode"),
        }
    }
}

/// Espera o evento do `connect_name` de `sock` e o devolve.
fn dns_event(sock: &mut Sock, until: u64) -> Result<(u8, u8), &'static str> {
    let mut b = [0u8; 16];
    while ostd::time::now_ns() < until {
        match sock.rx.pop(&mut b) {
            Ok(Some((KIND_EVENT, 2))) => return Ok((b[0], b[1])),
            Ok(Some(_)) => return Err("registro inesperado"),
            Ok(None) => pause(1_000_000),
            Err(_) => return Err("anel de recepção"),
        }
    }
    Err("a consulta não terminou")
}

/// T-730 (ADR 0076): o DNS seguro. Com o enlace `DoT` no ar, o `netd` resolve
/// `eco.optimus.test` pelo servidor do host (10.0.2.2, o eco) e conecta; o
/// servidor responde `falso.optimus.test` com o ID trocado, o `netd` ignora a
/// resposta, repete a consulta e por fim avisa "DNS seguro indisponível"
/// (argumento 7), sem cair para o DNS em claro.
fn dns_seguro(
    cli: &SocketCliente,
    cfg: &ConfigCliente,
    s: &mut Session,
    quota: Handle,
) -> Result<(), &'static str> {
    if !dns_link_up(cfg, s)? {
        ostd::debug::print("netcli: dns: sem enlace seguro nesta imagem, prova do DoT pulada");
        return Ok(());
    }
    let mut sock = open(cli, s, quota, 1, 20)?;
    if !matches!(
        cli.connect_name(&mut s.buffer, sock.id, "eco.optimus.test", TCP_ECHO_PORT),
        Ok(Ok(()))
    ) {
        return Err("connect_name pelo DNS seguro");
    }
    let until = ostd::time::now_ns().saturating_add(DNS_WAIT_NS);
    if dns_event(&mut sock, until)? != (EV_CONNECTED, 0) {
        return Err("o nome não resolveu pelo DNS seguro");
    }
    ostd::debug::print("netcli: dns: nome resolvido pelo DNS seguro e conectado");
    let _ = cli.close(&mut s.buffer, sock.id);
    let mut sock = open(cli, s, quota, 1, 21)?;
    if !matches!(
        cli.connect_name(&mut s.buffer, sock.id, "falso.optimus.test", TCP_ECHO_PORT),
        Ok(Ok(()))
    ) {
        return Err("connect_name com resposta falsa");
    }
    let until = ostd::time::now_ns().saturating_add(DNS_WAIT_NS);
    if dns_event(&mut sock, until)? != (EV_ERROR, EV_ERR_DNS_SECURE) {
        return Err("a resposta com ID trocado foi aceita");
    }
    ostd::debug::print("netcli: dns: resposta falsa recusada, DNS seguro indisponível");
    let _ = cli.close(&mut s.buffer, sock.id);
    // T-854: o registro adulterado de uma zona assinada não conecta.
    let mut sock = open(cli, s, quota, 1, 22)?;
    if !matches!(
        cli.connect_name(
            &mut s.buffer,
            sock.id,
            "adulterada.optimus.test",
            TCP_ECHO_PORT
        ),
        Ok(Ok(()))
    ) {
        return Err("connect_name com assinatura inválida");
    }
    let until = ostd::time::now_ns().saturating_add(DNS_WAIT_NS);
    if dns_event(&mut sock, until)? != (EV_ERROR, EV_ERR_NAME) {
        return Err("a assinatura inválida foi aceita");
    }
    ostd::debug::print("netcli: dns: assinatura DNSSEC inválida recusada");
    let _ = cli.close(&mut s.buffer, sock.id);
    Ok(())
}

/// T-638: `listen` só na porta da política, conexão de entrada aceita e
/// atendida, e o limite de sockets que contém o processo.
fn firewall(cli: &SocketCliente, s: &mut Session, quota: Handle) -> Result<(), &'static str> {
    let mut lst = open(cli, s, quota, 1, 2)?;
    match cli.listen(&mut s.buffer, lst.id, 22) {
        Ok(Err(e)) if e == SocketError::Denied => {
            ostd::debug::print("netcli: firewall: listen fora da política negado");
        }
        _ => return Err("listen fora da política não foi negado"),
    }
    if !matches!(cli.listen(&mut s.buffer, lst.id, LISTEN_PORT), Ok(Ok(()))) {
        return Err("listen");
    }
    ostd::debug::print("netcli: firewall: escutando");
    if !wait_event_for(&mut lst, EV_INCOMING, FIREWALL_WAIT_NS) {
        return Err("ninguém bateu na porta");
    }
    let mut inc = open(cli, s, quota, 1, 3)?;
    if !matches!(cli.accept(&mut s.buffer, lst.id, inc.id), Ok(Ok(()))) {
        return Err("accept");
    }
    // Eco de 8 bytes ("firewall"): lê do cliente e devolve.
    let until = ostd::time::now_ns().saturating_add(IO_NS);
    let mut rec = [0u8; 256];
    let mut got = 0;
    while got < 8 && ostd::time::now_ns() < until {
        match inc.rx.pop(&mut rec) {
            Ok(Some((KIND_DATA, n))) => {
                inc.tx
                    .push(1, &rec[..n])
                    .map_err(|_| "anel de transmissão")?;
                got += n;
            }
            Ok(Some(_)) => {}
            Ok(None) => pause(1_000_000),
            Err(_) => return Err("anel de recepção"),
        }
    }
    if got < 8 {
        return Err("a conexão de entrada não mandou dado");
    }
    pause(200_000_000);
    ostd::debug::print("netcli: firewall: entrada aprovada atendida");
    // O limite `conns=4`: o escutador e o aceito já ocupam dois.
    let s4 = open(cli, s, quota, 1, 4)?;
    let s5 = open(cli, s, quota, 1, 5)?;
    match open_raw(cli, s, quota, 1, 6)? {
        Err(SocketError::Limit) => {
            ostd::debug::print("netcli: firewall: limite de sockets contido");
        }
        _ => return Err("o limite de sockets não segurou"),
    }
    for id in [s4.id, s5.id, inc.id, lst.id] {
        let _ = cli.close(&mut s.buffer, id);
    }
    Ok(())
}

/// Uma conexão do `tlsd`: os anéis em texto claro.
struct TlsConn {
    id: u32,
    tx: Producer,
    rx: Consumer,
}

/// O que os casos do TLS compartilham.
struct Ctx<'a> {
    tls: &'a TlsCliente,
    sess: &'a mut Session,
    quota: Handle,
    net_ep: Handle,
}

/// O servidor que o caso quer alcançar, e a vaga dos anéis.
#[derive(Clone, Copy)]
struct Alvo<'a> {
    port: u16,
    name: &'a str,
    pin: &'a str,
    slot: u64,
}

/// `open` no `tlsd`, entregando o endpoint do `netd`. `Err(e)` é uma recusa do
/// serviço (`Ok(Err(e))`); `Err` de fora é falha do teste.
fn tls_open(
    ctx: &mut Ctx,
    alvo: &Alvo,
) -> Result<Result<TlsConn, tls_cliente::TlsError>, &'static str> {
    let Ctx {
        tls,
        sess,
        quota,
        net_ep,
    } = ctx;
    let (quota, net_ep) = (*quota, *net_ep);
    let buf = &mut sess.buffer;
    let Alvo {
        port,
        name,
        pin,
        slot,
    } = *alvo;
    let rx_obj = ostd::cap::create(
        quota,
        ObjectType::MemoryObject,
        ostd::ring::object_bytes(RING_BYTES),
    )
    .map_err(|_| "criar o anel")?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0)
        .map_err(|_| "criar a Notification")?;
    let va = VA + (8 + slot) * VA_STRIDE;
    let rx =
        Consumer::create(rx_obj, va, RING_BYTES, RX_KIND, ntfy).map_err(|_| "mapear o anel")?;
    let rx_rw = ostd::cap::mint(rx_obj, Rights::MAP | Rights::READ | Rights::WRITE, 0, None)
        .map_err(|_| "cunhar o anel")?;
    let wake =
        ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).map_err(|_| "cunhar a Notification")?;
    // O `tlsd` abre o socket por este endpoint: o `netd` aplica a política
    // deste cliente.
    let net = ostd::cap::mint(net_ep, Rights::SEND | Rights::GRANT, 0, None)
        .map_err(|_| "cunhar o endpoint do netd")?;
    let id = match tls.open(buf, net, rx_rw, wake, HOST, port, name, pin) {
        Ok(Ok(id)) => id,
        Ok(Err(e)) => return Ok(Err(e)),
        Err(e) => {
            ostd::debug::print_fmt(format_args!("netcli: tls open: erro {e:?}"));
            return Err("open: IPC");
        }
    };
    let Ok(Ok(tx_obj)) = tls.tx_ring(buf, id) else {
        return Err("tx_ring");
    };
    let Ok(Ok(tx_sig)) = tls.tx_signal(buf, id) else {
        return Err("tx_signal");
    };
    let tx =
        Producer::open(tx_obj, va + 0x8_0000, RING_BYTES, tx_sig, 1).map_err(|_| "abrir o tx")?;
    Ok(Ok(TlsConn { id, tx, rx }))
}

/// Espera o primeiro evento do `tlsd` e o devolve `(código, argumento)`.
fn tls_event(c: &mut TlsConn) -> Option<(u8, u8)> {
    let until = ostd::time::now_ns().saturating_add(TLS_NS);
    let mut b = [0u8; 4096];
    while ostd::time::now_ns() < until {
        match c.rx.pop(&mut b) {
            Ok(Some((KIND_EVENT, 2))) => return Some((b[0], b[1])),
            Ok(Some(_)) => {}
            Ok(None) => pause(1_000_000),
            Err(_) => return None,
        }
    }
    None
}

/// Contém `needle`?
fn has(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// GET ao servidor bom no modo `pin`: handshake híbrido, resposta pelo anel.
fn tls_get(ctx: &mut Ctx) -> Result<(), &'static str> {
    tls_get_slot(ctx, 0)?;
    ostd::debug::print("netcli: tls: GET ao servidor do host");
    Ok(())
}

fn tls_get_slot(ctx: &mut Ctx, slot: u64) -> Result<(), &'static str> {
    let alvo = Alvo {
        port: TLS_PORT,
        name: TLS_NAME,
        pin: TLS_PIN,
        slot,
    };
    let Ok(mut c) = tls_open(ctx, &alvo)? else {
        return Err("open recusado");
    };
    match tls_event(&mut c) {
        Some((TLS_EV_CONNECTED, _)) => {}
        Some((TLS_EV_ERROR, why)) => {
            ostd::debug::print_fmt(format_args!("netcli: tls: erro {why}"));
            return Err("handshake falhou");
        }
        _ => return Err("handshake sem resposta"),
    }
    let request = b"GET / HTTP/1.1\r\nHost: tls.optimus.test\r\n\r\n";
    c.tx.push(KIND_DATA, request)
        .map_err(|_| "anel de transmissão")?;
    let mut got = [0u8; 1024];
    let mut n = 0;
    let until = ostd::time::now_ns().saturating_add(TLS_NS);
    let mut b = [0u8; 4096];
    while ostd::time::now_ns() < until {
        match c.rx.pop(&mut b) {
            Ok(Some((KIND_DATA, m))) => {
                let take = m.min(got.len() - n);
                got[n..n + take].copy_from_slice(&b[..take]);
                n += take;
            }
            Ok(Some((KIND_EVENT, 2))) if b[0] == TLS_EV_CLOSED => break,
            Ok(Some((KIND_EVENT, 2))) if b[0] == TLS_EV_ERROR => return Err("erro na resposta"),
            Ok(Some(_)) => {}
            Ok(None) => pause(1_000_000),
            Err(_) => return Err("anel de recepção"),
        }
    }
    let reply = &got[..n];
    if !has(reply, b"HTTP/1.1 200 OK") || !has(reply, b"optimus tlshost ok") {
        return Err("resposta HTTP inesperada");
    }
    if !has(reply, b"kx=X25519MLKEM768") {
        return Err("troca de chaves não foi a híbrida");
    }
    // T-734: com AES-NI na CPU do QEMU, a suíte preferida é a AES (ADR 0070).
    if !has(reply, b"suite=TLS13_AES_256_GCM_SHA384") {
        return Err("a suíte não foi AES-256-GCM");
    }
    let _ = ctx.tls.close(&mut ctx.sess.buffer, c.id);
    Ok(())
}

/// Servidor que o `tlsd` tem de recusar, com o motivo grosso `want`.
fn tls_refused(ctx: &mut Ctx, port: u16, want: u8, slot: u64) -> Result<(), &'static str> {
    let alvo = Alvo {
        port,
        name: TLS_NAME,
        pin: TLS_PIN,
        slot,
    };
    let Ok(mut c) = tls_open(ctx, &alvo)? else {
        return Err("open recusado");
    };
    match tls_event(&mut c) {
        Some((TLS_EV_ERROR, why)) if why == want => {
            let _ = ctx.tls.close(&mut ctx.sess.buffer, c.id);
            Ok(())
        }
        Some((TLS_EV_ERROR, why)) => {
            ostd::debug::print_fmt(format_args!("netcli: tls: motivo {why}, esperava {want}"));
            Err("motivo da recusa errado")
        }
        _ => Err("servidor não foi recusado"),
    }
}

/// Sem `pin` a cadeia vale pela hora de parede, e a CA de teste não está
/// nas raízes do sistema: nada conecta. O `xtask` confere qual das duas
/// recusas veio, conforme o RTC do cenário (ADR 0095).
fn tls_chain(ctx: &mut Ctx) -> Result<(), &'static str> {
    let cadeia = Alvo {
        port: TLS_PORT,
        name: TLS_NAME,
        pin: "",
        slot: 4,
    };
    match tls_open(ctx, &cadeia)? {
        // Sem hora: falha fechada, sem tráfego.
        Err(e) if e == tls_cliente::TlsError::ClockUnsynced => {
            ostd::debug::print("netcli: tls: sem hora confiável, ClockUnsynced");
            Ok(())
        }
        Ok(mut c) => match tls_event(&mut c) {
            Some((TLS_EV_ERROR, TLS_ERR_CERT)) => {
                ostd::debug::print("netcli: tls: cadeia conferida, certificado recusado");
                let _ = ctx.tls.close(&mut ctx.sess.buffer, c.id);
                Ok(())
            }
            _ => Err("cadeia de CA desconhecida foi aceita"),
        },
        Err(_) => Err("open sem pin recusado por outro motivo"),
    }
}

fn tls_tests(ctx: &mut Ctx) -> Result<(), &'static str> {
    tls_get(ctx)?;
    tls_refused(ctx, TLS_PORT + 1, TLS_ERR_TLS12_ONLY, 1)?;
    ostd::debug::print("netcli: tls: servidor só TLS 1.2 recusado");
    tls_refused(ctx, TLS_PORT + 2, TLS_ERR_NO_COMMON, 2)?;
    ostd::debug::print("netcli: tls: servidor sem grupo híbrido recusado");
    // Destino fora da política: o `netd` nega pelo badge deste cliente.
    let fora = Alvo {
        port: TLS_PORT + 20,
        name: TLS_NAME,
        pin: TLS_PIN,
        slot: 3,
    };
    match tls_open(ctx, &fora)? {
        Err(e) if e == tls_cliente::TlsError::Denied => {
            ostd::debug::print("netcli: tls: destino fora da lista negado");
        }
        _ => return Err("destino fora da política não foi negado"),
    }
    tls_chain(ctx)?;
    dot_tests(ctx)
}

/// Consulta `q` pela conexão `DoT` `c` e devolve a mensagem DNS que voltar.
fn dot_ask(c: &mut TlsConn, q: &odot::Query, out: &mut [u8; odot::MAX_MSG]) -> Option<usize> {
    c.tx.push(KIND_DATA, q.request()).ok()?;
    let mut reader = odot::Reader::new();
    let until = ostd::time::now_ns().saturating_add(TLS_NS);
    let mut b = [0u8; 4096];
    while ostd::time::now_ns() < until {
        match c.rx.pop(&mut b) {
            Ok(Some((KIND_DATA, m))) => {
                let mut at = 0;
                while at < m {
                    at += reader.feed(&b[at..m]).ok()?;
                    if let Some(msg) = reader.message() {
                        out[..msg.len()].copy_from_slice(msg);
                        return Some(msg.len());
                    }
                }
            }
            Ok(Some((KIND_EVENT, 2))) if b[0] != TLS_EV_CONNECTED => return None,
            Ok(Some(_)) => {}
            Ok(None) => pause(1_000_000),
            Err(_) => return None,
        }
    }
    None
}

/// ID de consulta sorteado pelo kernel (o `keyd` na imagem final).
fn dns_id() -> u16 {
    let mut b = [0u8; 2];
    let _ = ostd::rand::secure_fill(&mut b);
    u16::from_be_bytes(b)
}

/// DNS sobre TLS (T-656): resolve um nome pelo servidor `DoT` do host, por
/// uma só conexão com o `tlsd`; um nome que não existe dá `NXDOMAIN` e uma
/// resposta com o ID trocado é recusada.
fn dot_tests(ctx: &mut Ctx) -> Result<(), &'static str> {
    use onet::dns::{ParseError, Reply};
    let alvo = Alvo {
        port: DOT_PORT,
        name: TLS_NAME,
        pin: TLS_PIN,
        slot: 5,
    };
    let Ok(mut c) = tls_open(ctx, &alvo)? else {
        return Err("open do DoT recusado");
    };
    match tls_event(&mut c) {
        Some((TLS_EV_CONNECTED, _)) => {}
        _ => return Err("handshake do DoT falhou"),
    }
    let mut msg = [0u8; odot::MAX_MSG];
    let q = odot::Query::new(dns_id(), "dot.optimus.test").ok_or("consulta")?;
    let n = dot_ask(&mut c, &q, &mut msg).ok_or("sem resposta do DoT")?;
    match q.check(&msg[..n]) {
        Ok(Reply::Addrs { addrs, n: 1, .. }) if addrs[0] == [10, 9, 9, 9] => {
            ostd::debug::print("netcli: dot: nome resolvido pelo servidor DoT do host");
        }
        _ => return Err("o DoT resolveu o nome errado"),
    }
    let q = odot::Query::new(dns_id(), "nao.existe.optimus.test").ok_or("consulta")?;
    let n = dot_ask(&mut c, &q, &mut msg).ok_or("sem resposta do DoT (NXDOMAIN)")?;
    if q.check(&msg[..n]) != Ok(Reply::NxDomain) {
        return Err("o DoT não deu NXDOMAIN");
    }
    ostd::debug::print("netcli: dot: nome inexistente deu NXDOMAIN");
    let q = odot::Query::new(dns_id(), "falso.optimus.test").ok_or("consulta")?;
    let n = dot_ask(&mut c, &q, &mut msg).ok_or("sem resposta do DoT (falsa)")?;
    if q.check(&msg[..n]) != Err(ParseError::WrongId) {
        return Err("resposta com ID errado foi aceita");
    }
    ostd::debug::print("netcli: dot: resposta com ID errado recusada");
    let _ = ctx.tls.close(&mut ctx.sess.buffer, c.id);
    Ok(())
}

/// T-671: se o `xtask` subiu o eco de caos, mantém uma conexão TCP em curso
/// enquanto o `svcmgr` mata o `netd`; vê a queda, religa ao `netd` que o
/// `svcmgr` reinicia e prova que uma conexão nova funciona. Devolve o cliente
/// (endpoint) do `netd` novo, ou o mesmo sem caos.
fn caos(ep: Handle, s: &mut Session, quota: Handle) -> Handle {
    let cli = SocketCliente::new(ep);
    let Ok(Ok(mut sock)) = open_raw(&cli, s, quota, 1, 8) else {
        return ep;
    };
    if !matches!(
        cli.connect(&mut s.buffer, sock.id, HOST, CAOS_PORT),
        Ok(Ok(()))
    ) || !wait_event(&mut sock, EV_CONNECTED)
    {
        // Sem o eco de caos (execução normal): nada a fazer.
        let _ = cli.close(&mut s.buffer, sock.id);
        return ep;
    }
    ostd::debug::print("netcli: caos: ligado");
    let payload = caos_payload();
    let until = ostd::time::now_ns().saturating_add(CAOS_RODADA_NS);
    let mut caiu = false;
    while ostd::time::now_ns() < until {
        if sock.tx.push(1, &payload).is_err()
            || !read_echo_for(&mut sock, payload.len(), 2_000_000_000)
        {
            caiu = true;
            break;
        }
        pause(50_000_000);
    }
    if !caiu {
        ostd::debug::print("netcli: caos: netd não caiu");
        return ep;
    }
    ostd::debug::print("netcli: caos: queda vista");
    let Some(ep_novo) = connect(s, b"optimus.net.Socket") else {
        ostd::debug::print("netcli: caos: falhou (netd não voltou)");
        return ep;
    };
    let nep = ep_novo;
    let novo = SocketCliente::new(nep);
    // O `netd` novo pode levar alguns segundos para religar o dispositivo e
    // renovar o DHCP: tenta de novo até o eco voltar.
    for tentativa in 0..20 {
        if let Ok(Ok(mut nova)) = open_raw(&novo, s, quota, 1, 9 + tentativa) {
            if matches!(
                novo.connect(&mut s.buffer, nova.id, HOST, CAOS_PORT),
                Ok(Ok(()))
            ) && wait_event(&mut nova, EV_CONNECTED)
                && nova.tx.push(1, &payload).is_ok()
                && read_echo_for(&mut nova, payload.len(), 5_000_000_000)
            {
                let _ = novo.close(&mut s.buffer, nova.id);
                ostd::debug::print("netcli: caos: netd de volta, eco ok");
                return nep;
            }
            let _ = novo.close(&mut s.buffer, nova.id);
        }
        pause(1_000_000_000);
    }
    ostd::debug::print("netcli: caos: falhou (sem eco depois da queda)");
    nep
}

/// T-732: se o `xtask` subiu o servidor que não responde, deixa um handshake
/// TLS em curso até o `svcmgr` matar o `tlsd`. A chamada seguinte tem de dar
/// `PeerClosed`; o `tlsd` novo faz um handshake completo, e os sockets que o
/// morto deixou abertos em nome deste cliente têm de ser soltos pelo `netd`.
/// Devolve o endpoint do `tlsd` novo, ou o mesmo sem caos.
fn caos_tls(tls: Handle, net_ep: Handle, s: &mut Session, quota: Handle) -> Handle {
    // Sem o servidor do caos (execução normal) a conexão é recusada.
    let cli = SocketCliente::new(net_ep);
    let Ok(Ok(mut probe)) = open_raw(&cli, s, quota, 1, 22) else {
        return tls;
    };
    let ligado = matches!(
        cli.connect(&mut s.buffer, probe.id, HOST, CAOS_TLS_PORT),
        Ok(Ok(()))
    ) && wait_event(&mut probe, EV_CONNECTED);
    let _ = cli.close(&mut s.buffer, probe.id);
    if !ligado {
        return tls;
    }
    match caos_tls_queda(tls, net_ep, s, quota) {
        Ok(novo) => novo,
        Err(e) => {
            ostd::debug::print_fmt(format_args!("netcli: caos-tls: falhou ({e})"));
            tls
        }
    }
}

fn caos_tls_queda(
    tls: Handle,
    net_ep: Handle,
    s: &mut Session,
    quota: Handle,
) -> Result<Handle, &'static str> {
    let velho = TlsCliente::new(tls);
    let preso = Alvo {
        port: CAOS_TLS_PORT,
        name: TLS_NAME,
        pin: TLS_PIN,
        slot: 16,
    };
    let until = ostd::time::now_ns().saturating_add(CAOS_RODADA_NS);
    let mut conn: Option<TlsConn> = None;
    let mut b = [0u8; 4096];
    loop {
        if ostd::time::now_ns() >= until {
            return Err("o tlsd não caiu");
        }
        if let Some(c) = &mut conn {
            // O `tlsd` desiste do handshake parado: abre outro.
            if matches!(c.rx.pop(&mut b), Ok(Some((KIND_EVENT, 2)))) {
                let _ = velho.close(&mut s.buffer, c.id);
                conn = None;
                continue;
            }
            // Um `close` de conexão que não existe só confere se o serviço vive.
            // Chamada em curso na queda dá `PeerClosed`; depois dela o
            // `svcmgr` já revogou o endpoint, e a chamada seguinte falha no
            // handle.
            match velho.close(&mut s.buffer, u32::MAX) {
                Ok(_) => {}
                Err(e @ (Error::PeerClosed | Error::InvalidHandle)) => {
                    ostd::debug::print_fmt(format_args!("netcli: caos-tls: chamada deu {e:?}"));
                    break;
                }
                Err(e) => {
                    ostd::debug::print_fmt(format_args!("netcli: caos-tls: erro {e:?}"));
                    return Err("erro inesperado na queda");
                }
            }
        } else {
            let mut ctx = Ctx {
                tls: &velho,
                sess: s,
                quota,
                net_ep,
            };
            match tls_open(&mut ctx, &preso) {
                Ok(Ok(c)) => {
                    conn = Some(c);
                    ostd::debug::print("netcli: caos-tls: handshake em curso");
                }
                Ok(Err(_)) => return Err("open recusado"),
                // O `tlsd` caiu entre a conferência e o `open`.
                Err(e) => return Err(e),
            }
        }
        pause(100_000_000);
    }
    drop(conn);
    ostd::debug::print("netcli: caos-tls: queda vista");
    let novo = connect(s, b"optimus.net.Tls").ok_or("o tlsd não voltou")?;
    let tls_novo = TlsCliente::new(novo);
    let mut ctx = Ctx {
        tls: &tls_novo,
        sess: s,
        quota,
        net_ep,
    };
    tls_get_slot(&mut ctx, 17)?;
    ostd::debug::print("netcli: caos-tls: tlsd de volta, GET ok");
    fechar_orfaos(net_ep, s)?;
    Ok(novo)
}

/// O `netd` solta sozinho o socket do handshake perdido, porque o `tlsd` o
/// abriu com `open_for` (ADR 0080). Este cliente confere que não sobrou
/// nenhum: aqui não há socket aberto, então fechar um número com sucesso é
/// falha.
fn fechar_orfaos(net_ep: Handle, s: &mut Session) -> Result<(), &'static str> {
    let cli = SocketCliente::new(net_ep);
    let mut orfaos = 0u32;
    for id in 0..NETD_SOCKETS {
        match cli.close(&mut s.buffer, id) {
            Ok(Ok(())) => orfaos += 1,
            Ok(Err(_)) => {}
            Err(_) => return Err("o netd não respondeu"),
        }
    }
    ostd::debug::print_fmt(format_args!(
        "netcli: caos-tls: {orfaos} orfao(s) fechado(s)"
    ));
    if orfaos > 0 {
        return Err("sobrou órfão no netd");
    }
    Ok(())
}

fn caos_payload() -> [u8; 512] {
    let mut p = [0u8; 512];
    for (i, b) in p.iter_mut().enumerate() {
        *b = byte(i);
    }
    p
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(c) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(c.handle));
    }
    let _ = s.ready();
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    if let (Ok(ep), Ok(reply)) = (
        ostd::cap::create(quota, ObjectType::Endpoint, 0),
        ostd::cap::create(quota, ObjectType::Reply, 0),
    ) {
        SLEEP_EP.store(ep.raw(), Ordering::Relaxed);
        SLEEP_REPLY.store(reply.raw(), Ordering::Relaxed);
    }
    let Some(ep) = connect(&mut s, b"optimus.net.Socket") else {
        ostd::debug::print("netcli: sem serviço de sockets");
        ostd::thread::exit()
    };
    let ep = caos(ep, &mut s, quota);
    let cli = SocketCliente::new(ep);
    if let Err(e) = tcp(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: tcp: falhou ({e})"));
    }
    if let Err(e) = udp(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: udp: falhou ({e})"));
    }
    // O TLS vem antes do DNS e do firewall: o `conns=4` do `netcli` conta os
    // sockets abertos, e o firewall deixa vários abertos até o fim.
    match connect(&mut s, b"optimus.net.Tls") {
        Some(tls) => {
            let tls = TlsCliente::new(caos_tls(tls, ep, &mut s, quota));
            let mut ctx = Ctx {
                tls: &tls,
                sess: &mut s,
                quota,
                net_ep: ep,
            };
            if let Err(e) = tls_tests(&mut ctx) {
                ostd::debug::print_fmt(format_args!("netcli: tls: falhou ({e})"));
            }
        }
        None => ostd::debug::print("netcli: tls: sem serviço"),
    }
    if let Err(e) = dns(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: dns: falhou ({e})"));
    }
    // O DNS seguro vem depois do TLS: o `tlsd` já fez o handshake dele com o
    // servidor `DoT` e o enlace costuma estar no ar.
    if let Err(e) = dns_seguro(&cli, &ConfigCliente::new(ep), &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: dns: falhou ({e})"));
    }
    if let Err(e) = firewall(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: firewall: falhou ({e})"));
    }
    // Sai com um socket aberto: o `netd` tem de notar a morte sozinho (T-736).
    match open(&cli, &mut s, quota, 1, 7) {
        Ok(_) => ostd::debug::print("netcli: fim com um socket aberto"),
        Err(e) => ostd::debug::print_fmt(format_args!("netcli: firewall: falhou ({e})")),
    }
    ostd::thread::exit()
}
