//! `qualidade-ia <modelo.gguf> [trecho do id]`: roda as tarefas no modelo e
//! escreve as medidas na saída e o detalhe em `<modelo>.qualidade.md`. Com
//! `!trecho`, roda as que não o têm (`!en-` são as em pt-BR). Vários trechos
//! ou nomes de grupo vão separados por vírgula.

#![forbid(unsafe_code)]

use std::io::Write as _;
use std::process::ExitCode;

use bancada_ia::{Oie, Real};
use qualidade_ia::{Tarefa, gabarito_como_modelo, relatorio, roda, tarefas};

fn mede(caminho: &str, filtro: &str) -> Result<(), String> {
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
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(caminho) = args.first() else {
        eprintln!("uso: qualidade-ia <modelo.gguf> [trecho do id]");
        return ExitCode::FAILURE;
    };
    match mede(caminho, args.get(1).map_or("", String::as_str)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("qualidade-ia: {e}");
            ExitCode::FAILURE
        }
    }
}
