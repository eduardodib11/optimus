//! O boot por slot do lado do kernel (T-555; ADR 0057, itens 9 a 12), na
//! imagem de desenvolvimento, com o slot simulado pela linha de comando. O
//! QEMU roda com `-no-reboot`: um reinício da máquina o encerra com 0, e o
//! `isa-debug-exit` do kernel, que aqui seria erro, com 33 ou 35.

use super::*;

/// Fim por reinício da máquina.
const REBOOTED: Option<i32> = Some(0);
/// O que não pode aparecer num boot por slot saudável.
const FORBIDDEN: &[&str] = &[
    "okernel: FALTA",
    "PÂNICO",
    "okernel: desligando",
    "okernel: root não terminou",
    "svcmgr: boot não confirmado",
];

/// Um boot e a entrada `svcmgr.boot` do bootfs.
type Case = (Scenario, Option<&'static str>);

const fn scenario(
    name: &'static str,
    cmdline: &'static str,
    markers: &'static [&'static str],
    timeout: Duration,
) -> Scenario {
    Scenario {
        name,
        cmdline,
        markers,
        forbidden: FORBIDDEN,
        exit: REBOOTED,
        rounds: None,
        hello: false,
        timeout,
        ..SCENARIOS[0]
    }
}

/// Os fins de um boot por slot.
const CASES: &[Case] = &[
    // Ninguém confirma: o prazo passa dos 6 s em que o `svcmgr` de hoje
    // desligaria, e a máquina reinicia com tudo no ar.
    (
        scenario(
            "slot: boot de prova sem confirmação",
            "optboot.slot=a optboot.boot=7 optboot.prova=1 prova=40",
            &[
                "okernel: boot 7 por sys-a, optboot 1",
                "okernel: boot de prova: 40 s para a confirmação",
                "serviços em Running",
                "okernel: boot de prova sem confirmação no prazo; reiniciando",
            ],
            Duration::from_mins(2),
        ),
        None,
    ),
    // Confirmado, passa do prazo e só reinicia a pedido, com tudo encerrado.
    (
        scenario(
            "slot: boot confirmado e reinício pedido",
            "optboot.slot=b optboot.boot=8 optboot.prova=1 prova=40",
            &[
                "okernel: boot 8 por sys-b, optboot 1",
                "okernel: boot confirmado",
                "svcmgr: serviços encerrados",
                "okernel: reinício pedido pelo sistema",
            ],
            Duration::from_mins(3),
        ),
        Some("1000 45000 reinicia"),
    ),
    // O `svcmgr` e o `root` terminam sem pedir nada: a máquina não para.
    (
        scenario(
            "slot: o sistema termina sozinho",
            "optboot.slot=a optboot.boot=9",
            &[
                "okernel: boot 9 por sys-a, optboot 1",
                "root: o svcmgr terminou",
                "okernel: root terminou",
                "okernel: o sistema terminou sozinho; reiniciando",
            ],
            Duration::from_mins(2),
        ),
        Some("0 1000"),
    ),
    // Uma falta no kernel, que na imagem de desenvolvimento congela a CPU.
    (
        Scenario {
            forbidden: &["PÂNICO", "okernel: CPU congelada", "okernel: desligando"],
            ..scenario(
                "slot: falta no kernel",
                "optboot.slot=a optboot.boot=10 test=fault",
                &["okernel: FALTA #UD", "okernel: reiniciando em 5 s"],
                Duration::from_mins(1),
            )
        },
        None,
    ),
];

/// Confirmado, o boot passa dos 1150 s do `root` e dos 1200 s do kernel. São
/// 21 minutos: fica fora do `test all` (`cargo xtask test slot-longo`).
const LONG: Case = (
    scenario(
        "slot: além dos limites da imagem de desenvolvimento",
        "optboot.slot=a optboot.boot=10 optboot.prova=1 prova=60",
        &[
            "okernel: boot confirmado",
            "svcmgr: serviços encerrados",
            "okernel: reinício pedido pelo sistema",
        ],
        Duration::from_mins(25),
    ),
    Some("1000 1260000 reinicia"),
);

fn run_cases(opts: &Options, cases: &[Case]) -> Result {
    build_test(opts)?;
    for (sc, script) in cases {
        let opts = Options {
            slot_script: *script,
            ..opts.clone()
        };
        let serial = boot_scenario(&opts, sc)?;
        let without = !sc.cmdline.contains("optboot.prova=1");
        if without == serial.contains("okernel: boot de prova:") {
            return Err(format!("{}: prazo de prova no boot errado", sc.name));
        }
    }
    Ok(())
}

pub(super) fn run(opts: &Options) -> Result {
    run_cases(opts, CASES)
}

pub(super) fn long(opts: &Options) -> Result {
    run_cases(opts, &[LONG])
}
