//! `cargo xtask bench-net`: benchmarks do TCP do `netd` (T-674, ADR 0069,
//! item 8).
//!
//! Roda o teste `bench_rede` da `onet` (rede simulada com semente fixa:
//! latência de 1 KiB, vazão de 8 MiB sem perda e com 2 % de perda, 64 MiB com
//! 2 % de perda) e guarda tempo simulado, segmentos, retransmissões e
//! recuperações rápidas. O gate de 5 % vale para essas contagens, que não
//! dependem da máquina. O relatório vai para
//! `docs/bench/<data>-<commit>-net-tcp.md` e é comparado com o anterior.

use std::fmt::Write as _;
use std::process::Command;

use super::bench::{GATE_PCT, meta};
use super::bench_io::emit;
use super::{Result, root};

const SUFFIX: &str = "-net-tcp.md";

/// Linhas `bench-net:` da saída do teste: nome do cenário e métricas.
fn parse(out: &str) -> Vec<(String, Vec<(String, u64)>)> {
    out.lines()
        .filter_map(|l| l.strip_prefix("bench-net: "))
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let nome = it.next()?.to_string();
            let m = it
                .filter_map(|kv| {
                    let (k, v) = kv.split_once('=')?;
                    Some((k.to_string(), v.parse().ok()?))
                })
                .collect();
            Some((nome, m))
        })
        .collect()
}

pub fn bench_net() -> Result {
    let out = Command::new(env!("CARGO"))
        .current_dir(root())
        .args([
            "test",
            "--package",
            "onet",
            "--release",
            "--",
            "--ignored",
            "bench_rede",
            "--nocapture",
        ])
        .output()
        .map_err(|e| format!("cargo test: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "bench_rede falhou:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let rows = parse(&String::from_utf8_lossy(&out.stdout));
    if rows.is_empty() {
        return Err("bench_rede não imprimiu nenhuma linha `bench-net:`".into());
    }
    let meta = meta();
    let mut report = format!(
        "# Benchmarks do TCP do netd (T-674)\n\n\
         Data: {}. Commit: {}. CPU do host: {}.\n\n\
         Rede simulada com semente fixa (atraso de 5 ms por sentido, reordenação de até 2 ms): \
         o tempo é simulado e as contagens não dependem da máquina. O gate de {GATE_PCT}% vale \
         para todas as linhas (menor é melhor). Segmentos é o total que cruzou o fio nos dois \
         sentidos e serve de proxy das cópias, pois a pilha monta e remonta cada segmento uma \
         vez; a medida de cópias por byte no `netd` real fica para depois do M6.\n\n\
         | Cenário | ms simulados | Segmentos | Retransmissões | Recuperações rápidas | Timeouts |\n\
         |---|---:|---:|---:|---:|---:|\n",
        meta.date, meta.commit, meta.host_cpu
    );
    let mut metrics = Vec::new();
    for (nome, m) in &rows {
        let get = |k: &str| m.iter().find(|(c, _)| c == k).map_or(0, |(_, v)| *v);
        let _ = writeln!(
            report,
            "| `{nome}` | {} | {} | {} | {} | {} |",
            get("ms_simulados"),
            get("segmentos"),
            get("retx"),
            get("recuperacoes_rapidas"),
            get("timeouts")
        );
        for (k, v) in m {
            metrics.push((format!("{nome}_{k}"), *v));
        }
    }
    match emit(report, &metrics, SUFFIX, "")? {
        None => Ok(()),
        Some(e) => Err(e),
    }
}
