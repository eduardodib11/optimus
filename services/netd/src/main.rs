//! `netd` (T-630 a T-635; ADR 0017, 0064, 0068 e 0069): a pilha IP em
//! espaço de usuário. É o único cliente do `NetDevice` do driver de rede:
//! pega a sessão, liga o anel de recepção que ele consome e escreve no anel
//! de transmissão que o driver consome (ADR 0064). Os protocolos moram em
//! `onet` e se testam no host; aqui ficam só a cola com os anéis e o relógio.
//! O laço dorme na `Notification` do anel de recepção, que um `Timer`
//! periódico também sinaliza, e a cada volta esvazia o anel e dá a vez ao
//! relógio da pilha.
//!
//! Se o `netd` morre, o `svcmgr` o reinicia e o driver aceita o anel de
//! recepção do processo novo (ADR 0068, item 6).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::ring::{Consumer, Producer};
use ostd::rt::Start;
use ostd::svc::Session;

mod dnslink;
mod net_cliente;
#[allow(unused_imports, reason = "código gerado")]
mod netconfig_servidor;
mod probe;
mod rings;
mod servico;
#[allow(unused_imports, reason = "código gerado")]
mod socket_servidor;

use net_cliente::NetDeviceCliente;
use onet::dnscfg::DnsConfig;
use onet::eth::{self, Mac};
use onet::stack::Link;
use servico::Net;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Quanto esperar o driver partir e o intervalo entre as tentativas.
const WAIT_NS: u64 = 8_000_000_000;
const TRY_NS: u64 = 50_000_000;
/// Prazo de cada `connect`: curto, para sair logo se o `svcmgr` desligar.
const CALL_NS: u64 = 200_000_000;
/// Anéis do `NetDevice`: 16 KiB de dados cada (o que `info()` informa).
const RING_BYTES: u32 = 16384;
/// Onde os anéis ficam mapeados. O religamento a um driver reiniciado
/// alterna entre dois pares de endereços: o `Nic` velho ainda está mapeado
/// quando o novo se liga (T-731).
const TX_VA: [u64; 2] = [0x30_0100_0000, 0x30_0300_0000];
const RX_VA: [u64; 2] = [0x30_0200_0000, 0x30_0400_0000];
/// Prazo de cada chamada de verificação do driver (`info`) e intervalo entre
/// duas verificações: 100 ms bastam para o `netd` notar a queda enquanto o
/// `svcmgr` religa o driver em ~100 ms, e uma chamada a cada 100 ms custa
/// pouco ao laço.
const LIVE_CALL_NS: u64 = 20_000_000;
pub(crate) const LIVE_EVERY_NS: u64 = 100_000_000;
/// Prazo de cada tentativa de religar ao driver reiniciado.
const REATTACH_CALL_NS: u64 = 50_000_000;
/// `kind` do registro de quadro nos dois anéis (ADR 0064).
pub(crate) const FRAME_KIND: u16 = 1;
/// Bits da `Notification` do `netd`: o anel de recepção e a espera do `pause`.
const RX_BIT: u64 = 1;
const TIMER_BIT: u64 = 2;
/// Imagem de teste (`xtask test`, `OPTIMUS_KTEST_DEBUG`): só ela faz as
/// provas ao roteador do QEMU e as registra; a imagem normal não gera tráfego
/// que ninguém pediu.
pub(crate) const TESTE: bool = option_env!("OPTIMUS_KTEST_DEBUG").is_some();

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

/// Espera por `ntfy` até `TRY_NS` passarem, sem `thread_local!` (o `sleep` do
/// `ostd` aloca no heap, e a cota do `netd` não paga o segmento de 2 MiB) e
/// sem ceder a vez em laço: o `netd` tem prioridade 150, acima da do driver
/// (120), que ficaria sem CPU.
fn pause(timer: Handle, ntfy: Handle) {
    let _ = ostd::cap::ntfy_poll(ntfy);
    let armed = ostd::cap::arm_timer(
        timer,
        ntfy,
        TIMER_BIT,
        TRY_NS,
        0,
        ostd::kabi::timer::RELATIVE,
    );
    if armed.is_ok() {
        let _ = ostd::cap::ntfy_wait(ntfy);
    }
}

/// Espera o driver partir: `connect` devolve `NotRunning` até ele chamar `ready`.
fn connect(s: &mut Session, name: &[u8], timer: Handle, ntfy: Handle) -> Option<Handle> {
    let iid = interface_id(name);
    let until = ostd::time::now_ns().saturating_add(WAIT_NS);
    while ostd::time::now_ns() < until {
        let call_until = ostd::time::now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(iid, 0, call_until) {
            Ok(Ok(h)) => return Some(h),
            // O `svcmgr` encerrou: sair já.
            Err(Error::TimedOut) | Ok(Err(_)) => {}
            Err(_) => return None,
        }
        pause(timer, ntfy);
    }
    None
}

/// A interface de rede: MAC e os dois anéis do `NetDevice`.
pub(crate) struct Nic {
    mac: Mac,
    tx: Producer,
    rx: Consumer,
    /// Endpoint do `NetDevice` do driver (para ver se ele ainda vive) e o
    /// objeto do anel de recepção, que o `netd` apaga ao trocar de driver.
    ep: Handle,
    rx_obj: Handle,
    /// As outras capabilities da ligação (sessão, anel e sinal do driver, sinal
    /// e mapa do anel de recepção), apagadas junto com as de cima.
    held: [Handle; 5],
    /// Par de endereços em uso (`TX_VA` e `RX_VA`).
    slot: usize,
}

/// Os quadros da pilha saem pelo anel de transmissão.
pub(crate) struct TxLink<'a>(pub(crate) &'a mut Producer);

impl Link for TxLink<'_> {
    fn send(&mut self, frame: &[u8]) -> bool {
        self.0.push(FRAME_KIND, frame).is_ok()
    }
}

impl Nic {
    /// Liga ao driver pelo contrato (ADR 0064): `info`, a sessão, o anel de
    /// transmissão do driver e o anel de recepção que o `netd` cria.
    fn attach(
        s: &mut Session,
        ep: Handle,
        quota: Handle,
        ntfy: Handle,
        slot: usize,
    ) -> Option<Self> {
        let cli = NetDeviceCliente::new(ep);
        let buf = &mut s.buffer;
        let info = cli.info(buf).ok()?.ok()?;
        if info.mac == 0
            || info.ring_bytes != RING_BYTES
            || usize::from(info.max_frame) != eth::MAX_FRAME
            || usize::from(info.mtu) != eth::MTU
        {
            return None;
        }
        let session_ep = cli.session(buf).ok()?.ok()?;
        let session = NetDeviceCliente::new(session_ep);
        let tx_obj = session.tx_ring(buf).ok()?.ok()?;
        let tx_sig = session.tx_signal(buf).ok()?.ok()?;
        let rx_obj = ostd::cap::create(
            quota,
            ObjectType::MemoryObject,
            ostd::ring::object_bytes(RING_BYTES),
        )
        .ok()?;
        let rx = Consumer::create(rx_obj, RX_VA[slot], RING_BYTES, 0x0E02, ntfy).ok()?;
        let rx_sig = ostd::cap::mint(ntfy, Rights::SIGNAL, 0, None).ok()?;
        let rx_rw =
            ostd::cap::mint(rx_obj, Rights::MAP | Rights::READ | Rights::WRITE, 0, None).ok()?;
        session.attach_rx(buf, rx_rw, rx_sig).ok()?.ok()?;
        let tx = Producer::open(tx_obj, TX_VA[slot], RING_BYTES, tx_sig, RX_BIT).ok()?;
        Some(Self {
            mac: Mac::from_u64(info.mac),
            tx,
            rx,
            ep,
            rx_obj,
            held: [session_ep, tx_obj, tx_sig, rx_sig, rx_rw],
            slot,
        })
    }

    /// O driver ainda atende? `info` é barato e responde ao prazo curto; só
    /// uma resposta de erro do kernel (endpoint revogado, `PeerClosed`) diz
    /// que ele morreu. Um prazo vencido é driver ocupado, não morto.
    pub(crate) fn alive(&self, s: &mut Session) -> bool {
        // `info` é o método de ordinal 0: o rótulo é o id da interface nos
        // 32 bits altos (ADR 0033). O cliente gerado não aceita prazo.
        let label = u64::from(interface_id(b"optimus.net.NetDevice")) << 32;
        let mut saida = [0u8; 16];
        let until = ostd::time::now_ns().saturating_add(LIVE_CALL_NS);
        !matches!(
            ostd::ipc::call_corpo(self.ep, &mut s.buffer, label, &[], &mut saida, until),
            Err(e) if e != Error::TimedOut
        )
    }

    /// Uma tentativa de ligar ao driver que o `svcmgr` reiniciou (ADR 0067,
    /// item 4: o driver novo parte com os mesmos recursos). `None` enquanto
    /// ele ainda não chamou `ready` ou se `info` não bate com o que o `netd`
    /// já configurou (o MAC é o do `Stack`).
    pub(crate) fn reattach(&self, s: &mut Session, quota: Handle, ntfy: Handle) -> Option<Self> {
        let until = ostd::time::now_ns().saturating_add(REATTACH_CALL_NS);
        let ep = s
            .connect_svc_until(interface_id(b"optimus.net.NetDevice"), 0, until)
            .ok()?
            .ok()?;
        let nic = Self::attach(s, ep, quota, ntfy, 1 - self.slot);
        if nic.as_ref().is_none_or(|n| n.mac != self.mac) {
            let _ = ostd::cap::delete(ep);
            return None;
        }
        nic
    }

    /// Larga o que o driver morto deixou: o endpoint e o anel de recepção.
    /// Os mapas somem quando o `Nic` cai.
    pub(crate) fn release(self) {
        let _ = ostd::cap::delete(self.ep);
        let _ = ostd::cap::delete(self.rx_obj);
        for h in self.held {
            let _ = ostd::cap::delete(h);
        }
    }
}

/// Lê o `netd.dns` do bootfs pelo `svcmgr` (T-730; ADR 0076, item 7). Sem o
/// arquivo, ou com texto inválido, vale o padrão: sem servidor `DoT` e sem
/// consulta em claro, ou seja, `connect_name` falha fechado.
fn load_dns(s: &mut Session) -> DnsConfig {
    let mut buf = [0u8; osvc::MAX_POLICY];
    let text = s
        .net_dns(&mut buf)
        .ok()
        .and_then(|n| core::str::from_utf8(&buf[..n]).ok());
    let cfg = match text.map(DnsConfig::parse) {
        Some(Ok(c)) => c,
        Some(Err(e)) => {
            ostd::debug::print_fmt(format_args!("netd: dns: netd.dns inválido ({e:?}), padrão"));
            DnsConfig::DEFAULT
        }
        None => DnsConfig::DEFAULT,
    };
    match cfg.dot {
        Some(d) => ostd::debug::print_fmt(format_args!(
            "netd: dns: servidor DoT {}.{}.{}.{}:{}, consulta em claro {}",
            d.ip[0],
            d.ip[1],
            d.ip[2],
            d.ip[3],
            d.port,
            if cfg.plain { "permitida" } else { "negada" }
        )),
        None => ostd::debug::print_fmt(format_args!(
            "netd: dns: sem servidor DoT, consulta em claro {}",
            if cfg.plain { "permitida" } else { "negada" }
        )),
    }
    if cfg.anchor.is_some() {
        ostd::debug::print("netd: dns: DNSSEC com a âncora do netd.dns");
    }
    cfg
}

/// Laço da pilha: dorme até chegar quadro ou vencer o relógio, esvazia o
/// anel de recepção e dá a vez ao relógio.
fn run(s: &mut Session, quota: Handle) -> Result<(), &'static str> {
    let timer = ostd::cap::create(quota, ObjectType::Timer, 0).map_err(|_| "criar o Timer")?;
    let ntfy = ostd::cap::create(quota, ObjectType::Notification, 0)
        .map_err(|_| "criar a Notification")?;
    let ep = connect(s, b"optimus.net.NetDevice", timer, ntfy).ok_or("sem driver de rede")?;
    let nic = Nic::attach(s, ep, quota, ntfy, 0).ok_or("ligar ao NetDevice")?;
    // O endpoint de `Socket@1` que o `svcmgr` cria para o `netd` servir.
    let ep = s
        .boot
        .provided(interface_id(b"optimus.net.Socket"))
        .map(Handle::from_raw)
        .ok_or("sem endpoint de sockets")?;
    let dns = load_dns(s);
    // Sem o `timed` não há hora e o DNSSEC falha fechado.
    let clock = s.connect(interface_id(b"optimus.time.Clock"), 0).ok();
    let mut net = Net::new(s, nic, quota, ntfy, ep, clock, dns).map_err(|_| "criar o serviço")?;
    net.run()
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
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let _ = s.ready();
    if let Err(e) = run(&mut s, quota) {
        ostd::debug::print_fmt(format_args!("netd: falhou: {e}"));
    }
    ostd::thread::exit()
}
