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
const MARKERS_1080: [&str; 4] = [
    "displayd: modo 1920x1080",
    "cockpit: boot",
    "hudcli: spec entregue",
    REST,
];

const MACHINES: [Machine; 3] = [
    Machine {
        name: "telas: 1280x720",
        device: "virtio-gpu-pci,id=vgpu,disable-legacy=on,xres=1280,yres=720",
        smp: 2,
        mode: (1280, 720),
        markers: &MARKERS_720,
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
        markers: &MARKERS_720,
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
                "hudcli: falhou",
                "displayd: falhou",
                "virtio-gpu: falhou",
            ],
            key: None,
            // Acaba na captura, sem esperar o desligamento: nele o driver sai
            // antes do `displayd`, que pode estar no meio de um quadro.
            exit: None,
            ..VIRTIO_SCENARIO
        };
        boot_scenario(&plain, &sc)?;
    }
    let big = Options {
        smp: 2,
        ..opts.clone()
    };
    trusted_strip(&big, MACHINES[1].device, &TRUSTED_MARKERS)
}
