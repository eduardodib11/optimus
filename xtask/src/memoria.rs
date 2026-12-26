//! T-848: o `ai-memory` sobre o `optfs`, em dois boots. No primeiro, o volume
//! nasce numa `data` em branco e o `memoria-teste` grava, procura e esquece; no
//! segundo, o que foi esquecido não volta do disco.

use std::sync::atomic::Ordering;

use crate::{
    Bootfs, CONSOLE_MODE, DISK_KEEP, DISK_MODE, Options, Result, SCENARIOS, Scenario,
    boot_scenario, build_test,
};

/// O `ai-memory` e o cliente que só este cenário leva, em `ai/`.
pub const MANIFESTS: [&str; 2] = ["memory/manifest.toml", "memoria-teste/teste.toml"];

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
    let boot = |name, markers: &'static [&'static str]| {
        let sc = Scenario {
            name,
            markers,
            forbidden: &[
                "okernel: FALTA",
                "PÂNICO",
                "memoria-teste: falhou",
                "ai-memory: falhou",
            ],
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
                "memoria-teste: gravou, achou e esqueceu",
                "okernel: root terminou",
            ],
        )?;
        DISK_MODE.store(DISK_KEEP, Ordering::SeqCst);
        CONSOLE_MODE.store(3, Ordering::SeqCst);
        boot(
            "memória: o esquecido não volta depois de reiniciar",
            &[
                "optfs: volume montado",
                "memoria-teste: depois de reiniciar, o esquecido não voltou",
                "okernel: root terminou",
            ],
        )
    };
    let r = run();
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r
}
