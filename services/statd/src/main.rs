//! `statd` (T-819; ADR 0089): junta uma vez por segundo a carga de CPU, a
//! memória, a rede, o isolamento de DMA e o que o `svcmgr` conta, e serve
//! `optimus.sys.Status@1` e, no mesmo endpoint, `optimus.hud.Feed@1`.
//!
//! O disco sai zerado (desconhecido): o `optfs` ainda não informa o espaço.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

// Stubs do `oidlc`: o do `Feed` é o que o `cockpit` já tem.
#[path = "../../cockpit/src/hud_servidor.rs"]
mod hud_servidor;
#[allow(unused_imports, reason = "código gerado")]
mod sys_servidor;

use ostd::ipc::{self, Message};
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::rt::Start;
use ostd::stats::Stats;
use ostd::svc::{Session, SvcError};
use ostd::vm::SELF;
use statd::{BLOCO_BYTES, Carga, Rede, Retrato};

ostd::entry!(main);

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Onde fica mapeada a página de contadores.
const STATS_VA: u64 = 0x30_0000_0000;
/// Resolução do que é publicado (ADR 0089, item 5).
const PERIODO_NS: u64 = 1_000_000_000;
/// Prazo das chamadas ao `svcmgr` e ao `netd`.
const CALL_NS: u64 = 200_000_000;
/// Consultas seguidas ao `netd` que podem falhar antes de a rede cair.
const FALHAS_REDE: u8 = 3;
/// Rótulos de `optimus.net.Config@1`, os do cliente gerado.
const CONFIG_STATUS: u64 = 0xA18C_CC64_0001_0000;
const CONFIG_DNS_MODE: u64 = 0xA18C_CC64_0001_0001;
/// Bytes de um quadro do sistema.
const QUADRO: u64 = 4096;

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

fn kernel_cap(s: &Session, name: &[u8]) -> Option<Handle> {
    let h = hash(name);
    s.boot
        .caps()
        .iter()
        .find(|c| c.kind == KIND_KERNEL && c.name_hash == h)
        .map(|c| Handle::from_raw(c.handle))
}

/// Um método sem parâmetros do `netd`, com prazo: o cliente gerado espera
/// para sempre, e um `netd` preso levaria o `statd` junto. `Ok(None)` é o
/// erro da própria interface.
fn config<'a>(
    s: &mut Session,
    netd: Handle,
    rotulo: u64,
    saida: &'a mut [u8],
) -> Result<Option<&'a [u8]>, Error> {
    let until = ostd::time::now_ns().saturating_add(CALL_NS);
    let (resposta, n) = ipc::call_corpo(netd, &mut s.buffer, rotulo, &[], saida, until)?;
    Ok((resposta >> 62 == 0).then(|| &saida[..n]))
}

/// Há endereço, e como o `netd` consulta nomes.
fn consulta(s: &mut Session, netd: Handle) -> Result<Rede, Error> {
    let mut saida = [0u8; 24];
    // `NetStatus`: o `ip` nos bytes 8 a 11 (ADR 0033).
    let ip = config(s, netd, CONFIG_STATUS, &mut saida)?.and_then(|c| c.get(8..12));
    if ip.is_none_or(|ip| ip == [0; 4]) {
        return Ok(Rede::Desconectada);
    }
    let mut saida = [0u8; 8];
    Ok(
        match config(s, netd, CONFIG_DNS_MODE, &mut saida)?.and_then(|c| c.first()) {
            Some(0) => Rede::Segura,
            Some(2) => Rede::EmClaro,
            _ => Rede::SemDns,
        },
    )
}

/// As fontes e o que saiu delas.
struct Estado {
    stats: Option<Stats>,
    carga: Carga,
    /// O `netd`, ligado quando ele sobe; `sem_rede` se fora do manifesto.
    rede: Option<Handle>,
    sem_rede: bool,
    /// Consultas seguidas ao `netd` que falharam.
    falhas_rede: u8,
    retrato: Retrato,
    /// Versão do bloco, o `cursor` do `Feed`.
    cursor: u64,
    bloco: [u8; BLOCO_BYTES],
    len: usize,
    resposta: [u8; 8 + BLOCO_BYTES],
}

impl Estado {
    /// A rede agora; uma falha solta o endpoint, para ligar de novo.
    fn rede(&mut self, s: &mut Session) -> Rede {
        if self.rede.is_none() && !self.sem_rede {
            let until = ostd::time::now_ns().saturating_add(CALL_NS);
            match s.connect_svc_until(hash(b"optimus.net.Socket@1"), 0, until) {
                Ok(Ok(h)) => self.rede = Some(h),
                Ok(Err(SvcError::NotInManifest)) => self.sem_rede = true,
                _ => {}
            }
        }
        let Some(netd) = self.rede else {
            return Rede::Desconectada;
        };
        if let Ok(rede) = consulta(s, netd) {
            self.falhas_rede = 0;
            return rede;
        }
        let _ = ostd::cap::delete(netd);
        self.rede = None;
        self.falhas_rede = self.falhas_rede.saturating_add(1);
        // Uma demora passageira não derruba a rede na tela.
        if self.falhas_rede < FALHAS_REDE {
            self.retrato.rede
        } else {
            Rede::Desconectada
        }
    }

    fn amostra(&mut self, s: &mut Session) {
        let antes = self.retrato;
        if let Some(stats) = &self.stats {
            self.retrato.cpu = self
                .carga
                .amostra(ostd::time::now_ns(), stats.cpus(), |i| stats.cpu(i));
        }
        if let Ok(m) = ostd::mem::stats() {
            self.retrato.memoria_total = m.total.saturating_mul(QUADRO);
            self.retrato.memoria_usada = m.total.saturating_sub(m.free).saturating_mul(QUADRO);
        }
        self.retrato.rede = self.rede(s);
        self.retrato.dma_isolado = ostd::dev::dma_isolated().unwrap_or(false);
        let until = ostd::time::now_ns().saturating_add(CALL_NS);
        if let Ok(h) = s.health_until(until) {
            self.retrato.faltas_dma = h.dma_faults;
            self.retrato.reiniciados = h.restarted;
        }
        if self.len != 0 && self.retrato.valores() == antes.valores() {
            return;
        }
        let Some(len) = statd::bloco(&self.retrato, &mut self.bloco) else {
            return;
        };
        // CPU e memória mudam o tempo todo: o registro só leva o resto.
        let r = &self.retrato;
        if self.len == 0 || r.valores()[2..] != antes.valores()[2..] {
            ostd::debug::print_fmt(format_args!(
                "statd: cpu={} mem={} n={} d={} f={} re={}",
                r.cpu,
                r.memoria(),
                r.rede as u8,
                u8::from(r.dma_isolado),
                r.faltas_dma,
                r.reiniciados
            ));
        }
        self.len = len;
        self.cursor += 1;
    }
}

impl sys_servidor::Status for Estado {
    fn get(
        &mut self,
        _: &sys_servidor::Contexto,
    ) -> Result<sys_servidor::SystemStatus, sys_servidor::StatusError> {
        let r = &self.retrato;
        if r.memoria_total == 0 {
            return Err(sys_servidor::StatusError::Unavailable);
        }
        Ok(sys_servidor::SystemStatus {
            cpu_percent: r.cpu,
            memory_used: r.memoria_usada,
            memory_total: r.memoria_total,
            disk_free: 0,
            disk_total: 0,
            network_up: r.rede != Rede::Desconectada,
            dma_isolated: r.dma_isolado,
            dma_faults: r.faltas_dma,
            dns_in_clear: r.rede == Rede::EmClaro,
            restarted_services: r.reiniciados,
        })
    }
}

impl hud_servidor::Feed for Estado {
    fn ler(
        &mut self,
        _: &hud_servidor::Contexto,
        cursor: u64,
    ) -> Result<&[u8], hud_servidor::HudError> {
        self.resposta[..8].copy_from_slice(&self.cursor.to_le_bytes());
        let mut len = 8;
        if cursor != self.cursor {
            self.resposta[8..8 + self.len].copy_from_slice(&self.bloco[..self.len]);
            len += self.len;
        }
        Ok(&self.resposta[..len])
    }
}

/// Responde um pedido pela interface do rótulo.
fn atender(s: &mut Session, estado: &mut Estado, rec: &ipc::Received, reply: Handle) {
    let mut corpo = [0u8; 8];
    let mut saida = [0u8; 8 + BLOCO_BYTES + 8];
    let feito = ipc::copia(&mut s.buffer, &rec.msg, &mut corpo)
        .ok()
        .and_then(|len| {
            let interface = u32::try_from(rec.msg.label >> 32).ok()?;
            if interface == sys_servidor::ID_STATUS {
                let pedido = sys_servidor::Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &corpo[..len],
                    caps: &[],
                };
                let d = sys_servidor::despacha_status(estado, 0, &pedido, &mut saida, &mut [])?;
                Some((d.rotulo, d.corpo))
            } else {
                let pedido = hud_servidor::Entrada {
                    rotulo: rec.msg.label,
                    badge: rec.badge,
                    corpo: &corpo[..len],
                    caps: &[],
                };
                let d = hud_servidor::despacha_feed(estado, 0, &pedido, &mut saida, &mut [])?;
                Some((d.rotulo, d.corpo))
            }
        });
    let resposta = match feito {
        Some((rotulo, n)) => ipc::monta(&mut s.buffer, rotulo, &saida[..n]).ok(),
        None => Some(Message::new(osvc::REPLY_BAD_MESSAGE, &[])),
    };
    if let Some(r) = resposta {
        let _ = ipc::send(reply, &r, 0);
    }
}

fn serve(s: &mut Session, estado: &mut Estado, ep: Handle, reply: Handle) {
    let mut proxima = 0;
    loop {
        if ostd::time::now_ns() >= proxima {
            estado.amostra(s);
            proxima = ostd::time::now_ns().saturating_add(PERIODO_NS);
        }
        match ipc::recv(ep, reply, proxima) {
            Ok(rec) => atender(s, estado, &rec, reply),
            Err(Error::TimedOut | Error::PeerClosed) => {}
            Err(_) => return,
        }
    }
}

fn main(start: Start) -> ! {
    let Ok(mut s) = Session::start(start.args) else {
        ostd::thread::exit()
    };
    if let Some(h) = kernel_cap(&s, b"debug") {
        ostd::debug::set_log(h);
    }
    let quota = Handle::from_raw(s.boot.quota().unwrap_or(0));
    let ep = s.boot.provided(hash(b"optimus.sys.Status@1"));
    let reply = ostd::cap::create(quota, ObjectType::Reply, 0);
    let (Some(ep), Ok(reply)) = (ep.map(Handle::from_raw), reply) else {
        ostd::thread::exit()
    };
    let stats = kernel_cap(&s, b"stats").and_then(|h| Stats::new(SELF, h, STATS_VA).ok());
    if stats.is_none() {
        ostd::debug::print("statd: sem a página de contadores");
    }
    let mut estado = Estado {
        stats,
        carga: Carga::default(),
        rede: None,
        sem_rede: false,
        falhas_rede: 0,
        retrato: Retrato::default(),
        cursor: 0,
        bloco: [0; BLOCO_BYTES],
        len: 0,
        resposta: [0; 8 + BLOCO_BYTES],
    };
    if s.ready().is_ok() {
        serve(&mut s, &mut estado, ep, reply);
    }
    ostd::thread::exit()
}
