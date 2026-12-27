//! Testes do plano de partida.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::*;

fn oman(name: &str, needs: &[&str], provides: &[&str]) -> Vec<u8> {
    let quote = |v: &[&str]| {
        v.iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<String>>()
            .join(",")
    };
    let mut all: Vec<&str> = needs.to_vec();
    all.push("mem:quota:4MiB");
    let src = format!(
        "[service]\nname = \"{name}\"\nbinary = \"{name}\"\npriority = 130\nrestart = \"never\"\n\
         [capabilities]\nneeds = [{}]\nprovides = [{}]\n[limits]\nmax_threads = 2\n",
        quote(&all),
        quote(provides)
    );
    let m = mkmanifest::parse(&src).expect("manifesto de teste");
    mkmanifest::encode(&m, b"elf").expect("codifica")
}

fn fs(items: &[(&'static str, Vec<u8>)]) -> Vec<(&'static str, Vec<u8>)> {
    items.to_vec()
}

fn run(files: &[(&'static str, Vec<u8>)]) -> Result<Plan, PlanError> {
    let v: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (*n, d.as_slice())).collect();
    build(&v)
}

#[test]
fn ordem_por_dependencias() {
    let files = fs(&[
        ("hello", b"elf".to_vec()),
        ("logd", b"elf".to_vec()),
        ("timed", b"elf".to_vec()),
        (
            "manifest/hello.oman",
            oman("hello", &["svc:optimus.log.Log@1"], &[]),
        ),
        (
            "manifest/logd.oman",
            oman(
                "logd",
                &["svc:optimus.time.Clock@1"],
                &["optimus.log.Log@1.0"],
            ),
        ),
        (
            "manifest/timed.oman",
            oman("timed", &[], &["optimus.time.Clock@1.0"]),
        ),
        ("leiame", b"x".to_vec()),
    ]);
    let p = run(&files).expect("plano");
    // Ids na ordem dos nomes: hello 0, logd 1, timed 2.
    assert_eq!(p.levels, [vec![2], vec![1], vec![0]]);
    assert_eq!(p.broker.manifest(1).map(|m| m.name.as_str()), Some("logd"));
}

#[test]
fn recusas() {
    let sem_binario = fs(&[("manifest/a.oman", oman("a", &[], &[]))]);
    assert_eq!(
        run(&sem_binario).err(),
        Some(PlanError::MissingBinary("a".into()))
    );
    let ruim = fs(&[("manifest/a.oman", b"lixo".to_vec())]);
    assert_eq!(
        run(&ruim).err(),
        Some(PlanError::BadManifest("manifest/a.oman".into()))
    );
    let sem_provedor = fs(&[
        ("a", b"elf".to_vec()),
        ("manifest/a.oman", oman("a", &["svc:x.Y@1"], &[])),
    ]);
    assert!(matches!(
        run(&sem_provedor).err(),
        Some(PlanError::Graph(_))
    ));
    let vazio = build(&[]).expect("sem manifestos");
    assert!(vazio.levels.is_empty());
}

#[test]
fn drivers_ficam_fora_dos_niveis() {
    let files = fs(&[
        ("devmgr", b"elf".to_vec()),
        ("drv", b"elf".to_vec()),
        (
            "manifest/devmgr.oman",
            oman("devmgr", &[], &["optimus.dev.DeviceBus@1.0"]),
        ),
        (
            "manifest/drv.oman",
            oman("drv", &["dev:pci:1234:11e8"], &[]),
        ),
    ]);
    let p = run(&files).expect("plano");
    assert_eq!(p.levels, [vec![0]]);
    assert_eq!(p.drivers, [1]);
    assert!(p.broker.is_device_manager(0));
    assert!(!p.broker.is_device_manager(1));
    assert!(!p.broker.is_device_manager(9));
}

#[test]
fn quem_usa_driver_para_antes_dele() {
    let files = fs(&[
        ("cockpit", b"elf".to_vec()),
        ("displayd", b"elf".to_vec()),
        ("inputd", b"elf".to_vec()),
        ("logd", b"elf".to_vec()),
        ("virtio-gpu", b"elf".to_vec()),
        ("virtio-input", b"elf".to_vec()),
        (
            "manifest/cockpit.oman",
            oman("cockpit", &["svc:optimus.display.Surface@1"], &[]),
        ),
        (
            "manifest/displayd.oman",
            oman(
                "displayd",
                // Opcionais: não ordenam a partida, mas ordenam a parada.
                &[
                    "svc:optimus.display.DisplayDevice@1?",
                    "svc:optimus.input.Sink@1?",
                ],
                &["optimus.display.Surface@1.0"],
            ),
        ),
        (
            "manifest/inputd.oman",
            oman("inputd", &[], &["optimus.input.Sink@1.0"]),
        ),
        ("manifest/logd.oman", oman("logd", &[], &[])),
        (
            "manifest/virtio-gpu.oman",
            oman(
                "virtio-gpu",
                &["dev:gpu"],
                &["optimus.display.DisplayDevice@1.0"],
            ),
        ),
        (
            "manifest/virtio-input.oman",
            oman(
                "virtio-input",
                &["dev:input", "svc:optimus.input.Sink@1"],
                &[],
            ),
        ),
    ]);
    let plan = run(&files).expect("plano");
    let names: Vec<&str> = plan
        .stop_first
        .iter()
        .map(|&id| plan.broker.manifest(id).expect("manifesto").name.as_str())
        .collect();
    // `inputd` e `logd` não usam driver: ficam para a ordem dos níveis.
    assert_eq!(names, ["virtio-input", "cockpit", "displayd", "virtio-gpu"]);
}

/// Um ciclo de necessidades opcionais não põe o driver antes de quem o usa: o
/// `ai-exec` mostra painéis no `cockpit`, que fala com ele pelo `ai-router`.
#[test]
fn a_parada_com_ciclo_deixa_o_driver_por_ultimo() {
    let mut files = Vec::new();
    for (name, needs, provides) in [
        ("ai-exec", &["svc:a.Hud@1?"][..], &["a.Exec@1.0"][..]),
        ("ai-router", &["svc:a.Exec@1?"], &["a.Chat@1.0"]),
        (
            "cockpit",
            &["svc:a.Surface@1", "svc:a.Chat@1?"],
            &["a.Hud@1.0"],
        ),
        ("displayd", &["svc:a.Display@1?"], &["a.Surface@1.0"]),
        ("virtio-gpu", &["dev:gpu"], &["a.Display@1.0"]),
    ] {
        files.push((String::from(name), b"elf".to_vec()));
        files.push((format!("manifest/{name}.oman"), oman(name, needs, provides)));
    }
    let entries: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    let plan = build(&entries).expect("plano");
    let names: Vec<&str> = plan
        .stop_first
        .iter()
        .map(|&id| plan.broker.manifest(id).expect("manifesto").name.as_str())
        .collect();
    assert_eq!(
        names,
        ["cockpit", "ai-router", "ai-exec", "displayd", "virtio-gpu"]
    );
}
