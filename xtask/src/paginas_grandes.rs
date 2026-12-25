//! T-812: `mem:pages:` na imagem (ADR 0082, item 6), numa máquina de 512 MiB.

use super::*;

/// Os manifestos de teste, em `services/memcli/`: um que a reserva atende,
/// um que ela não cobre e um que depende deste.
pub(super) const MANIFESTS: [&str; 3] = ["paginas.toml", "demais.toml", "depende.toml"];

/// O `memcli` recebe a cota de páginas grandes do `svcmgr` e a usa inteira;
/// morto, volta com ela. O serviço que pede mais do que a reserva não parte,
/// com o motivo no log, e só leva junto quem depende dele.
pub(super) fn run(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Pages,
        window: Some(2_000),
        kill: Some("memcli 3000".into()),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "svcmgr: cota de páginas de 2 MiB",
        markers: &[
            "memcli: 200 MiB em páginas de 2 MiB ok",
            "svcmgr: memcli-demais: sem 1048576 MiB em páginas de 2 MiB",
            "svcmgr: memcli-demais não partiu: QuotaExceeded",
            "svcmgr: memcli-depende não partiu: sem a dependência",
            "svcmgr: mata: memcli voltou",
            "svcmgr: serviços encerrados",
            "okernel: root terminou",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "memcli: falhou",
            "svcmgr: memcli não partiu",
        ],
        rounds: None,
        hello: false,
        key: None,
        ..SCENARIOS[0]
    };
    let serial = boot_scenario(&plain, &sc)?;
    // A instância de antes da morte e a de depois.
    let used = serial.matches(sc.markers[0]).count();
    if used == 2 {
        Ok(())
    } else {
        Err(format!(
            "{}: {used} instâncias usaram a cota, não 2",
            sc.name
        ))
    }
}
