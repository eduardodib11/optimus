//! `cockpit` (T-718, T-719): lê o teclado e, a cada segundo, o estado local;
//! quando algo muda, desenha o modo na camada `shell` do `displayd` (e o
//! mini-HUD do Foco na `overlay`).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod hud;
mod hud_servidor;
// Stubs do `oidlc` que já existem no cliente do contrato.
#[path = "../../surfcli/src/surface_cliente.rs"]
mod surface_cliente;

use cockpit::estado::{Estado, Rede};
use cockpit::fabrica::Saude;
use cockpit::modo::{Cockpit, Modo, PASSOS_BOOT};
use cockpit::modos::MINI;
use cockpit::repouso::Tela;
use cockpit::rolagem::Mapa;
use ohud::Rows;
use ohud::token::{self, Snapshot};
use oinput::client::{self, Input};
use ostd::kabi::{Handle, ObjectType, Rights};
use ostd::ring::Consumer;
use ostd::rt::Start;
use ostd::svc::{Session, SvcError};
use ostd::time::{Duration, now_ns};
use ostd::vm::{Mapping, SELF};
use surface_cliente::{Role, SurfaceCliente, SurfaceError};

/// `kind` das capabilities de origem do kernel no descritor (ADR 0034).
const KIND_KERNEL: u8 = 5;
/// Onde ficam mapeadas a superfície, a do mini-HUD e o anel de entrada.
const SHELL_VA: u64 = 0x30_0000_0000;
const MINI_VA: u64 = 0x31_0000_0000;
const INPUT_VA: u64 = 0x32_0000_0000;
/// Quanto esperar um provedor subir ou um quadro sair.
const WAIT_NS: u64 = 10_000_000_000;
const CALL_NS: u64 = 200_000_000;
const PERIODO_NS: u64 = 1_000_000_000;
/// Leituras seguidas do `statd` que podem falhar antes de a última linha
/// deixar de valer: ele tem uma thread só e às vezes demora a atender.
const FALHAS: u8 = 5;
/// De quanto em quanto o teclado é lido.
const TECLADO_NS: u64 = 30_000_000;
const MINUTO_NS: i64 = 60_000_000_000;

ostd::entry!(main);

fn hash(text: &[u8]) -> u32 {
    let h = optcrypt::blake3::hash(text);
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// O endpoint de `interface`, esperando o provedor subir.
fn connect(s: &mut Session, interface: &[u8]) -> Option<Handle> {
    let until = now_ns().saturating_add(WAIT_NS);
    loop {
        let call = now_ns().saturating_add(CALL_NS);
        match s.connect_svc_until(hash(interface), 0, call) {
            Ok(Ok(h)) => return Some(h),
            Ok(Err(SvcError::NotInManifest)) => return None,
            _ if now_ns() < until => ostd::time::sleep(Duration::from_millis(50)),
            _ => return None,
        }
    }
}

/// O `Feed` do `statd` e a última linha que veio dele.
#[derive(Default)]
struct Statd {
    ep: Option<Handle>,
    cursor: u64,
    linha: Option<Rows>,
    falhas: u8,
    /// O `xtask` já pode ler no registro que o retrato veio do `statd`.
    avisou: bool,
    /// Fora do manifesto: não adianta insistir.
    ausente: bool,
}

impl Statd {
    /// A linha de agora. Uma falha solta o endpoint, para ligar de novo, e
    /// guarda a linha anterior por [`FALHAS`] leituras.
    fn ler(&mut self, s: &mut Session) -> Option<&Rows> {
        if self.ep.is_none() && !self.ausente {
            let until = now_ns().saturating_add(CALL_NS);
            match s.connect_svc_until(hash(b"optimus.sys.Status@1"), 0, until) {
                Ok(Ok(h)) => (self.ep, self.cursor) = (Some(h), 0),
                Ok(Err(SvcError::NotInManifest)) => self.ausente = true,
                _ => {}
            }
        }
        if let Some((cursor, dados)) = self.ep.and_then(|ep| hud::ler(s, ep, self.cursor)) {
            (self.cursor, self.falhas) = (cursor, 0);
            if let Ok(Snapshot::Table(t)) = token::decode(&dados) {
                self.linha = Some(t);
            }
        } else {
            if let Some(ep) = self.ep.take() {
                let _ = ostd::cap::delete(ep);
            }
            self.falhas = self.falhas.saturating_add(1);
            if self.falhas >= FALHAS {
                self.linha = None;
            }
        }
        self.linha.as_ref()
    }
}

/// O retrato de agora, só com leituras locais. A carga, a memória, a rede e a
/// segurança vêm do `statd` (ADR 0089); sem ele ficam a memória e o
/// isolamento que o kernel diz, e a rede como desconectada.
fn ler(s: &mut Session, statd: &mut Statd, boot: Option<(i64, u64)>) -> Estado {
    let cpus = ostd::thread::cpus().map_or(1, |(n, _)| u32::try_from(n).unwrap_or(u32::MAX));
    let ram = ostd::mem::stats().map_or(0, |m| {
        let usados = m.total.saturating_sub(m.free);
        u8::try_from(usados.saturating_mul(100) / m.total.max(1)).unwrap_or(100)
    });
    let minuto = boot.and_then(|(wall, at)| {
        let wall = wall.checked_add(i64::try_from(now_ns().checked_sub(at)?).ok()?)?;
        u16::try_from(wall.div_euclid(MINUTO_NS).rem_euclid(24 * 60)).ok()
    });
    let mut estado = Estado {
        cpus,
        cpu: 0,
        ram,
        rede: Rede::Desconectada,
        dma_isolado: ostd::dev::dma_isolated().unwrap_or(false),
        minuto,
    };
    let aplicou = statd.ler(s).is_some_and(|linha| estado.aplicar(linha));
    if aplicou && !statd.avisou {
        // O `xtask` confere que o Repouso lê do `statd`.
        ostd::debug::print("cockpit: estado do statd");
        statd.avisou = true;
    }
    estado
}

/// Espera o buffer ser liberado e o próximo quadro (bits 0 e 1).
fn quadro(notify: Handle) -> bool {
    let until = now_ns().saturating_add(WAIT_NS);
    let mut bits = 0;
    loop {
        bits |= ostd::cap::ntfy_poll(notify).unwrap_or(0);
        if bits & 0b11 == 0b11 {
            return true;
        }
        if now_ns() > until {
            return false;
        }
        // Dorme só enquanto falta aviso: o que o sono passar do ponto sai do
        // orçamento de 33,3 ms do quadro (T-753).
        ostd::time::sleep(Duration::from_millis(1));
    }
}

/// `present` da superfície inteira.
fn present(display: &SurfaceCliente, s: &mut Session, id: u32) -> Option<()> {
    let r = [0u64; 16];
    display
        .present(
            &mut s.buffer,
            id,
            0,
            r[0],
            r[1],
            r[2],
            r[3],
            r[4],
            r[5],
            r[6],
            r[7],
            r[8],
            r[9],
            r[10],
            r[11],
            r[12],
            r[13],
            r[14],
            r[15],
        )
        .ok()?
        .ok()
}

/// A ligação com o `displayd`.
struct Display {
    cliente: SurfaceCliente,
    notify: Handle,
    quota: Handle,
}

/// Uma superfície: o buffer mapeado e, enquanto está na tela, o id dela.
struct Camada {
    obj: Handle,
    map: Mapping,
    id: Option<u32>,
}

impl Display {
    /// Um buffer de `largura` por `altura` em `va`, ainda fora da tela.
    fn camada(&self, va: u64, largura: u16, altura: u16) -> Option<Camada> {
        let bytes = (u64::from(passo(largura)) * u64::from(altura)).next_multiple_of(4096);
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, bytes).ok()?;
        let map = Mapping::new(SELF, obj, va, bytes, ostd::kabi::vm::WRITE).ok()?;
        Some(Camada { obj, map, id: None })
    }

    /// Copia o quadro para a camada, apresenta e espera o `displayd`.
    fn mostrar(
        &self,
        s: &mut Session,
        camada: &mut Camada,
        (largura, altura, papel): (u16, u16, Role),
        pixels: &[u32],
    ) -> Option<()> {
        let stride = passo(largura);
        let linhas = camada.map.bytes_mut()?.chunks_exact_mut(stride as usize);
        for (destino, linha) in linhas.zip(pixels.chunks_exact(usize::from(largura))) {
            for (d, p) in destino.chunks_exact_mut(4).zip(linha) {
                d.copy_from_slice(&p.to_le_bytes());
            }
        }
        let id = if let Some(id) = camada.id {
            id
        } else {
            let read = ostd::cap::mint(camada.obj, Rights::MAP | Rights::READ, 0, None).ok()?;
            let id = self
                .cliente
                .create_surface(&mut s.buffer, read, largura, altura, stride, papel)
                .ok()?
                .ok()?;
            let _ = ostd::cap::delete(read);
            camada.id = Some(id);
            id
        };
        present(&self.cliente, s, id)?;
        quadro(self.notify).then_some(())
    }

    /// Tira a camada da tela.
    fn esconder(&self, s: &mut Session, camada: &mut Camada) -> Option<()> {
        if let Some(id) = camada.id.take() {
            self.cliente.destroy_surface(&mut s.buffer, id).ok()?.ok()?;
        }
        Some(())
    }

    /// Cria o anel de teclado e o entrega ao `displayd`.
    fn teclado(&self, s: &mut Session) -> Option<Consumer> {
        let bytes = ostd::ring::object_bytes(client::RING_BYTES);
        let obj = ostd::cap::create(self.quota, ObjectType::MemoryObject, bytes).ok()?;
        let ring = Consumer::create(
            obj,
            INPUT_VA,
            client::RING_BYTES,
            client::RING_KIND,
            self.notify,
        )
        .ok()?;
        let rw = ostd::cap::mint(obj, Rights::MAP | Rights::READ | Rights::WRITE, 0, None).ok()?;
        let signal = ostd::cap::mint(self.notify, Rights::SIGNAL, 0, None).ok()?;
        self.cliente
            .attach_input(&mut s.buffer, rw, signal)
            .ok()?
            .ok()?;
        Some(ring)
    }
}

/// Bytes de uma linha de `largura` pixels.
fn passo(largura: u16) -> u32 {
    (u32::from(largura) * 4).next_multiple_of(16)
}

/// Aplica as teclas e os cliques que chegaram sobre o quadro de `mapa`.
/// `true` se a tela pode ter mudado.
fn entrada(ring: &mut Consumer, cockpit: &mut Cockpit, mapa: &Mapa) -> bool {
    let mut mudou = false;
    let mut rec = [0u8; 8];
    while let Ok(Some((kind, n))) = ring.pop(&mut rec) {
        match client::decode(kind, &rec[..n]) {
            Some(Input::Key { code, pressed }) => mudou |= cockpit.tecla(code, pressed),
            Some(Input::Pointer { x, y, buttons }) => {
                mudou |= cockpit.ponteiro(x, y, buttons, mapa);
            }
            None => {}
        }
    }
    mudou
}

/// Passa a leitura `e` para o `cockpit`; `true` se ela vale um quadro novo.
fn assimilar(
    cockpit: &mut Cockpit,
    estado: &mut Option<Estado>,
    e: Estado,
    saude: Saude,
    cabine: bool,
) -> bool {
    // Só o Repouso e a Cabine mostram a carga, que oscila o tempo todo: fora
    // deles ela não vale um quadro novo.
    let visivel = |e: Estado| match cockpit.modo {
        Modo::Repouso => e,
        _ if cabine => e,
        _ => Estado { cpu: 0, ..e },
    };
    let mut mudou = estado.map(visivel) != Some(visivel(e));
    *estado = Some(e);
    let antes = (cockpit.modo, cockpit.saude);
    let historico = cabine.then(|| cockpit.historico.clone());
    cockpit.estado(&e);
    cockpit.saude = saude;
    mudou |= antes != (cockpit.modo, cockpit.saude);
    // O gráfico de fábrica anda enquanto as leituras mudarem.
    mudou |= historico.is_some_and(|h| h != cockpit.historico);
    mudou
}

/// Liga a superfície `shell` e a mantém em dia; só volta em erro. `mostrou`
/// diz se algum quadro chegou à tela.
fn run(s: &mut Session, mostrou: &mut bool) -> Option<()> {
    let quota = Handle::from_raw(s.boot.quota()?);
    let cliente = SurfaceCliente::new(connect(s, b"optimus.display.Surface@1")?);
    let notify = ostd::cap::create(quota, ObjectType::Notification, 0).ok()?;
    let signal = ostd::cap::mint(notify, Rights::SIGNAL, 0, None).ok()?;
    cliente.set_notify(&mut s.buffer, signal).ok()?.ok()?;
    let saida = match cliente.output(&mut s.buffer).ok()? {
        Ok(saida) => saida,
        // Máquina sem dispositivo de vídeo: fica parado, sem reinício em laço.
        Err(SurfaceError::Io) => {
            ostd::debug::print("cockpit: sem vídeo");
            loop {
                ostd::time::sleep(core::time::Duration::from_secs(1));
            }
        }
        Err(_) => return None,
    };
    let display = Display {
        cliente,
        notify,
        quota,
    };
    let (largura, altura) = (saida.width, saida.height.checked_sub(saida.top)?);
    let mut tela = Tela::new(largura, altura, holo::Scale::default())?;
    let mut shell = display.camada(SHELL_VA, largura, altura)?;
    let (mini_l, mini_a, mini_curto) = MINI;
    let mut mini = Tela::new(mini_l, mini_a, holo::Scale::default())?;
    let mut curto = Tela::new(mini_curto, mini_a, holo::Scale::default())?;
    let mut overlay = display.camada(MINI_VA, mini_l, mini_a)?;
    let mut teclado = display.teclado(s)?;

    let mut statd = Statd::default();
    let boot = ostd::time::boot_wall().ok().flatten();
    let mut cockpit = Cockpit::default();
    let mut hud = hud::Servidor::new(s, quota)?;
    let tamanho = (largura, altura, Role::Shell);
    for passo in 1..=PASSOS_BOOT {
        cockpit.passo = passo;
        let e = ler(s, &mut statd, boot);
        let pixels = tela.desenhar_modo(&cockpit, &e)?;
        display.mostrar(s, &mut shell, tamanho, pixels)?;
        *mostrou = true;
    }
    ostd::debug::print("cockpit: boot");

    let mut proxima = 0;
    let mut estado = None;
    let mut mudou_hud = false;
    loop {
        let mut mudou = entrada(&mut teclado, &mut cockpit, &tela.mapa) || mudou_hud;
        mudou |= hud.ler_fluxos(s, &mut cockpit);
        if now_ns() >= proxima {
            let e = ler(s, &mut statd, boot);
            let saude = statd.linha.as_ref().map(Saude::ler).unwrap_or_default();
            let cabine = tela.e_cabine(&cockpit);
            mudou |= assimilar(&mut cockpit, &mut estado, e, saude, cabine);
            proxima = now_ns().saturating_add(PERIODO_NS);
        }
        // Sem o `ai-exec` (M8), o pedido fica por aqui. Os valores não vão
        // para o registro.
        if let Some(p) = cockpit.pedido.take() {
            ostd::debug::print_fmt(format_args!(
                "cockpit: formulario {} {} pronto ({} valores)",
                p.spec,
                p.formulario,
                p.valores.len()
            ));
        }
        if let Some(e) = estado.filter(|_| mudou) {
            let inicio = now_ns();
            let pixels = tela.desenhar_modo(&cockpit, &e)?;
            let desenhado = now_ns();
            display.mostrar(s, &mut shell, tamanho, pixels)?;
            let entregue = now_ns();
            cockpit.assentar(&tela.mapa);
            // O tamanho do mini-HUD muda ao recolher: a superfície é refeita.
            display.esconder(s, &mut overlay)?;
            if cockpit.modo == Modo::Foco {
                let (tela, w) = if cockpit.recolhido {
                    (&mut curto, mini_curto)
                } else {
                    (&mut mini, mini_l)
                };
                let pixels = tela.mini(&e, cockpit.recolhido)?;
                display.mostrar(s, &mut overlay, (w, mini_a, Role::Overlay), pixels)?;
            }
            let nome = cockpit.modo.nome();
            ostd::debug::print_fmt(format_args!("cockpit: {nome} {}", e.linha()));
            // Medidas do `cargo xtask bench-cockpit` (T-743).
            ostd::debug::print_fmt(format_args!(
                "cockpit: quadro {nome} {} {} {}",
                desenhado.saturating_sub(inicio) / 1000,
                entregue.saturating_sub(desenhado) / 1000,
                ostd::alloc::mapped_segments()
            ));
        }
        // Espera o próximo pedido de spec, no máximo até a volta do teclado.
        mudou_hud = hud.atender(s, &mut cockpit, now_ns().saturating_add(TECLADO_NS))?;
    }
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
    // Sem o `displayd` ou na queda dele, sai: o `svcmgr` o parte de novo.
    let mut mostrou = false;
    if s.ready().is_ok() && run(&mut s, &mut mostrou).is_none() {
        // Depois de um quadro, é o desligamento ou a queda do `displayd`.
        ostd::debug::print(if mostrou {
            "cockpit: encerrado: sem o displayd"
        } else {
            "cockpit: falhou: displayd indisponível"
        });
    }
    ostd::thread::exit()
}
