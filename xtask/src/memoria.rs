//! T-848 e T-849: o `ai-memory` sobre o `optfs`, em dois boots, com um
//! codificador de mentira. No primeiro, o volume
//! nasce numa `data` em branco e o `memoria-teste` grava, procura e esquece; no
//! segundo, o que foi esquecido não volta do disco.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;

use displayd::faixa::Kind;

use crate::{
    Bootfs, CONSOLE_MODE, DISK_KEEP, DISK_MODE, KEY_READY, Options, Result, SCENARIOS, Scenario,
    VGPU, boot_scenario, build_test, monitor_command, senha_faixa,
};

/// A janela de 90 s e a partida sob emulação.
const TIMEOUT: Duration = Duration::from_mins(5);
/// Linha do cliente a cada pergunta aberta na Faixa.
const ASKED: &str = "memoria-teste: pergunta aberta";
/// O que a Faixa mostra, na ordem, num volume novo: gravar no perfil e esquecer
/// esperam o sim (ADR 0103). A última se repete se a gravação depois da queda do
/// `optfs` for tentada outra vez.
const PROMPTS: [&str; 4] = [
    "Lembrar: \"prefiro o perfil-zqx\". Origem: IA, sistema, você. Risco R3.",
    "Esquecer de vez o item 1 da memória. Origem: sistema, você. Risco R3.",
    "Lembrar: \"locação do armazém industrial\". Origem: IA, sistema, você. Risco R3.",
    "Lembrar: \"prefiro o relatorio omega\". Origem: IA, sistema, você. Risco R3.",
];

/// Quantas perguntas do boot já foram respondidas.
#[derive(Default)]
pub(super) struct Walk {
    answered: usize,
}

impl Walk {
    /// Se há uma pergunta nova, confere o texto na captura e responde que sim.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        let text = String::from_utf8_lossy(raw);
        let open = text.matches(ASKED).count() > self.answered;
        if shot.is_some() || !open || !text.contains(KEY_READY) {
            return;
        }
        let summary = PROMPTS[self.answered.min(PROMPTS.len() - 1)];
        if let Err(e) = senha_faixa::check_frame(monitor, "policyd", Kind::Confirm, summary) {
            *shot = Some(Err(e));
            return;
        }
        self.answered += 1;
        println!("xtask: memória: pergunta {} conferida", self.answered);
        // A faixa só aceita teclas 700 ms depois de o pedido sair.
        thread::sleep(Duration::from_millis(1_500));
        monitor_command(monitor, "sendkey ret");
    }
}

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
            // A Faixa de Confiança precisa de tela.
            VGPU,
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
        ],
        // Cada pergunta na Faixa leva uns segundos sob emulação.
        window: Some(90_000),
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
            timeout: TIMEOUT,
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
            timeout: TIMEOUT,
            ..SCENARIOS[0]
        };
        boot_scenario(&queda, &sc).map(drop)
    });
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r
}
