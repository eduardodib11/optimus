//! T-848 e T-849: o `ai-memory` sobre o `optfs`, em dois boots, com um
//! codificador de mentira. No primeiro, o volume
//! nasce numa `data` em branco e o `memoria-teste` grava, procura e esquece; no
//! segundo, o que foi esquecido não volta do disco.

use std::sync::atomic::Ordering;

use crate::{
    Bootfs, CONSOLE_MODE, DISK_KEEP, DISK_MODE, Options, Result, SCENARIOS, Scenario,
    boot_scenario, build_test,
};

/// O `ai-memory`, o cliente e o codificador de mentira que só este cenário
/// leva, em `ai/`.
pub const MANIFESTS: [&str; 3] = [
    "memory/manifest.toml",
    "memoria-teste/teste.toml",
    "memoria-teste/embed.toml",
];

const FALHAS: [&str; 4] = [
    "okernel: FALTA",
    "PÂNICO",
    "memoria-teste: falhou",
    "ai-memory: falhou",
];

pub fn run(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Memory,
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
        ],
        window: Some(30_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let boot = |name, markers: &'static [&'static str], forbidden: &'static [&'static str]| {
        let sc = Scenario {
            name,
            markers,
            forbidden,
            rounds: None,
            hello: false,
            key: None,
            ..SCENARIOS[0]
        };
        boot_scenario(&plain, &sc).map(drop)
    };
    let run = || -> Result {
        DISK_MODE.store(0, Ordering::SeqCst);
        CONSOLE_MODE.store(5, Ordering::SeqCst);
        boot(
            "memória: grava, procura e esquece",
            &[
                "optfs: volume criado",
                "memoria-teste: achou pelo significado",
                "memoria-teste: gravou depois da queda",
                "memoria-teste: gravou, achou e esqueceu",
                "memoria-teste: pausou a gravacao",
                "okernel: root terminou",
            ],
            &FALHAS,
        )?;
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        CONSOLE_MODE.store(3, Ordering::SeqCst);
        boot(
            "memória: o esquecido não volta depois de reiniciar",
            &[
                "optfs: volume montado",
                "memoria-teste: o índice voltou do disco",
                "memoria-teste: depois de reiniciar, o esquecido não voltou",
                "okernel: root terminou",
            ],
            // O vetor do item vem do disco: nada é codificado de novo.
            &[
                "okernel: FALTA",
                "PÂNICO",
                "memoria-teste: falhou",
                "ai-memory: falhou",
                "embed-teste: codificou o armazém",
            ],
        )
    };
    let r = run().and_then(|()| {
        // Volume novo, e o `optfs` morre com a memória aberta (T-894).
        let queda = Options {
            kill: Some("optfs 500 escrita".into()),
            ..plain.clone()
        };
        build_test(&queda)?;
        DISK_MODE.store(0, Ordering::SeqCst);
        CONSOLE_MODE.store(5, Ordering::SeqCst);
        let sc = Scenario {
            name: "memória: volta a gravar depois da queda do optfs",
            markers: &[
                "svcmgr: mata: optfs voltou",
                "memoria-teste: gravou depois da queda",
                "okernel: root terminou",
            ],
            forbidden: &FALHAS,
            rounds: None,
            hello: false,
            key: None,
            ..SCENARIOS[0]
        };
        boot_scenario(&queda, &sc).map(drop)
    });
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r
}
