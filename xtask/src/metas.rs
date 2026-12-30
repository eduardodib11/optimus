//! `cargo xtask bench-metas` (T-903): as metas do SDD 15.2 e 15.3 que os
//! outros benchmarks não medem: RAM em repouso, boot até a interface,
//! tamanho do kernel e da imagem e latência de IRQ até o driver.
//!
//! O relatório vai para `docs/bench/<data>-<commit>-metas.md`. Só informa: meta
//! estourada não derruba o comando. Os tempos só valem em KVM.

use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use super::bench::{BENCH_SCENARIO, fields, line, meta};
use super::{
    Bootfs, Options, Result, VGPU, boot_scenario, build, build_test, image, kvm_usable, qemu, root,
};

/// Boots de cada máquina; vale a mediana.
const BOOTS: usize = 3;
/// Quanto o `svcmgr` espera, de pé, antes de desligar (as leituras de RAM).
const JANELA_MS: u64 = 15_000;
/// Limite de um boot.
const PRAZO: Duration = Duration::from_mins(5);
const MIB: u64 = 1 << 20;

/// Uma máquina medida e as metas dela (SDD 15.2).
struct Maquina {
    nome: &'static str,
    smp: u32,
    mem: &'static str,
    ram_mib: u64,
    boot_ms: u64,
}

const MAQUINAS: [Maquina; 2] = [
    Maquina {
        nome: "Lite (1 CPU, 512 MiB)",
        smp: 1,
        mem: "512M",
        ram_mib: 64,
        boot_ms: 3000,
    },
    Maquina {
        nome: "Básico (4 CPUs, 8 GiB)",
        smp: 4,
        mem: "8G",
        ram_mib: 150,
        boot_ms: 5000,
    },
];

/// O que um boot deu.
#[derive(Debug, Default, PartialEq, Eq)]
struct Boot {
    /// Do primeiro texto do `optboot` ao `cockpit: boot`, em ms.
    so_ms: u64,
    /// Do início do QEMU (com o firmware) ao `cockpit: boot`, em ms.
    total_ms: u64,
    /// Quadros gerenciados em uso (total menos livres), mediana, em bytes.
    gerenciada: u64,
    /// O kernel, como o `optboot` o conta, em bytes.
    kernel: u64,
}

/// Lê um boot das linhas da serial, cada uma com o instante em que chegou
/// (desde o início do QEMU).
fn ler(linhas: &[(Duration, String)]) -> Option<Boot> {
    let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
    let optboot = linhas.iter().find(|(_, l)| l.contains("optboot"))?.0;
    let at = linhas
        .iter()
        .position(|(_, l)| l.contains("cockpit: boot"))?;
    let interface = linhas[at].0;
    let mut usadas: Vec<u64> = linhas[at..]
        .iter()
        .filter_map(|(_, l)| {
            let (_, r) = l.split_once("cockpit: ram ")?;
            let mut n = r.split_whitespace().map(|v| v.parse::<u64>().ok());
            Some(n.next()??.checked_sub(n.next()??)? * 4096)
        })
        .collect();
    usadas.sort_unstable();
    let kernel = linhas.iter().find_map(|(_, l)| {
        let (antes, _) = l.split_once(" KiB do kernel")?;
        antes.rsplit(' ').next()?.parse::<u64>().ok()
    })?;
    Some(Boot {
        so_ms: ms(interface.saturating_sub(optboot)),
        total_ms: ms(interface),
        gerenciada: *usadas.get(usadas.len() / 2)?,
        kernel: kernel << 10,
    })
}

/// Um boot da imagem já montada em `esp`.
fn boot(opts: &Options, esp: &Path) -> Result<Boot> {
    let mut cmd = qemu(opts, esp)?;
    let inicio = Instant::now();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("falha ao iniciar o QEMU: {e}"))?;
    let stdout = child.stdout.take().ok_or("sem a serial")?;
    let (tx, rx) = mpsc::channel();
    let leitor = thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        let mut l = Vec::new();
        while r.read_until(b'\n', &mut l).is_ok_and(|n| n > 0) {
            let texto = String::from_utf8_lossy(&l).trim_end().to_string();
            if tx.send((inicio.elapsed(), texto)).is_err() {
                break;
            }
            l.clear();
        }
    });
    let mut linhas = Vec::new();
    while inicio.elapsed() < PRAZO && child.try_wait().map_err(|e| e.to_string())?.is_none() {
        linhas.extend(rx.recv_timeout(Duration::from_millis(100)).ok());
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = leitor.join();
    linhas.extend(rx.try_iter());
    ler(&linhas).ok_or_else(|| {
        let serial: Vec<&str> = linhas.iter().map(|(_, l)| l.as_str()).collect();
        format!(
            "o boot não chegou ao Cockpit; serial:\n{}",
            serial.join("\n")
        )
    })
}

fn mediana(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

/// Bytes que um ELF64 ocupa na memória: a soma do `memsz` dos `PT_LOAD`.
fn na_memoria(elf: &[u8]) -> Option<u64> {
    let int = |at: usize, len: usize| -> Option<u64> {
        let mut b = [0u8; 8];
        b[..len].copy_from_slice(elf.get(at..at.checked_add(len)?)?);
        Some(u64::from_le_bytes(b))
    };
    let phoff = usize::try_from(int(0x20, 8)?).ok()?;
    let size = usize::try_from(int(0x36, 2)?).ok()?;
    let mut total = 0;
    for i in 0..usize::try_from(int(0x38, 2)?).ok()? {
        let ph = phoff.checked_add(i.checked_mul(size)?)?;
        if int(ph, 4)? == 1 {
            total += int(ph.checked_add(40)?, 8)?;
        }
    }
    Some(total)
}

fn tamanho(p: &Path) -> Result<u64> {
    fs::metadata(p)
        .map(|m| m.len())
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// `dentro`, `fora` ou, para tempo medido sem KVM, `não vale (TCG)`.
fn veredito(valor: u64, teto: u64, vale: bool) -> &'static str {
    match (vale, valor <= teto) {
        (false, _) => "não vale (TCG)",
        (true, true) => "dentro",
        (true, false) => "**fora**",
    }
}

fn em_mib(b: u64) -> String {
    let d = (b * 10 + MIB / 2) / MIB;
    format!("{},{} MiB", d / 10, d % 10)
}

/// As linhas da tabela do relatório.
#[derive(Default)]
struct Tabela(String);

impl Tabela {
    fn add(&mut self, meta: &str, limite: &str, medido: &str, situacao: &str) {
        let _ = writeln!(self.0, "| {meta} | {limite} | {medido} | {situacao} |");
    }
}

/// Kernel, imagem e pacote de modelos: os da imagem de sempre, em release e
/// sem `DEBUG_PRINT`.
fn tamanhos(release: &Options, t: &mut Tabela) -> Result {
    build(release)?;
    let esp = image(release, "", None)?;
    let arquivo = esp.join("EFI/optimus/okernel.elf");
    let elf = fs::read(&arquivo).map_err(|e| format!("lendo {}: {e}", arquivo.display()))?;
    let memoria = na_memoria(&elf).ok_or("kernel: ELF inválido")?;
    t.add(
        "Kernel na memória (SDD 15.3)",
        "≤ 1 MiB",
        &format!(
            "{} KiB (arquivo: {} KiB)",
            memoria.div_ceil(1024),
            elf.len().div_ceil(1024)
        ),
        veredito(memoria, MIB, true),
    );
    let initfs = tamanho(&esp.join("EFI/optimus/bootfs.obfs"))?;
    let sistema = tamanho(&esp.join("EFI/BOOT/BOOTX64.EFI"))? + elf.len() as u64 + initfs;
    t.add(
        "Imagem de sistema Lite sem modelos (15.3)",
        "≤ 256 MiB",
        &format!("{} (bootfs: {})", em_mib(sistema), em_mib(initfs)),
        veredito(sistema, 256 * MIB, true),
    );
    let (medido, situacao) = match tamanho(&root().join("target/modelos/granite-4.0-350m.omdl")) {
        Ok(n) => (em_mib(n), veredito(n, 400 * MIB, true)),
        Err(_) => (
            "sem o pacote (`cargo xtask modelos --modelo granite-4.0-350m`)".into(),
            "não medido",
        ),
    };
    t.add(
        "Pacote de modelos Lite (15.3)",
        "≤ 400 MiB",
        &medido,
        situacao,
    );
    Ok(())
}

/// Latência de IRQ, pelo benchmark do kernel (que roda as outras medidas
/// dele junto).
fn irq(release: &Options, kvm: bool, t: &mut Tabela) -> Result {
    let serial = boot_scenario(release, &BENCH_SCENARIO)?;
    let campo = |nome: &str, k: &str| -> Result<u64> {
        let campos = fields(line(&serial, nome).ok_or_else(|| format!("sem a medida {nome}"))?);
        campos
            .iter()
            .find(|(c, _)| *c == k)
            .and_then(|(_, v)| v.parse().ok())
            .ok_or_else(|| format!("{nome} sem {k}"))
    };
    let medida = |nome: &str| -> Result<(u64, String)> {
        let (med, p99) = (campo(nome, "mediana_ns")?, campo(nome, "p99_ns")?);
        Ok((med, format!("{med} ns (p99: {p99} ns)")))
    };
    let (med, texto) = medida("irq_ate_o_driver")?;
    t.add(
        "Interrupção até o driver (15.3), mediana",
        "≤ 5 µs",
        &texto,
        veredito(med, 5000, kvm),
    );
    let (_, texto) = medida("irq_sem_a_entrega")?;
    t.add(
        "Parte do kernel na interrupção, sem a entrega",
        "—",
        &texto,
        "informa",
    );
    Ok(())
}

/// RAM em repouso e boot até a interface nas duas máquinas: a imagem de
/// sempre com vídeo, com `DEBUG_PRINT` para as linhas do Cockpit. Devolve o
/// detalhe de cada uma.
fn ram_e_boot(release: &Options, kvm: bool, t: &mut Tabela) -> Result<String> {
    let teste = Options {
        devices: vec![VGPU],
        bootfs: Bootfs::Cockpit,
        window: Some(JANELA_MS),
        ..release.clone()
    };
    build_test(&teste)?;
    let mut detalhe = String::new();
    for m in &MAQUINAS {
        let o = Options {
            smp: m.smp,
            mem: m.mem.into(),
            ..teste.clone()
        };
        let esp = image(&o, "", None)?;
        let initfs = tamanho(&esp.join("EFI/optimus/bootfs.obfs"))?;
        let medidos = (0..BOOTS)
            .map(|_| boot(&o, &esp))
            .collect::<Result<Vec<_>>>()?;
        let de = |f: fn(&Boot) -> u64| mediana(medidos.iter().map(f).collect());
        let (so, total) = (de(|b| b.so_ms), de(|b| b.total_ms));
        let (gerenciada, kernel) = (de(|b| b.gerenciada), de(|b| b.kernel));
        let ram = gerenciada + kernel + initfs;
        t.add(
            &format!("RAM em repouso, {}", m.nome),
            &format!("≤ {} MiB", m.ram_mib),
            &em_mib(ram),
            veredito(ram, m.ram_mib * MIB, true),
        );
        t.add(
            &format!("Boot até a interface, {}", m.nome),
            &format!("≤ {} s", m.boot_ms / 1000),
            &format!("{so} ms (com o firmware: {total} ms)"),
            veredito(so, m.boot_ms, kvm),
        );
        let tempos: Vec<String> = medidos.iter().map(|b| b.so_ms.to_string()).collect();
        let _ = writeln!(
            detalhe,
            "- {}: quadros em uso {}, kernel {}, bootfs {}; boots (ms): {}.",
            m.nome,
            em_mib(gerenciada),
            em_mib(kernel),
            em_mib(initfs),
            tempos.join(", ")
        );
    }
    Ok(detalhe)
}

pub fn bench_metas(opts: &Options) -> Result {
    let release = Options {
        release: true,
        ..opts.clone()
    };
    let kvm = kvm_usable();
    let mut t = Tabela::default();
    tamanhos(&release, &mut t)?;
    irq(&release, kvm, &mut t)?;
    let detalhe = ram_e_boot(&release, kvm, &mut t)?;
    let linhas = t.0;
    let meta = meta();
    let md = format!(
        "# Metas do SDD 15 sem benchmark próprio ({date})\n\n\
         - Commit: `{commit}`\n\
         - Comando: `cargo xtask bench-metas`\n\
         - CPU do host: {cpu}\n\
         - {qemu}; acelerador: {acel}\n\n\
         | Meta | Limite | Medido | Situação |\n|---|---:|---:|---|\n{linhas}\n\
         {detalhe}\n\
         ## Como se mede\n\n\
         - **RAM em repouso:** quadros em uso (`sys_info`), mais o kernel e o \
         bootfs, que ficam fora do alocador. Sem modelos de IA: o disco de \
         modelos não é anexado. A reserva de páginas grandes, que é dos \
         modelos, não conta. A imagem é a de teste (com `DEBUG_PRINT`) e leva \
         os clientes de teste do Cockpit no bootfs.\n\
         - **Boot até a interface:** do primeiro texto do `optboot` na serial \
         ao primeiro quadro do Cockpit; entre parênteses, desde o início do \
         QEMU, com o OVMF.\n\
         - **IRQ:** do envio de um self-IPI num vetor de `Interrupt` até o \
         driver em usuário rodar, com a CPU ociosa (no `hlt`). Não há \
         dispositivo nem PCIe no caminho. Numa VM, o envio do IPI e o `hlt` \
         saem para o hipervisor. A linha \"sem a entrega\" mede só o sinal, \
         a troca de thread e a volta ao usuário.\n",
        date = meta.date,
        commit = meta.commit,
        cpu = meta.host_cpu,
        qemu = meta.qemu,
        acel = if kvm { "KVM" } else { "TCG" },
    );
    let dir = root().join("docs/bench");
    let file = dir.join(format!("{}-{}-metas.md", meta.date, meta.commit));
    fs::write(&file, &md).map_err(|e| format!("gravando {}: {e}", file.display()))?;
    println!("{md}\nxtask: relatório em {}", file.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linhas(v: &[(u64, &str)]) -> Vec<(Duration, String)> {
        v.iter()
            .map(|(ms, l)| (Duration::from_millis(*ms), (*l).to_string()))
            .collect()
    }

    #[test]
    fn boot_lido_da_serial() {
        let s = linhas(&[
            (900, "optboot: inicio"),
            (
                950,
                "optboot: mapa de memória: 9 regiões, 500000 KiB usáveis, 2048 KiB do kernel",
            ),
            (2400, "cockpit: boot"),
            (2500, "cockpit: ram 1000 900"),
            (3500, "cockpit: ram 1000 800"),
            (4500, "cockpit: ram 1000 700"),
        ]);
        assert_eq!(
            ler(&s),
            Some(Boot {
                so_ms: 1500,
                total_ms: 2400,
                gerenciada: 200 * 4096,
                kernel: 2048 << 10,
            })
        );
        assert_eq!(ler(&s[..2]), None);
    }

    #[test]
    fn vereditos_e_tamanhos() {
        assert_eq!(veredito(5000, 5000, true), "dentro");
        assert_eq!(veredito(5001, 5000, true), "**fora**");
        assert_eq!(veredito(1, 5000, false), "não vale (TCG)");
        assert_eq!(em_mib(MIB + MIB / 2), "1,5 MiB");
    }
}
