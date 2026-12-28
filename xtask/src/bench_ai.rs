//! `cargo xtask bench-ai` (T-866; ADR 0088, item 7): tokens por segundo,
//! primeiro token e pico de memória do `oie` de verdade no perfil `lite`
//! (Granite 4.0 350M, 1 CPU, 512 MiB) ou `basic` (Granite 4.2 3B, 4 CPUs,
//! 8 GiB), com os tamanhos e as CPUs da ADR 0088, item 1.
//!
//! Baixa e empacota o modelo, monta um disco de teste em que a partição
//! `models` cabe o pacote, liga o `modeld`, o `oie` e o `oie-bench` e lê os
//! tempos da serial. Em KVM grava `docs/bench/bench-ai-<perfil>.md` e falha
//! se a memória piorar mais de [`GATE_PCT`] % sobre a base; os tempos só
//! contam quando a CPU do host é a mesma da base, porque entre máquinas
//! diferentes a variação passa disso. Sem KVM, só mostra os números.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use super::bench::{GATE_PCT, Meta, meta, metrics_comment, parse_metrics};
use super::{Bootfs, Options, Result, SCENARIOS, SERVICOS_OIE, Scenario, so_os_servicos};
use super::{boot_scenario, build_test, kvm_usable, modelos, root};

/// O perfil e as metas do SDD 15.2.
struct Perfil {
    nome: &'static str,
    modelo: &'static str,
    mem: &'static str,
    ram_mib: u64,
    smp: u32,
    /// Tokens por segundo no mínimo e primeiro token no máximo, em ms; o
    /// Médio é só de desenvolvimento e não tem meta.
    metas: Option<(u64, u64)>,
    /// Pico de memória, no máximo (só o Lite tem teto).
    pico_mib: Option<u64>,
    prazo: Duration,
}

const LITE: Perfil = Perfil {
    nome: "lite",
    modelo: "granite-4.0-350m",
    mem: "512M",
    ram_mib: 512,
    smp: 1,
    metas: Some((3, 3000)),
    pico_mib: Some(400),
    prazo: Duration::from_mins(30),
};

const MEDIO: Perfil = Perfil {
    nome: "medio",
    modelo: "granite-4.0-1b",
    mem: "4G",
    ram_mib: 4096,
    smp: 4,
    metas: None,
    pico_mib: None,
    prazo: Duration::from_mins(40),
};

const BASIC: Perfil = Perfil {
    nome: "basic",
    modelo: "granite-4.2-3b",
    mem: "8G",
    ram_mib: 8192,
    smp: 4,
    metas: Some((8, 2000)),
    pico_mib: None,
    prazo: Duration::from_mins(55),
};

/// Os manifestos dos cenários do `oie` de verdade (T-827 e o bench): os do
/// `oie` e o do cliente.
pub fn manifestos(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    let cliente = match bootfs {
        Bootfs::Oie => "real.toml",
        Bootfs::BenchAi => "bench.toml",
        _ => return,
    };
    so_os_servicos(inputs, SERVICOS_OIE);
    let dir = root().join("ai/oie-teste");
    inputs.push(dir.join(cliente));
}

/// As conversas do `oie-bench`: a fria e as que reaproveitam o prefixo.
const CONVERSAS: usize = 6;

/// A do meio; com quantidade par, a de cima.
fn mediana(mut v: Vec<u64>) -> u64 {
    v.sort_unstable();
    v.get(v.len() / 2).copied().unwrap_or(0)
}

/// O que o convidado e o kernel dizem.
#[derive(Debug, PartialEq, Eq)]
struct Medidas {
    /// Por conversa: primeiro token (µs), geração (µs) e tokens gerados.
    conversas: [(u64, u64, u64); CONVERSAS],
    /// Memória comum: total e menor livre (KiB).
    total_kib: u64,
    livre_kib: u64,
    /// Reserva de páginas grandes, e o que o `modeld` e o `oie` usam dela.
    reserva_mib: u64,
    pesos_mib: u64,
    cache_mib: u64,
}

/// O número depois de `marca` na primeira linha que a tem.
fn numero(serial: &str, marca: &str) -> Option<u64> {
    let (_, resto) = serial.lines().find_map(|l| l.split_once(marca))?;
    let fim = resto.find(|c: char| !c.is_ascii_digit());
    resto[..fim.unwrap_or(resto.len())].parse().ok()
}

fn ler(serial: &str) -> Result<Medidas> {
    let pede =
        |marca: &str| numero(serial, marca).ok_or_else(|| format!("faltou \"{marca}\" na serial"));
    let conversa = |n: usize| -> Result<(u64, u64, u64)> {
        let primeiro = pede(&format!("oie-bench: c{n} primeiro_us="))?;
        let geracao = pede(&format!("oie-bench: c{n} geracao_us="))?;
        let linha = format!("oie-bench: c{n} geracao_us={geracao} tokens=");
        Ok((primeiro, geracao, pede(&linha)?))
    };
    // As páginas vêm em blocos de 2 MiB.
    let blocos = |kib: u64| kib.div_ceil(2048) * 2;
    let caches = serial
        .lines()
        .filter_map(|l| numero(l, "oie: cache "))
        .map(blocos)
        .sum();
    let mut conversas = [(0, 0, 0); CONVERSAS];
    for (n, c) in conversas.iter_mut().enumerate() {
        *c = conversa(n)?;
    }
    Ok(Medidas {
        conversas,
        total_kib: pede("total_kib=")?,
        livre_kib: pede("livre_minima_kib=")?,
        reserva_mib: pede("okernel: reserva de ")?,
        pesos_mib: blocos(pede("carregado (")?),
        cache_mib: caches,
    })
}

impl Medidas {
    /// Tudo o que saiu da RAM da máquina: a memória comum em uso (com o que o
    /// kernel e o firmware não entregam), os pesos e os caches KV. A parte da
    /// reserva que ninguém usa não conta.
    fn pico_mib(&self, ram_mib: u64) -> u64 {
        let comum = ram_mib.saturating_sub(self.livre_kib / 1024 + self.reserva_mib);
        comum + self.pesos_mib + self.cache_mib
    }

    /// Mediana das conversas com o prefixo reaproveitado, em centésimos: o
    /// primeiro token já saiu, então conta um a menos.
    fn tokens_s_x100(&self) -> u64 {
        let de_cada = self.conversas[1..].iter().map(|&(_, us, tokens)| {
            (tokens.saturating_sub(1) * 100_000_000)
                .checked_div(us)
                .unwrap_or(0)
        });
        mediana(de_cada.collect())
    }

    /// Mediana do primeiro token com o prefixo reaproveitado.
    fn primeiro_ms(&self) -> u64 {
        mediana(self.conversas[1..].iter().map(|c| c.0 / 1000).collect())
    }
}

/// `(nome, valor, maior é melhor)`.
fn metricas(m: &Medidas, p: &Perfil) -> Vec<(String, u64)> {
    vec![
        ("tokens_s_x100".into(), m.tokens_s_x100()),
        ("primeiro_token_ms".into(), m.primeiro_ms()),
        ("primeiro_token_frio_ms".into(), m.conversas[0].0 / 1000),
        ("pico_mib".into(), m.pico_mib(p.ram_mib)),
    ]
}

/// O que passou do gate. Os tempos só valem com `mesma_maquina`.
fn pioras(base: &[(String, u64)], agora: &[(String, u64)], mesma_maquina: bool) -> Vec<String> {
    agora
        .iter()
        .filter_map(|(k, n)| {
            let (_, o) = base.iter().find(|(b, _)| b == k)?;
            let piorou = match k.as_str() {
                "pico_mib" => n * 100 > o * (100 + GATE_PCT),
                _ if !mesma_maquina => false,
                "tokens_s_x100" => n * 100 < o * (100 - GATE_PCT),
                _ => n * 100 > o * (100 + GATE_PCT),
            };
            piorou.then(|| format!("{k}: {o} -> {n}"))
        })
        .collect()
}

fn relatorio(
    p: &Perfil,
    m: &Medidas,
    meta: &Meta,
    acelerador: &str,
    tokens_prompt: usize,
) -> String {
    let marca = |ok: bool| if ok { "dentro" } else { "**fora**" };
    let ts = m.tokens_s_x100();
    let primeiro = m.primeiro_ms();
    let pico = m.pico_mib(p.ram_mib);
    let mut md = format!(
        "# Desempenho da IA, perfil {} ({})\n\n\
         - Commit: `{}`\n\
         - Comando: `cargo xtask bench-ai --profile {}`\n\
         - CPU do host: {}\n\
         - {}, {acelerador}\n\
         - Máquina: {} CPU(s), {} MiB; modelo {} em `Q4_K_M`, cache KV em 8 bits\n\
         - Prefixo de sistema: {tokens_prompt} tokens; até 64 tokens por resposta\n\n\
         | Medida | Valor | Meta (SDD 15.2) | |\n|---|---:|---:|---|\n",
        p.nome,
        meta.date,
        meta.commit,
        p.nome,
        meta.host_cpu,
        meta.qemu,
        p.smp,
        p.ram_mib,
        p.modelo,
    );
    let (ts_meta, ts_ok, primeiro_meta, primeiro_ok) = p.metas.map_or_else(
        || ("sem meta".into(), "", "sem meta".into(), ""),
        |(t, ms)| {
            (
                format!("≥ {t}"),
                marca(ts >= t * 100),
                format!("≤ {ms} ms"),
                marca(primeiro <= ms),
            )
        },
    );
    let _ = writeln!(
        md,
        "| Tokens por segundo | {}.{:02} | {ts_meta} | {ts_ok} |",
        ts / 100,
        ts % 100
    );
    let _ = writeln!(
        md,
        "| Primeiro token, prefixo reaproveitado | {primeiro} ms | {primeiro_meta} | {primeiro_ok} |"
    );
    let _ = writeln!(
        md,
        "| Primeiro token, a frio | {} ms | sem meta | |",
        m.conversas[0].0 / 1000
    );
    let teto = p.pico_mib.map_or_else(
        || "| sem meta | |".into(),
        |t| format!("| ≤ {t} MiB | {} |", marca(pico <= t)),
    );
    let _ = writeln!(md, "| Pico de memória | {pico} MiB {teto}");
    let _ = write!(
        md,
        "\n## De onde vem o pico\n\n\
         | Parte | MiB |\n|---|---:|\n\
         | Pesos do modelo (páginas grandes) | {} |\n\
         | Caches KV (páginas grandes) | {} |\n\
         | Kernel, firmware e processos | {} |\n\n\
         Reserva de páginas grandes: {} MiB; memória comum gerenciada: {} MiB.\n\n\
         ## Como ler\n\n\
         A primeira conversa calcula o prefixo inteiro; as cinco seguintes, do \
         mesmo cliente, o reaproveitam. O primeiro token e os tokens por \
         segundo são a mediana dessas cinco. O AVX-512 não entrou: o protótipo da T-823 empatou com o AVX2 no cache \
         e na memória (ADR 0084, item 2). Gate: o pico não pode piorar mais de \
         {GATE_PCT}%; os tempos, o mesmo, só quando a CPU do host é a da base.\n",
        m.pesos_mib,
        m.cache_mib,
        pico - m.pesos_mib - m.cache_mib,
        m.reserva_mib,
        m.total_kib / 1024,
    );
    md.push_str(&metrics_comment(&metricas(m, p)));
    md
}

/// Tokens do prefixo, contados no host com o tokenizador do modelo.
fn tokens_do_prompt(gguf: &PathBuf) -> Result<usize> {
    let bytes = fs::read(gguf).map_err(|e| format!("lendo {}: {e}", gguf.display()))?;
    let gguf = ogguf::Gguf::parse(&bytes).map_err(|e| format!("GGUF: {e:?}"))?;
    let modelo = oied::Modelo::new("bench", &gguf).map_err(|e| format!("tokenizador: {e}"))?;
    modelo
        .contar(include_str!("../../ai/oie-teste/bench-prompt.txt"))
        .ok_or_else(|| "o tokenizador recusou o prefixo".into())
}

fn medir(opts: &Options, p: &Perfil) -> Result<String> {
    modelos::modelos(&[p.modelo.to_string()])?;
    let pacote = root().join(format!("target/modelos/{}.omdl", p.modelo));
    let plain = Options {
        bootfs: Bootfs::BenchAi,
        release: true,
        mem: p.mem.into(),
        smp: p.smp,
        devices: vec!["virtio-blk-pci,drive=vd0,disable-legacy=on"],
        window: u64::try_from(p.prazo.as_millis()).ok(),
        pacote: Some(pacote),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "IA: bench",
        markers: &["oie-bench: fim"],
        forbidden: &["okernel: FALTA", "PÂNICO", "oie-bench: falhou"],
        rounds: None,
        hello: false,
        key: None,
        exit: None,
        timeout: p.prazo,
        ..SCENARIOS[0]
    };
    boot_scenario(&plain, &sc)
}

pub fn bench_ai(opts: &Options) -> Result {
    let p = match opts.profile.as_str() {
        "lite" => &LITE,
        "medio" => &MEDIO,
        "basic" => &BASIC,
        outro => {
            return Err(format!(
                "bench-ai: perfil {outro} sem modelo (use lite|medio|basic)"
            ));
        }
    };
    let serial = medir(opts, p)?;
    let medidas = ler(&serial)?;
    let kvm = kvm_usable();
    let meta = meta();
    let tokens = tokens_do_prompt(&root().join(format!("target/modelos/cache/{}.gguf", p.modelo)))?;
    let md = relatorio(
        p,
        &medidas,
        &meta,
        if kvm {
            "KVM"
        } else {
            "TCG (não vale para as metas)"
        },
        tokens,
    );
    println!("{md}");
    if !kvm {
        return Ok(());
    }
    let nome = format!("docs/bench/bench-ai-{}.md", p.nome);
    let arquivo = root().join(&nome);
    if let Ok(base) = fs::read_to_string(&arquivo) {
        let mesma = base.contains(&format!("CPU do host: {}\n", meta.host_cpu));
        let v = pioras(&parse_metrics(&base), &metricas(&medidas, p), mesma);
        if !v.is_empty() {
            return Err(format!("regressão da IA ({}): {}", p.nome, v.join(", ")));
        }
    }
    fs::write(&arquivo, md).map_err(|e| format!("gravando {nome}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERIAL: &str = "info  okernel: reserva de 290 MiB em páginas de 2 MiB\n\
        info  modeld: granite-4.0-350m carregado (231424 KiB)\n\
        info  oie: cache 61440 KiB\n\
        info  oie-bench: c0 primeiro_us=20000000\n\
        info  oie-bench: c0 geracao_us=2000000 tokens=41\n\
        info  oie-bench: c1 primeiro_us=1500000\n\
        info  oie-bench: c1 geracao_us=4000000 tokens=41\n\
        info  oie-bench: c2 primeiro_us=1400000\n\
        info  oie-bench: c2 geracao_us=4000000 tokens=41\n\
        info  oie-bench: c3 primeiro_us=9000000\n\
        info  oie-bench: c3 geracao_us=4000000 tokens=41\n\
        info  oie-bench: c4 primeiro_us=1500000\n\
        info  oie-bench: c4 geracao_us=4000000 tokens=41\n\
        info  oie-bench: c5 primeiro_us=1600000\n\
        info  oie-bench: c5 geracao_us=4000000 tokens=41\n\
        info  oie-bench: total_kib=204800\n\
        info  oie-bench: livre_minima_kib=102400\n";

    #[test]
    fn serial_vira_medidas() {
        let m = ler(SERIAL).unwrap();
        assert_eq!(m.conversas[1], (1_500_000, 4_000_000, 41));
        assert_eq!((m.pesos_mib, m.cache_mib), (226, 60));
        assert_eq!(m.tokens_s_x100(), 1000);
        assert_eq!(m.primeiro_ms(), 1500);
        // 512 - 100 livres - 290 de reserva = 122 de memória comum.
        assert_eq!(m.pico_mib(512), 122 + 226 + 60);
        assert!(ler("nada").is_err());
    }

    #[test]
    fn gate_de_memoria_sempre_e_de_tempo_so_na_mesma_maquina() {
        let m = |t, p, q| {
            vec![
                ("tokens_s_x100".to_string(), t),
                ("primeiro_token_ms".to_string(), p),
                ("pico_mib".to_string(), q),
            ]
        };
        let base = m(1000, 1000, 400);
        assert!(pioras(&base, &m(950, 1050, 420), true).is_empty());
        assert_eq!(pioras(&base, &m(940, 1060, 421), true).len(), 3);
        assert_eq!(pioras(&base, &m(500, 5000, 421), false).len(), 1);
    }

    #[test]
    fn relatorio_marca_as_metas() {
        let meta = Meta {
            date: "2026-12-26".into(),
            commit: "abc".into(),
            host_cpu: "EPYC".into(),
            host_kernel: "6".into(),
            qemu: "QEMU 8".into(),
        };
        let md = relatorio(&LITE, &ler(SERIAL).unwrap(), &meta, "KVM", 1200);
        assert!(md.contains("| Tokens por segundo | 10.00 | ≥ 3 | dentro |"));
        assert!(md.contains("| Pico de memória | 408 MiB | ≤ 400 MiB | **fora** |"));
        assert!(!parse_metrics(&md).is_empty());
    }
}
