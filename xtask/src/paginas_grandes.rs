//! `mem:pages:` na imagem: a cota numa máquina de 512 MiB (T-812; ADR 0082,
//! item 6) e o perfil que cada tamanho de máquina escolhe (T-890; ADR 0097).

use super::*;

/// Os manifestos de teste, em `services/memcli/`: um que a reserva atende,
/// um que ela não cobre e um que depende deste.
pub(super) const MANIFESTS: [&str; 3] = ["paginas.toml", "demais.toml", "depende.toml"];

/// O tamanho da máquina e o perfil que a imagem de sempre escolhe nela.
const PERFIS: [(&str, &str); 3] = [
    ("512M", "svcmgr: perfil lite em páginas de 2 MiB: 290 MiB"),
    ("4G", "svcmgr: perfil medio em páginas de 2 MiB: "),
    ("8G", "svcmgr: perfil basico em páginas de 2 MiB: "),
];

/// A imagem de sempre, com os manifestos de verdade, escolhe o perfil pelo
/// tamanho da máquina e parte todos os serviços.
fn perfis(opts: &Options) -> Result {
    build_test(opts)?;
    for (mem, perfil) in PERFIS {
        let maquina = Options {
            mem: mem.into(),
            ..opts.clone()
        };
        let markers = [
            perfil,
            "svcmgr: serviços encerrados",
            "okernel: root terminou",
        ];
        let sc = Scenario {
            name: "svcmgr: perfil de páginas pela memória",
            markers: Vec::leak(markers.to_vec()),
            forbidden: &["okernel: FALTA", "PÂNICO", "sem a dependência"],
            rounds: None,
            hello: false,
            key: None,
            ..SCENARIOS[0]
        };
        boot_scenario(&maquina, &sc).map_err(|e| format!("máquina de {mem}: {e}"))?;
    }
    Ok(())
}

/// O `memcli` recebe a cota de páginas grandes do `svcmgr` e a usa inteira;
/// morto, volta com ela. O serviço que pede mais do que a reserva não parte,
/// com o motivo no log, e só leva junto quem depende dele.
pub(super) fn run(opts: &Options) -> Result {
    perfis(opts)?;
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
