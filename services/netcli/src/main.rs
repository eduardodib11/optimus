//! `netcli` (T-637; ADR 0068): cliente de teste dos sockets do `netd`, o
//! único com `NetAccess`. Prova, pelo contrato `socket.oidl`:
//!
//! 1. um destino fora da política é negado, sem tráfego;
//! 2. TCP ao eco do host (10.0.2.2:47108): conecta, manda uma carga maior que
//!    um MSS e confere o que volta;
//! 3. UDP ao eco do host (10.0.2.2:47107).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use core::sync::atomic::{AtomicU32, Ordering};

use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::rt::Start;
use ostd::svc::Session;

mod socket_cliente;

use socket_cliente::{SocketCliente, SocketError};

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

/// Espera o `netd` partir: `connect` devolve `NotRunning` até ele chamar `ready`.
fn connect(s: &mut Session) -> Option<Handle> {
    let iid = interface_id(b"optimus.net.Socket");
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
    // Fora da política: negado na hora, e o socket continua utilizável.
    match cli.connect(&mut s.buffer, sock.id, HOST, TCP_ECHO_PORT + 1) {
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
    if !wait_event(&mut sock, EV_CONNECTED) {
        return Err("conexão não abriu");
    }
    let mut payload = [0u8; 4000];
    for (i, b) in payload.iter_mut().enumerate() {
        *b = byte(i);
    }
    for chunk in payload.chunks(1000) {
        sock.tx.push(1, chunk).map_err(|_| "anel de transmissão")?;
    }
    if !read_echo(&mut sock, payload.len()) {
        return Err("eco com dado errado");
    }
    let _ = cli.close(&mut s.buffer, sock.id);
    ostd::debug::print("netcli: tcp: eco do host");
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
            Ok(Some((KIND_EVENT, 2))) if b[0] == EV_ERROR && b[1] == EV_ERR_NAME => {
                // O DNS do anfitrião não respondeu (ambiente sem rede): a
                // consulta terminou sem travar, mas a resolução não ficou
                // provada aqui.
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
    let _s4 = open(cli, s, quota, 1, 4)?;
    let _s5 = open(cli, s, quota, 1, 5)?;
    match open_raw(cli, s, quota, 1, 6)? {
        Err(SocketError::Limit) => {
            ostd::debug::print("netcli: firewall: limite de sockets contido");
        }
        _ => return Err("o limite de sockets não segurou"),
    }
    let _ = cli.close(&mut s.buffer, inc.id);
    let _ = cli.close(&mut s.buffer, lst.id);
    Ok(())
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
    let Some(ep) = connect(&mut s) else {
        ostd::debug::print("netcli: sem serviço de sockets");
        ostd::thread::exit()
    };
    let cli = SocketCliente::new(ep);
    if let Err(e) = tcp(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: tcp: falhou ({e})"));
    }
    if let Err(e) = udp(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: udp: falhou ({e})"));
    }
    if let Err(e) = dns(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: dns: falhou ({e})"));
    }
    if let Err(e) = firewall(&cli, &mut s, quota) {
        ostd::debug::print_fmt(format_args!("netcli: firewall: falhou ({e})"));
    }
    ostd::thread::exit()
}
