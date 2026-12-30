//! `cockpit` (T-718, T-719): lê o teclado e, a cada segundo, o estado local;
//! quando algo muda, desenha o modo na camada `shell` do `displayd` (e o
//! mini-HUD do Foco na `overlay`). Entre um e outro, anima o que se mexe
//! (T-878), refazendo só essa área.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

mod disco;
// O mesmo cliente do `optfs` que o `fscli` usa.
#[path = "../../fscli/src/fs_cliente.rs"]
mod fs_cliente;
mod hud;
mod hud_servidor;
mod ia;
// Stubs do `oidlc` que já existem no cliente do contrato.
#[path = "../../surfcli/src/surface_cliente.rs"]
mod surface_cliente;

use cockpit::estado::{Estado, Rede};
use cockpit::fabrica::Saude;
use cockpit::modo::{Cockpit, Modo, PASSOS_BOOT};
use cockpit::modos::MINI;
use cockpit::movimento;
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
/// De quantos em quantos quadros de animação os tempos vão para o registro. O
/// primeiro relato vem antes, para caber na janela dos testes sem aceleração.
const ANIMA_PRIMEIRO: u32 = 10;
const ANIMA_RELATO: u32 = 50;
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

/// `present` de `dano` na superfície, ou dela inteira.
fn present(
    display: &SurfaceCliente,
    s: &mut Session,
    id: u32,
    dano: Option<forge::Rect>,
) -> Option<()> {
    let mut r = [0u64; 16];
    if let Some(d) = dano {
        let v = |v: i32| u64::try_from(v).unwrap_or(0) & 0xffff;
        r[0] = v(d.x0) | v(d.y0) << 16 | v(d.x1 - d.x0) << 32 | v(d.y1 - d.y0) << 48;
    }
    display
        .present(
            &mut s.buffer,
            id,
            u8::from(dano.is_some()),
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
        present(&self.cliente, s, id, None)?;
        quadro(self.notify).then_some(())
    }

    /// Como [`Display::mostrar`], mas só com a área `dano` de um quadro que
    /// já está na camada.
    fn atualizar(
        &self,
        s: &mut Session,
        camada: &mut Camada,
        largura: u16,
        dano: forge::Rect,
        pixels: &[u32],
    ) -> Option<()> {
        let id = camada.id?;
        let stride = passo(largura) as usize;
        let destino = camada.map.bytes_mut()?;
        let (x0, x1) = (
            usize::try_from(dano.x0).ok()?,
            usize::try_from(dano.x1).ok()?,
        );
        for y in usize::try_from(dano.y0).ok()?..usize::try_from(dano.y1).ok()? {
            let linha = &pixels[y * usize::from(largura) + x0..y * usize::from(largura) + x1];
            for (d, p) in destino[y * stride + x0 * 4..]
                .chunks_exact_mut(4)
                .zip(linha)
            {
                d.copy_from_slice(&p.to_le_bytes());
            }
        }
        present(&self.cliente, s, id, Some(dano))?;
        quadro(self.notify).then_some(())
    }

    /// Se há pedido aberto na Faixa. Na dúvida, há: o movimento para.
    fn pedido_aberto(&self, s: &mut Session) -> bool {
        !matches!(self.cliente.capturing(&mut s.buffer), Ok(Ok(false)))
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
/// `true` se a tela pode ter mudado; `ultima` guarda quando houve entrada.
fn entrada(ring: &mut Consumer, cockpit: &mut Cockpit, mapa: &Mapa, ultima: &mut u64) -> bool {
    let mut mudou = false;
    let mut rec = [0u8; 8];
    while let Ok(Some((kind, n))) = ring.pop(&mut rec) {
        *ultima = now_ns();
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

/// Os quadros de animação: quando sai o próximo e o que eles têm custado.
#[derive(Default)]
struct Animacao {
    proximo: u64,
    anterior: u64,
    adiado: bool,
    relatou: bool,
    quadros: u32,
    desenhos: u64,
    menor_entrega: Option<u64>,
    pior: u64,
    pior_desenho: u64,
}

impl Animacao {
    /// Depois de um quadro inteiro, desenhado a partir de `inicio` e entregue
    /// em `agora`, a animação espera um período do `displayd`: apresentada
    /// logo em seguida, ela ficaria parada até a vez seguinte, segurando o
    /// laço, e passaria do orçamento de 33,3 ms (T-893). Só se o quadro foi
    /// rápido e uma vez entre dois de animação: com quadros inteiros lentos
    /// ou seguidos, adiar deixaria a animação rara ou sem sair nunca.
    fn adiar(&mut self, inicio: u64, agora: u64) {
        if !self.adiado && agora.saturating_sub(inicio) < movimento::LENTO_NS {
            self.proximo = self.proximo.max(agora.saturating_add(movimento::RAPIDO_NS));
            self.adiado = true;
        }
    }

    /// Se for a hora, anima e apresenta a área que se mexe. A máquina de um
    /// núcleo só é o Lite.
    fn passo(
        &mut self,
        s: &mut Session,
        cockpit: &mut Cockpit,
        tela: &mut Tela,
        (display, shell): (&Display, &mut Camada),
        (estado, ultima): (Option<Estado>, u64),
    ) -> Option<()> {
        let lite = estado.is_some_and(|e| e.cpus <= 1);
        let agora = now_ns();
        if agora < self.proximo {
            return Some(());
        }
        self.adiado = false;
        let ocioso = agora.saturating_sub(ultima);
        // O pedido só é perguntado se, sem ele, algo se mexeria.
        cockpit.movimento.pedido_aberto = false;
        let periodo = |c: &Cockpit| c.movimento.periodo(tela.tem_movel(), lite, ocioso);
        if periodo(cockpit).is_some() {
            cockpit.movimento.pedido_aberto = display.pedido_aberto(s);
        }
        let Some(periodo) = periodo(cockpit) else {
            self.anterior = 0;
            self.proximo = agora.saturating_add(movimento::LENTO_NS);
            return Some(());
        };
        self.proximo = agora.saturating_add(periodo);
        if self.anterior != 0 {
            cockpit.movimento.andar(agora.saturating_sub(self.anterior));
        }
        self.anterior = agora;
        let largura = tela.largura_px();
        let inicio = now_ns();
        let Some((area, pixels)) = tela.animar(cockpit.movimento) else {
            // A tarefa começou ou acabou: o próximo quadro inteiro resolve.
            return Some(());
        };
        let desenhado = now_ns();
        display.atualizar(s, shell, largura, area, pixels)?;
        let entregue = now_ns();
        let entrega = entregue.saturating_sub(desenhado);
        self.desenhos += desenhado.saturating_sub(inicio);
        self.menor_entrega = Some(self.menor_entrega.map_or(entrega, |m| m.min(entrega)));
        self.pior = self.pior.max(entregue.saturating_sub(inicio));
        self.pior_desenho = self.pior_desenho.max(desenhado.saturating_sub(inicio));
        self.quadros += 1;
        let alvo = if self.relatou {
            ANIMA_RELATO
        } else {
            ANIMA_PRIMEIRO
        };
        if self.quadros == alvo {
            // Para o `bench-cockpit`: o desenho médio e a menor entrega dizem
            // o que o processador gasta; o pior quadro, com a espera do ritmo
            // do `displayd`, o quanto ele demora. O pior desenho é o que o
            // orçamento de 33,3 ms cobra, sem essa espera (T-893).
            ostd::debug::print_fmt(format_args!(
                "cockpit: anima {} {} {} {}",
                self.desenhos / u64::from(alvo) / 1000,
                self.menor_entrega.unwrap_or(0) / 1000,
                self.pior / 1000,
                self.pior_desenho / 1000
            ));
            (self.quadros, self.desenhos, self.menor_entrega) = (0, 0, None);
            (self.pior, self.pior_desenho) = (0, 0);
            self.relatou = true;
        }
        Some(())
    }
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
    let mut assistente = ia::Assistente::novo(quota);
    let mut disco = disco::Disco::new(s, quota);
    let tamanho = (largura, altura, Role::Shell);
    for passo in 1..=PASSOS_BOOT {
        cockpit.passo = passo;
        let e = ler(s, &mut statd, boot);
        let pixels = tela.desenhar_modo(&cockpit, &e)?;
        display.mostrar(s, &mut shell, tamanho, pixels)?;
        *mostrou = true;
    }
    // A parte fixa do núcleo, a tela inteira em gradientes, é desenhada aqui
    // para a primeira troca de modo não a pagar (T-878).
    let e = ler(s, &mut statd, boot);
    tela.preparar(&cockpit, &e)?;
    ostd::debug::print("cockpit: boot");

    let mut proxima = 0;
    let mut estado = None;
    let mut mudou_hud = false;
    let mut ultima = now_ns();
    let mut animacao = Animacao::default();
    loop {
        let mut mudou = entrada(&mut teclado, &mut cockpit, &tela.mapa, &mut ultima) || mudou_hud;
        let cabine = tela.e_cabine(&cockpit);
        mudou |= hud.ler_fluxos(s, &mut cockpit, cabine);
        mudou |= assistente.ler(&mut cockpit.conversa);
        if now_ns() >= proxima {
            let e = ler(s, &mut statd, boot);
            let saude = statd.linha.as_ref().map(Saude::ler).unwrap_or_default();
            let cabine = tela.e_cabine(&cockpit);
            mudou |= assimilar(&mut cockpit, &mut estado, e, saude, cabine);
            proxima = now_ns().saturating_add(PERIODO_NS);
        }
        mudou |= assistente.atender(s, &mut cockpit);
        mudou |= disco.passo(s, &mut cockpit, &mut hud);
        mudou |= cockpit.atualizar_atividade();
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
            animacao.adiar(inicio, now_ns());
            let nome = cockpit.modo.nome();
            ostd::debug::print_fmt(format_args!("cockpit: {nome} {}", e.linha()));
            // Medidas do `cargo xtask bench-cockpit` (T-743).
            ostd::debug::print_fmt(format_args!(
                "cockpit: quadro {nome} {} {} {}",
                desenhado.saturating_sub(inicio) / 1000,
                entregue.saturating_sub(desenhado) / 1000,
                ostd::alloc::mapped_segments()
            ));
            // RAM em repouso do `cargo xtask bench-metas` (T-903).
            if let Ok(m) = ostd::mem::stats() {
                ostd::debug::print_fmt(format_args!("cockpit: ram {} {}", m.total, m.free));
            }
        }
        let superficie = (&display, &mut shell);
        animacao.passo(s, &mut cockpit, &mut tela, superficie, (estado, ultima))?;
        // Espera o próximo pedido de spec, no máximo até a volta do teclado ou
        // o próximo quadro de animação.
        let volta = now_ns().saturating_add(TECLADO_NS).min(animacao.proximo);
        mudou_hud = hud.atender(s, &mut cockpit, volta.max(now_ns() + 1))?;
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
