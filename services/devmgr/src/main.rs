//! `devmgr` (ADR 0042; T-401): serviço de usuário, filho do `svcmgr`, dono
//! dos nós de dispositivo. Atende `optimus.dev.DeviceBus@1`: guarda cada
//! nó publicado no [`odev::Registry`] e escreve no log o nó e o driver que
//! casa com ele.
//!
//! Na partida, o `devmgr` lê do `svcmgr` a lista de drivers do conjunto
//! compilado, com as regras de `[match]` (`Supervisor.driver`, 1.1), e casa
//! cada nó com o mais específico (ADR 0042, item 3). Depois de responder a
//! quem publicou, parte o driver casado com os recursos do nó
//! ([`bind`]). Quando o `svcmgr` revoga o endpoint no desligamento, o
//! `devmgr` sai.
//!
//! As faltas de DMA (ADR 0055, item 6) chegam por uma segunda thread, que só
//! espera a notificação de faltas, sem prazo, e passa os bits ao laço
//! principal por `ipc_call` ao próprio endpoint, com o badge
//! [`FAULT_BADGE`]. O laço trata a falta em série com os pedidos do
//! `DeviceBus`: nenhum estado é dividido entre as threads, e com a máquina
//! parada nada acorda.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use odev::wire::{self, Method, Resources};
use odev::{Bus, Driver, Node, Outcome, Registry, Rule};
use ostd::ipc;
use ostd::kabi::{Error, Handle, ObjectType, Rights};
use ostd::rt::Start;
use ostd::svc::Session;

mod bind;

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Maior pedido que o `devmgr` recebe (o de `publish_routes` é o maior).
const REQ_BYTES: usize = wire::MAX_ROUTES_BYTES;
const _: () = assert!(wire::MAX_PUBLISH_BYTES <= REQ_BYTES);
/// Teto de nós guardados.
const MAX_NODES: usize = 256;
/// Badge da capability com que a thread de faltas chama o próprio endpoint
/// (ADR 0055, item 6). O badge de cliente do `svcmgr` tem os 16 bits altos
/// zerados (geração de 16 bits acima do id), então este nunca colide.
const FAULT_BADGE: u64 = u64::MAX;
/// Pilha da thread de faltas.
const FAULT_STACK: usize = 16 * 1024;
/// Faltas de DMA de um mesmo driver aceitas na janela [`FAULT_WINDOW_NS`];
/// a seguinte o deixa parado (ADR 0051, item 4).
const MAX_FAULTS: usize = 3;
const FAULT_WINDOW_NS: u64 = 60_000_000_000;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Escreve o nó e o resultado do casamento.
fn log(node: &Node, res: &wire::Resources, outcome: &Outcome<'_>) {
    let driver = match outcome {
        Outcome::None => "sem driver",
        Outcome::Driver(d) => d.name.as_str(),
        Outcome::Tie(..) => "empate entre drivers",
    };
    let (v, d) = node.pci_id.unwrap_or((0, 0));
    match (node.bus, res.bdf) {
        (Bus::Pci, Some(bdf)) => ostd::debug::print_fmt(format_args!(
            "devmgr: nó {:02x}:{:02x}.{} {v:04x}:{d:04x} {} BARs: {driver}",
            bdf >> 8,
            (bdf >> 3) & 0x1f,
            bdf & 7,
            res.bars.iter().flatten().count()
        )),
        _ => ostd::debug::print_fmt(format_args!(
            "devmgr: nó {:#x} {:?}: {driver}",
            node.id, node.compatible
        )),
    }
}

/// Os drivers do conjunto compilado, pela ordem do `svcmgr`, com o id de
/// cada um. Uma regra ilegível fica de fora (o `mkmanifest` já as confere).
fn drivers(s: &mut Session) -> (Vec<Driver>, Vec<u32>) {
    let (mut out, mut ids) = (Vec::new(), Vec::new());
    let mut buf = [0u8; osvc::MAX_DRIVER_BYTES];
    let mut index = 0u16;
    while let Ok(info) = s.driver(index, &mut buf) {
        out.push(Driver {
            name: String::from(info.name),
            rules: info.rules().iter().filter_map(|r| Rule::parse(r)).collect(),
        });
        ids.push(info.id);
        index += 1;
        if index >= info.total {
            break;
        }
    }
    (out, ids)
}

/// O `devmgr` em serviço.
struct Devmgr {
    s: Session,
    /// Cota de dispositivo (`kernel:device`) e janela ECAM (`kernel:ecam`).
    device: Option<Handle>,
    ecam: Option<Handle>,
    drivers: Vec<Driver>,
    ids: Vec<u32>,
    reg: Registry,
    bound: Vec<bind::Bound>,
    /// Notificação das faltas de DMA (um bit por driver).
    faults: Handle,
    /// Instantes das faltas recentes de cada driver.
    history: Vec<(u32, Vec<u64>)>,
    /// Funções de ponta da máquina, achadas na partida (T-856).
    endpoints: Vec<u16>,
}

impl Devmgr {
    /// Atende um `publish`: o rótulo e o corpo da resposta e, se casou, o
    /// driver a partir com os recursos do nó.
    fn publish(&mut self, req: &[u8], out: &mut [u8]) -> ((u64, usize), Option<(u32, Resources)>) {
        let Ok((node, res)) = wire::decode_publish(req) else {
            return ((osvc::REPLY_BAD_MESSAGE, 0), None);
        };
        match self.reg.publish(node, res) {
            Ok(node) => {
                let outcome = odev::best_match(&self.drivers, node);
                log(node, &res, &outcome);
                if let (true, Some(bdf)) = (self.reg.route_count() > 0, res.bdf) {
                    self.intx(bdf);
                }
                let id = match outcome {
                    Outcome::Driver(d) => self
                        .drivers
                        .iter()
                        .position(|x| core::ptr::eq(x, d))
                        .and_then(|i| self.ids.get(i).copied()),
                    _ => None,
                };
                ((osvc::REPLY_OK, 0), id.map(|id| (id, res)))
            }
            Err(e) => (
                (osvc::REPLY_ERR, wire::encode_error(e, out).unwrap_or(0)),
                None,
            ),
        }
    }

    /// Resolve e escreve a IRQ legada (`INTx`) de uma função PCI pela rota
    /// do `_PRT`: o pino vem do registrador `0x3D` (T-513).
    fn intx(&self, bdf: u16) {
        let Some(pin) = self.ecam.and_then(|e| bind::interrupt_pin(e, bdf)) else {
            return;
        };
        if let Some(gsi) = self.reg.legacy_gsi(bdf, pin) {
            ostd::debug::print_fmt(format_args!(
                "devmgr: {:02x}:{:02x}.{} INT{} -> GSI {gsi}",
                bdf >> 8,
                (bdf >> 3) & 0x1f,
                bdf & 7,
                char::from(b'A' + pin - 1)
            ));
        }
    }

    /// Atende um `publish_routes`: guarda as rotas `INTx` do `_PRT`.
    fn routes(&mut self, req: &[u8]) -> (u64, usize) {
        let Ok(routes) = wire::decode_routes(req) else {
            return (osvc::REPLY_BAD_MESSAGE, 0);
        };
        ostd::debug::print_fmt(format_args!("devmgr: {} rotas _PRT", routes.len()));
        self.reg.set_routes(routes);
        let functions: Vec<u16> = self.reg.nodes().filter_map(|(_, r)| r.bdf).collect();
        for bdf in functions {
            self.intx(bdf);
        }
        (osvc::REPLY_OK, 0)
    }

    /// Parte o driver `id` com os recursos do nó (depois de responder a
    /// quem publicou).
    fn start(&mut self, id: u32, res: &Resources) {
        let _ = self.start_gen(id, res, 0);
    }

    /// [`start`](Self::start) com o número da partida (ADR 0051, item 5).
    fn start_gen(&mut self, id: u32, res: &Resources, generation: u32) -> bool {
        let Some(device) = self.device else {
            ostd::debug::print("devmgr: sem kernel:device, driver não parte");
            return false;
        };
        let ecam = self.ecam;
        if self.bound.iter().any(|b| b.driver == id) {
            ostd::debug::print("devmgr: driver já ligado a outro nó");
            return false;
        }
        match bind::start(&mut self.s, device, ecam, self.faults, id, res, generation) {
            Ok(b) => {
                ostd::debug::print_fmt(format_args!(
                    "devmgr: driver partiu com {} recursos",
                    b.originals.len()
                ));
                self.bound.push(b);
                true
            }
            Err(e) => {
                ostd::debug::print_fmt(format_args!("devmgr: driver não partiu: {e:?}"));
                false
            }
        }
    }

    /// Nome do driver `id`, para o log.
    fn driver_name(&self, id: u32) -> &str {
        self.ids
            .iter()
            .position(|&x| x == id)
            .and_then(|i| self.drivers.get(i))
            .map_or("?", |d| d.name.as_str())
    }

    /// Trata cada driver cujo bit de falta de DMA veio em `bits`; `woke` é
    /// quando a thread de faltas acordou com eles.
    fn faulted(&mut self, bits: u64, woke: u64) {
        let hit: Vec<u32> = self
            .bound
            .iter()
            .filter(|b| bits & bind::fault_bit(b.driver) != 0)
            .map(|b| b.driver)
            .collect();
        for id in hit {
            self.contain(id, woke);
        }
    }

    /// Contém o driver `id` que fez DMA fora do domínio (ADR 0051, itens 3
    /// e 4): o `svcmgr` o para, os recursos dele saem (o domínio morre e a
    /// IOMMU passa a barrar o dispositivo) e, dentro do teto de faltas, o
    /// driver parte de novo com recursos novos. O log registra o tempo
    /// desde `woke` até os recursos saírem (ADR 0055, item 7).
    fn contain(&mut self, id: u32, woke: u64) {
        let Some(i) = self.bound.iter().position(|b| b.driver == id) else {
            return;
        };
        let b = self.bound.swap_remove(i);
        let name = String::from(self.driver_name(id));
        ostd::debug::print_fmt(format_args!(
            "devmgr: falta de DMA do driver {name}: contido"
        ));
        if let Err(e) = self.s.driver_stop(id) {
            ostd::debug::print_fmt(format_args!("devmgr: driver {name} não parou: {e:?}"));
        }
        // O dispositivo para antes de perder o domínio (T-750) e também não
        // entra ligado no domínio da próxima partida.
        if let (Some(ecam), Some(bdf)) = (self.ecam, b.res.bdf) {
            bind::stop_dma(ecam, bdf);
        }
        // O dispositivo sai do domínio já: sem ele a IOMMU barra todo DMA,
        // mesmo que alguma cópia do domínio ainda não tenha morrido.
        if let (Some(domain), Some(bdf)) = (b.domain, b.res.bdf) {
            let _ = ostd::dev::dma_bind(domain, bdf, false);
        }
        for h in b.originals {
            let _ = ostd::cap::delete(h);
        }
        let now = ostd::time::now_ns();
        ostd::debug::print_fmt(format_args!(
            "devmgr: {name} contido {} µs depois da falta",
            now.saturating_sub(woke) / 1000
        ));
        let k = self
            .history
            .iter()
            .position(|h| h.0 == id)
            .unwrap_or_else(|| {
                self.history.push((id, Vec::new()));
                self.history.len() - 1
            });
        let times = &mut self.history[k].1;
        times.retain(|&t| now.saturating_sub(t) < FAULT_WINDOW_NS);
        times.push(now);
        if times.len() > MAX_FAULTS {
            ostd::debug::print_fmt(format_args!(
                "devmgr: driver {name} isolado após {} faltas",
                times.len()
            ));
            return;
        }
        if self.start_gen(id, &b.res, b.generation + 1) {
            ostd::debug::print_fmt(format_args!("devmgr: driver {name} reiniciado"));
        }
    }

    /// Na partida, desliga o bus master de cada função que ficou ligada sem
    /// driver vivo (T-856): o que um `devmgr` morto à força deixou para
    /// trás, ou o firmware. Quem tem driver vivo tem um `DmaDomain` vivo
    /// (o driver e o `svcmgr` seguram cópias), e o kernel recusa ligar a
    /// função a outro: é essa recusa que a poupa.
    fn stop_orphans(&self) {
        let (Some(ecam), Some(device)) = (self.ecam, self.device) else {
            return;
        };
        let (mut stopped, mut owned) = (0, 0);
        for &bdf in &self.endpoints {
            if !bind::bus_master(ecam, bdf) {
                continue;
            }
            let Ok(probe) = ostd::cap::create(device, ObjectType::DmaDomain, 0) else {
                ostd::debug::print("devmgr: sem domínio para conferir o bus master");
                return;
            };
            match ostd::dev::dma_bind(probe, bdf, true) {
                Ok(()) => {
                    bind::stop_dma(ecam, bdf);
                    let _ = ostd::dev::dma_bind(probe, bdf, false);
                    stopped += 1;
                    ostd::debug::print_fmt(format_args!(
                        "devmgr: {:02x}:{:02x}.{}: bus master sem driver vivo, desligado",
                        bdf >> 8,
                        (bdf >> 3) & 0x1f,
                        bdf & 7
                    ));
                }
                Err(_) => owned += 1,
            }
            let _ = ostd::cap::delete(probe);
        }
        if stopped + owned > 0 {
            ostd::debug::print_fmt(format_args!(
                "devmgr: bus master: {stopped} desligados, {owned} com dono"
            ));
        }
    }

    /// Na saída, com os drivers já mortos, desliga todo bus master (T-750).
    /// Devolve quantas funções estavam ligadas.
    fn stop_all(&self) -> usize {
        let Some(ecam) = self.ecam else {
            return 0;
        };
        let mut stopped = 0;
        for &bdf in &self.endpoints {
            if bind::bus_master(ecam, bdf) {
                bind::stop_dma(ecam, bdf);
                stopped += 1;
            }
        }
        stopped
    }

    fn serve(&mut self, ep: Handle, quota: Handle) -> Error {
        let reply = match ostd::cap::create(quota, ObjectType::Reply, 0) {
            Ok(r) => r,
            Err(e) => return e,
        };
        let mut req = [0u8; REQ_BYTES];
        let mut out = [0u8; 8];
        loop {
            let r = match ipc::recv_corpo(ep, reply, &mut self.s.buffer, &mut req, 0) {
                Ok(r) => r,
                Err(Error::InvalidArgument) => {
                    let _ = ipc::send(reply, &ipc::Message::new(osvc::REPLY_BAD_MESSAGE, &[]), 0);
                    continue;
                }
                Err(e) => return e,
            };
            if r.badge == FAULT_BADGE {
                // A thread de faltas volta a esperar já; as faltas que
                // chegarem enquanto esta é tratada ficam como bits.
                let _ = ipc::send(reply, &ipc::Message::new(osvc::REPLY_OK, &[]), 0);
                let word = |i: usize| {
                    let mut w = [0u8; 8];
                    w.copy_from_slice(&req[i * 8..i * 8 + 8]);
                    u64::from_le_bytes(w)
                };
                self.faulted(word(0), word(1));
                continue;
            }
            let ((label, n), start) = match wire::method_of(r.rotulo) {
                Some(Method::Publish) => self.publish(&req[..r.corpo], &mut out),
                Some(Method::PublishRoutes) => (self.routes(&req[..r.corpo]), None),
                None => ((osvc::REPLY_UNKNOWN_METHOD, 0), None),
            };
            let _ = ipc::responde_corpo(reply, &mut self.s.buffer, label, &out[..n], 0);
            if let Some((id, res)) = start {
                self.start(id, &res);
            }
        }
    }
}

/// A thread de faltas (ADR 0055, item 6): espera, sem prazo, a notificação
/// e manda os bits e o instante em que acordou ao laço por `send`, a
/// capability de envio com [`FAULT_BADGE`]. Termina quando o endpoint some.
fn wait_faults(faults: Handle, send: Handle) {
    while let Ok(bits) = ostd::cap::ntfy_wait(faults) {
        let woke = ostd::time::now_ns();
        if ipc::call(send, &ipc::Message::new(0, &[bits, woke]), 0).is_err() {
            return;
        }
    }
}

fn main(start: Start) -> ! {
    let mut s = match Session::start(start.args) {
        Ok(s) => s,
        Err(e) => {
            ostd::debug::print_fmt(format_args!("devmgr: sem a sessão do svcmgr ({e:?})"));
            ostd::thread::exit()
        }
    };
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    if let Some(log) = s
        .boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(b"debug"))
    {
        ostd::debug::set_log(Handle::from_raw(log.handle));
    }
    let Some(ep) = s.boot.provided(wire::interface_id()).map(Handle::from_raw) else {
        ostd::debug::print("devmgr: descritor sem o endpoint do DeviceBus");
        ostd::thread::exit()
    };
    let kernel_cap = |name: &[u8]| {
        s.boot
            .caps()
            .iter()
            .find(|c| c.kind == KIND_KERNEL && c.name_hash == hash(name))
            .map(|c| Handle::from_raw(c.handle))
    };
    let (device, ecam) = (kernel_cap(b"device"), kernel_cap(b"ecam"));
    let (drivers, ids) = drivers(&mut s);
    ostd::debug::print_fmt(format_args!(
        "devmgr: {} drivers no conjunto",
        drivers.len()
    ));
    let Ok(faults) = ostd::cap::create(quota, ObjectType::Notification, 0) else {
        ostd::debug::print("devmgr: sem notificação de faltas de DMA");
        ostd::thread::exit()
    };
    let waiter = ostd::cap::mint(ep, Rights::SEND, FAULT_BADGE, None).and_then(|send| {
        ostd::thread::Builder::new()
            .stack_size(FAULT_STACK)
            .spawn(move || wait_faults(faults, send))
    });
    if waiter.is_err() {
        ostd::debug::print("devmgr: sem a thread de faltas de DMA");
        ostd::thread::exit()
    }
    let mut d = Devmgr {
        s,
        device,
        ecam,
        drivers,
        ids,
        reg: Registry::new(MAX_NODES),
        bound: Vec::new(),
        faults,
        history: Vec::new(),
        endpoints: ecam.map(bind::endpoints).unwrap_or_default(),
    };
    // Antes de `ready`: nenhum nó chega enquanto a conferência roda.
    d.stop_orphans();
    if d.s.ready().is_ok() {
        let end = d.serve(ep, quota);
        // Os domínios de DMA morrem com este processo, e o `svcmgr` matou os
        // drivers sem que eles resetassem os dispositivos (T-750).
        let stopped = d.stop_all();
        ostd::debug::print_fmt(format_args!(
            "devmgr: DMA desligado em {stopped} dispositivos"
        ));
        ostd::debug::print_fmt(format_args!("devmgr: encerrado ({end:?})"));
    }
    // A thread de faltas sai junto.
    let _ = ostd::thread::exit_group(0);
    ostd::thread::exit()
}
