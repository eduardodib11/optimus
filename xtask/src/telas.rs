//! As telas maiores que 640x480 (T-872; ADR 0091): o `virtio-gpu` anuncia o
//! tamanho pelo `xres` e `yres`, o `displayd` escolhe o modo pelo perfil (um
//! núcleo é o Lite) e a captura confere o Cockpit e a Faixa de Confiança
//! inteira, pixel a pixel.

use super::{
    ASKED, Bootfs, CONFIRMED, COVERED, Options, REST, Result, Scenario, VIRTIO_SCENARIO,
    boot_scenario, build_test, trusted_strip,
};

/// Uma máquina com tela maior que 640x480.
struct Machine {
    name: &'static str,
    device: &'static str,
    smp: u32,
    /// O modo que o `displayd` deve escolher e os marcadores, com a linha que
    /// o diz.
    mode: (u16, u16),
    markers: &'static [&'static str],
}

const MARKERS_720: [&str; 4] = [
    "displayd: modo 1280x720",
    "cockpit: boot",
    "hudcli: spec entregue",
    REST,
];
const MARKERS_1080: [&str; 5] = [
    "displayd: modo 1920x1080",
    "cockpit: boot",
    "hudcli: spec entregue",
    REST,
    // T-878: fora do Lite a esfera anima, e o tempo dos quadros sai aqui.
    ANIMA,
];
const MARKERS_LITE: [&str; 4] = MARKERS_720;
const MARKERS_720_ANIMADA: [&str; 5] = [
    "displayd: modo 1280x720",
    "cockpit: boot",
    "hudcli: spec entregue",
    REST,
    ANIMA,
];
const ANIMA: &str = "cockpit: anima ";

const MACHINES: [Machine; 3] = [
    Machine {
        name: "telas: 1280x720",
        device: "virtio-gpu-pci,id=vgpu,disable-legacy=on,xres=1280,yres=720",
        smp: 2,
        mode: (1280, 720),
        markers: &MARKERS_720_ANIMADA,
    },
    Machine {
        name: "telas: 1920x1080",
        device: "virtio-gpu-pci,id=vgpu,disable-legacy=on,xres=1920,yres=1080",
        smp: 2,
        mode: (1920, 1080),
        markers: &MARKERS_1080,
    },
    // Lite com tela grande: fica em 720p (ADR 0091, item 12).
    Machine {
        name: "telas: Lite com tela de 1920x1080",
        device: "virtio-gpu-pci,id=vgpu,disable-legacy=on,xres=1920,yres=1080",
        smp: 1,
        mode: (1280, 720),
        markers: &MARKERS_LITE,
    },
];

/// A Faixa com um pedido aberto sobre um app em tela cheia, no maior tamanho.
const TRUSTED_MARKERS: [&str; 5] = [
    "displayd: modo 1920x1080",
    "cobre: sem capability: Trusted negada",
    COVERED,
    ASKED,
    CONFIRMED,
];

pub(super) fn scenarios(opts: &Options) -> Result {
    for m in &MACHINES {
        run(opts, m)?;
    }
    let big = Options {
        smp: 2,
        ..opts.clone()
    };
    trusted_strip(&big, MACHINES[1].device, &TRUSTED_MARKERS)
}

/// Roda o Cockpit na máquina `m` e devolve a serial.
fn run(opts: &Options, m: &Machine) -> Result<String> {
    let plain = Options {
        devices: vec![m.device],
        bootfs: Bootfs::Cockpit,
        tela: m.mode,
        smp: m.smp,
        window: Some(90_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: m.name,
        markers: m.markers,
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "cockpit: falhou",
            // O clique na sugestão da IA só preenche o campo (T-877).
            "cockpit: pedido",
            "cockpit: assistente fora",
            "hudcli: falhou",
            "displayd: falhou",
            "virtio-gpu: falhou",
        ],
        key: None,
        // Acaba na captura: o desligamento é conferido no `cockpit: modos`.
        exit: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc)
}

/// Uma máquina medida: o modo, o número de CPUs e a serial.
pub(super) type Measured = ((u16, u16), u32, String);

/// O que o `bench-cockpit` mede nas telas maiores.
pub(super) fn measure(opts: &Options) -> Result<Vec<Measured>> {
    MACHINES
        .iter()
        .map(|m| Ok((m.mode, m.smp, run(opts, m)?)))
        .collect()
}
