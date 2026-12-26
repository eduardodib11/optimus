//! `cargo xtask bench-cockpit` (T-743): o custo de um quadro de cada modo do
//! Cockpit e a memória do `displayd` e do `cockpit`.
//!
//! O gate vale sobre contagens determinísticas, feitas no host com o mesmo
//! código de desenho e de composição da imagem: piora de mais de [`GATE_PCT`] %
//! em relação a `docs/bench/cockpit.md`, ou mais de [`TETO`] bytes de cota
//! (ADR 0041, item 7), derruba o comando e o teste deste módulo. Os tempos e o
//! heap vêm do cenário dos modos no QEMU e só informam. Para aceitar uma base
//! nova, apague o relatório e rode o comando.

use std::fmt::Write as _;
use std::fs;
use std::sync::atomic::Ordering;

use cockpit::estado::{Estado, Rede};
use cockpit::modo::{Cockpit, Modo};
use cockpit::modos::MINI;
use cockpit::repouso::Tela;
use displayd::compositor::{Compositor, Role, Spec};
use displayd::faixa::Strip;

use super::bench::{GATE_PCT, Meta, meta, metrics_comment, parse_metrics};
use super::{HUD_SPEC, Options, Result, cockpit_rest, kvm_usable, root};

/// Teto das cotas do compositor mais o Cockpit: o orçamento de 1920x1080
/// (ADR 0091, item 12), porque as cotas dos manifestos são as da maior tela.
/// Os 24 MiB do Lite valem até 1280x720 e sobre o uso, que o kernel não
/// publica por processo.
const TETO: u64 = 48 << 20;
const RELATORIO: &str = "docs/bench/cockpit.md";
const COCKPIT: &str = include_str!("../../services/cockpit/manifest.toml");
const DISPLAYD: &str = include_str!("../../services/displayd/manifest.toml");
/// A tela e a área dos clientes (abaixo da Faixa).
const LARGURA: u16 = 640;
const ALTURA: u16 = 480;
const CLIENTES: u16 = ALTURA - 28;
const MODOS: [Modo; 7] = [
    Modo::Boot,
    Modo::Repouso,
    Modo::Conversa,
    Modo::Tarefa,
    Modo::Foco,
    Modo::Alerta,
    Modo::Resgate,
];
/// O retrato fixo de todo quadro medido.
const ESTADO: Estado = Estado {
    cpus: 4,
    cpu: 37,
    ram: 37,
    rede: Rede::Segura,
    dma_isolado: true,
    minuto: Some(754),
};

/// O vídeo do host: soma os pixels apresentados.
struct Video(u64);

impl gpu_hal::Device for &mut Video {
    fn mode_count(&mut self) -> std::result::Result<u16, gpu_hal::Error> {
        Ok(1)
    }
    fn mode(&mut self, _: u16) -> std::result::Result<gpu_hal::Mode, gpu_hal::Error> {
        Err(gpu_hal::Error::BadMode)
    }
    fn set_mode(&mut self, _: u16) -> std::result::Result<(), gpu_hal::Error> {
        Err(gpu_hal::Error::BadMode)
    }
    fn present(&mut self, r: gpu_hal::Rect) -> std::result::Result<(), gpu_hal::Error> {
        self.0 += u64::from(r.w) * u64::from(r.h);
        Ok(())
    }
    fn poll_event(&mut self) -> Option<gpu_hal::Event> {
        None
    }
}

/// Compõe o dano pendente e devolve os pixels apresentados.
fn compor(comp: &mut Compositor<Vec<u8>>, strip: &mut Strip, quadro: &mut [u8]) -> Result<u64> {
    let (w, h) = (u32::from(LARGURA), u32::from(ALTURA));
    let buffer = gpu_hal::Buffer::new(quadro, w, h, w * 4).map_err(|e| format!("{e:?}"))?;
    let mut video = Video(0);
    comp.compose(&mut gpu_hal::Queue::new(&mut video, buffer), strip)
        .map_err(|e| format!("compondo: {e:?}"))?;
    Ok(video.0)
}

/// Uma superfície do `cockpit` com `pixels`, já apresentada.
fn superficie(
    comp: &mut Compositor<Vec<u8>>,
    role: Role,
    (w, h): (u16, u16),
    pixels: &[u32],
) -> Result {
    let spec = Spec {
        role,
        width: u32::from(w),
        height: u32::from(h),
        stride: u32::from(w) * 4,
    };
    let slot = comp.reserve(1, &spec).map_err(|e| format!("{e:?}"))?;
    let bytes = pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    let id = comp.insert(slot, 1, spec, bytes);
    comp.present(1, id, &[]).map_err(|e| format!("{e:?}"))
}

/// Pixels misturados pelo `forge` durante `desenho`.
fn misturados<T>(desenho: impl FnOnce() -> T) -> (T, u64) {
    let antes = forge::MISTURADOS.load(Ordering::Relaxed);
    let v = desenho();
    (v, forge::MISTURADOS.load(Ordering::Relaxed) - antes)
}

/// Pixels misturados no desenho e apresentados na composição de um quadro.
fn quadro(modo: Modo) -> Result<(u64, u64)> {
    let mut c = Cockpit::default();
    c.modo = modo;
    c.passo = 2;
    c.digitado = "medindo o quadro".into();
    c.conversa.falas = vec![
        cockpit::conversa::Fala {
            quem: cockpit::conversa::Quem::Voce,
            texto: "ola".into(),
        };
        3
    ];
    if modo == Modo::Tarefa {
        c.mostrar(ohud::validate(HUD_SPEC).map_err(|e| format!("{e:?}"))?);
    }
    let nova = |w, h| Tela::new(w, h, holo::Scale::default()).ok_or("sem tela no host");
    let mut tela = nova(LARGURA, CLIENTES)?;
    let mut mini = nova(MINI.0, MINI.1)?;
    let mut comp = Compositor::new(u32::from(LARGURA), u32::from(ALTURA));
    let mut strip = Strip::new(u32::from(LARGURA), u32::from(ALTURA));
    let mut video = vec![0; usize::from(LARGURA) * usize::from(ALTURA) * 4];
    compor(&mut comp, &mut strip, &mut video)?;
    let (pixels, mut n) = misturados(|| tela.desenhar_modo(&c, &ESTADO));
    let pixels = pixels.ok_or("o cockpit não desenhou")?;
    superficie(&mut comp, Role::Shell, (LARGURA, CLIENTES), pixels)?;
    if modo == Modo::Foco {
        let (pixels, m) = misturados(|| mini.mini(&ESTADO, false));
        let pixels = pixels.ok_or("o cockpit não desenhou o mini-HUD")?;
        superficie(&mut comp, Role::Overlay, (MINI.0, MINI.1), pixels)?;
        n += m;
    }
    Ok((n, compor(&mut comp, &mut strip, &mut video)?))
}

/// A cota de um manifesto, em bytes.
fn cota(manifesto: &str) -> Result<u64> {
    let mib = manifesto
        .split_once("\"mem:quota:")
        .and_then(|(_, r)| r.split_once("MiB"))
        .and_then(|(n, _)| n.parse::<u64>().ok());
    Ok(mib.ok_or("manifesto sem mem:quota em MiB")? << 20)
}

/// Bytes das superfícies do `cockpit` e dos quadros de trás delas: cada uma
/// existe duas vezes (o desenho no heap e o `MemoryObject` entregue), mais a
/// parte fixa do núcleo, guardada no heap (ADR 0091).
fn superficies() -> u64 {
    let area = |w: u16, h: u16| u64::from(w) * u64::from(h) * 4;
    let (longo, alto, curto) = MINI;
    2 * (area(LARGURA, CLIENTES) + area(longo, alto)) + area(curto, alto) + area(LARGURA, CLIENTES)
}

fn metricas() -> Result<Vec<(String, u64)>> {
    let mut m = vec![
        ("cota_bytes".to_string(), cota(COCKPIT)? + cota(DISPLAYD)?),
        ("superficies_bytes".to_string(), superficies()),
    ];
    for modo in MODOS {
        let (desenho, composicao) = quadro(modo)?;
        m.push((format!("{}_misturados", modo.nome()), desenho));
        m.push((format!("{}_apresentados", modo.nome()), composicao));
    }
    Ok(m)
}

/// O que passou do gate em relação à base (métrica ausente nela não conta).
fn pioras(base: &[(String, u64)], agora: &[(String, u64)]) -> Vec<String> {
    let mut v: Vec<String> = agora
        .iter()
        .filter_map(|(k, n)| {
            let (_, o) = base.iter().find(|(b, _)| b == k)?;
            (n * 100 > o * (100 + GATE_PCT)).then(|| format!("{k}: {o} -> {n}"))
        })
        .collect();
    let total = agora.iter().find(|(k, _)| k == "cota_bytes");
    if let Some((_, n)) = total.filter(|(_, n)| *n > TETO) {
        v.push(format!("cota de {n} bytes acima do teto de {TETO}"));
    }
    v
}

/// Do registro do QEMU: os tempos de cada `cockpit: quadro` e o maior número
/// de segmentos de heap de cada serviço.
fn medidas_do_qemu(serial: &str, kvm: bool, release: bool) -> String {
    let (acelerador, aviso) = if kvm {
        ("KVM", "")
    } else {
        ("TCG", " Não valem para a meta de 30 quadros por segundo.")
    };
    let perfil = if release { "release" } else { "depuração" };
    let mut md = format!(
        "\n## Tempos no QEMU (informativo)\n\n\
         Do cenário `cockpit: modos` ({acelerador}, build de teste em {perfil}).{aviso} \
         A entrega vai do `present` ao aviso de próximo quadro.\n\n\
         | Modo | Desenho | Entrega |\n|---|---:|---:|\n"
    );
    let (mut heap_cockpit, mut heap_displayd) = (0, 0);
    for l in serial.lines() {
        if let Some((_, r)) = l.split_once("cockpit: quadro ") {
            let f: Vec<&str> = r.split_whitespace().collect();
            if let [modo, desenho, entrega, heap] = f[..] {
                let _ = writeln!(md, "| {modo} | {desenho} µs | {entrega} µs |");
                heap_cockpit = heap_cockpit.max(heap.parse::<u64>().unwrap_or(0));
            }
        } else if let Some((_, r)) = l.split_once("displayd: heap ") {
            heap_displayd = heap_displayd.max(r.trim().parse::<u64>().unwrap_or(0));
        }
    }
    let _ = writeln!(
        md,
        "\nHeap mapeado (segmentos de 2 MiB): `cockpit` {} MiB, `displayd` {} MiB.",
        heap_cockpit * 2,
        heap_displayd * 2
    );
    md
}

fn relatorio(m: &[(String, u64)], meta: &Meta, qemu: &str) -> String {
    let mut md = format!(
        "# Benchmarks do Cockpit ({})\n\n\
         - Commit: `{}`\n\
         - Comando: `cargo xtask bench-cockpit`\n\
         - CPU do host: {}\n\
         - {}\n\n\
         Contagens determinísticas de um quadro de {LARGURA}x{ALTURA} no tema e \
         escala padrão. Gate: mais de {GATE_PCT}% de piora em qualquer linha, ou \
         cota acima de {} MiB, falha.\n\n\
         | Métrica | Valor |\n|---|---:|\n",
        meta.date,
        meta.commit,
        meta.host_cpu,
        meta.qemu,
        TETO >> 20,
    );
    for (k, v) in m {
        let _ = writeln!(md, "| `{k}` | {v} |");
    }
    md.push_str(
        "\n`misturados` é o trabalho do `forge` (cobertura misturada, sem contar \
         a limpeza do fundo); `apresentados`, a área que o `displayd` manda ao \
         vídeo. `cota_bytes` é a soma das cotas dos dois manifestos, o teto que \
         o kernel impõe aos dois processos (o quadro do driver de vídeo é dele).\n",
    );
    md.push_str(qemu);
    md.push_str(&metrics_comment(m));
    md
}

/// Mede, confere o gate e grava o relatório.
pub fn bench_cockpit(opts: &Options) -> Result {
    let m = metricas()?;
    let arquivo = root().join(RELATORIO);
    if let Ok(base) = fs::read_to_string(&arquivo) {
        let v = pioras(&parse_metrics(&base), &m);
        if !v.is_empty() {
            return Err(format!("regressão do Cockpit: {}", v.join(", ")));
        }
    }
    let serial = cockpit_rest(opts)?;
    let md = relatorio(
        &m,
        &meta(),
        &medidas_do_qemu(&serial, kvm_usable(), opts.release),
    );
    fs::write(&arquivo, &md).map_err(|e| format!("gravando {RELATORIO}: {e}"))?;
    println!("{md}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contagens_dentro_do_gate_da_base() {
        let base = fs::read_to_string(root().join(RELATORIO)).unwrap();
        let base = parse_metrics(&base);
        let agora = metricas().unwrap();
        assert_eq!(base.len(), agora.len(), "base desatualizada");
        assert_eq!(pioras(&base, &agora), Vec::<String>::new());
    }

    #[test]
    fn gate_de_cinco_por_cento_e_teto() {
        let m = |k: &str, v| vec![(k.to_string(), v)];
        assert!(pioras(&m("a", 100), &m("a", 105)).is_empty());
        assert_eq!(pioras(&m("a", 100), &m("a", 106)).len(), 1);
        assert_eq!(pioras(&[], &m("cota_bytes", TETO + 1)).len(), 1);
    }

    #[test]
    fn linhas_do_qemu() {
        let md = medidas_do_qemu(
            "cockpit: quadro alerta 12 34 2\ndisplayd: heap 2\n",
            true,
            true,
        );
        assert!(md.contains("| alerta | 12 µs | 34 µs |"));
        assert!(md.contains("`cockpit` 4 MiB, `displayd` 4 MiB"));
    }
}
