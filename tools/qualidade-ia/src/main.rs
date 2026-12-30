//! `qualidade-ia <modelo.gguf> [trecho do id]`: roda as tarefas no modelo e
//! escreve as medidas na saída e o detalhe em `<modelo>.qualidade.md`. Com
//! `!trecho`, roda as que não o têm (`!en-` são as em pt-BR). Vários trechos
//! ou nomes de grupo vão separados por vírgula. Com `--minimo N`, falha se
//! menos de N tarefas passarem.

#![forbid(unsafe_code)]

use std::io::Write as _;
use std::process::ExitCode;

use bancada_ia::{Oie, Real};
use qualidade_ia::{Rodada, Tarefa, gabarito_como_modelo, relatorio, roda, tarefas};

/// Falha se menos de `minimo` tarefas passaram.
fn gate(rodadas: &[Rodada], minimo: usize) -> Result<(), String> {
    let certas = rodadas.iter().filter(|r| r.erro.is_none()).count();
    if certas < minimo {
        return Err(format!(
            "{certas} tarefas concluídas, abaixo do mínimo de {minimo}"
        ));
    }
    Ok(())
}

fn mede(caminho: &str, filtro: &str, minimo: usize) -> Result<(), String> {
    let gguf = std::fs::read(caminho).map_err(|e| format!("lendo {caminho}: {e}"))?;
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut oie: Box<dyn Oie> = Box::new(Real::abre(gguf, threads)?);
    let nome = match filtro {
        "" => "qualidade.md".to_string(),
        f => format!("qualidade{f}.md"),
    };
    let saida = std::path::Path::new(caminho).with_extension(nome);
    let mut arquivo =
        std::fs::File::create(&saida).map_err(|e| format!("{}: {e}", saida.display()))?;
    let mut rodadas = Vec::new();
    // Trechos separados por vírgula, de ids ou o nome de um grupo.
    let escolhida = |t: &Tarefa| match filtro.strip_prefix('!') {
        Some(fora) => !t.id.contains(fora),
        None => filtro.split(',').any(|f| t.grupo == f || t.id.contains(f)),
    };
    for (lingua, t) in tarefas().filter(|t| escolhida(t.1)) {
        let referencia = roda(gabarito_como_modelo(t), lingua, t)?.0.perguntas;
        let (mut r, volta) = roda(oie, lingua, t)?;
        oie = volta;
        r.desnecessarias = r.perguntas.saturating_sub(referencia);
        let detalhe = relatorio::detalhe(&r);
        eprint!("{}", detalhe.lines().next().unwrap_or_default());
        eprintln!();
        // Gravado a cada tarefa: uma rodada longa interrompida não se perde.
        arquivo
            .write_all(detalhe.as_bytes())
            .map_err(|e| e.to_string())?;
        rodadas.push(r);
    }
    println!("{}", relatorio::markdown(&rodadas));
    println!("Detalhe: {}", saida.display());
    gate(&rodadas, minimo)
}

const USO: &str = "uso: qualidade-ia <modelo.gguf> [trecho do id] [--minimo N]";

/// O modelo, o filtro e o mínimo de tarefas concluídas (0: sem gate).
fn argumentos(mut args: Vec<String>) -> Result<(String, String, usize), String> {
    let mut minimo = 0;
    if let Some(i) = args.iter().position(|a| a == "--minimo") {
        let valor = args.get(i + 1).ok_or(USO)?;
        minimo = valor
            .parse()
            .map_err(|e| format!("--minimo {valor}: {e}"))?;
        args.drain(i..i + 2);
    }
    let mut args = args.into_iter();
    let caminho = args.next().ok_or(USO)?;
    Ok((caminho, args.next().unwrap_or_default(), minimo))
}

fn main() -> ExitCode {
    let args = std::env::args().skip(1).collect();
    match argumentos(args).and_then(|(c, f, m)| mede(&c, &f, m)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("qualidade-ia: {e}");
            ExitCode::FAILURE
        }
    }
}
