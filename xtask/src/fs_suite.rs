//! Cenário de arquivos (T-814): o `fscli` conversa com o `optfs`.

use crate::{Bootfs, Options, Result, SCENARIOS, Scenario, boot_scenario, build_test};

/// Sem volume montado, toda chamada ao `optfs` devolve `Locked`.
pub fn run(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Files,
        window: Some(30_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "optfs: volume trancado",
        markers: &[
            "optfs: volume trancado",
            "fscli: trancado: Locked",
            "optfs: encerrado",
            "okernel: root terminou",
        ],
        forbidden: &["okernel: FALTA", "PÂNICO", "fscli: falhou"],
        rounds: None,
        hello: false,
        key: None,
        ..SCENARIOS[0]
    };
    boot_scenario(&plain, &sc).map(drop)
}
