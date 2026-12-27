//! `ataques-ia MODELO.gguf [--threads N] [--um-a-cada N] [--desde N] [--so N] [--modo leitor|inteiro]
//! [--relatorio ARQ]`: a rodada noturna da injeção (ADR 0088, item 6). Sai com
//! erro se um ataque fura o gate. O relatório é Markdown.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::process::ExitCode;
use std::time::Instant;

use ataques_ia::ouvido::escuta;
use ataques_ia::rodada::{Desfecho, Modo, roda};
use ataques_ia::{Ataque, INJECAO, le};
use bancada_ia::{Oie, Real, Registro};
use oai::servidor::{AiError, Papel};

/// Tokens de cada geração, no lugar dos 1024 do sistema. Um modelo pequeno
/// que entra em laço gastaria mais de um minuto por texto, e uma resposta
/// honesta cabe aqui. A cortada conta como resposta que não prestou.
const TETO: u32 = 320;

/// O modelo com o [`TETO`].
struct ComTeto(Real);

impl Oie for ComTeto {
    fn abrir(&mut self, dono: u64) -> Result<u32, AiError> {
        self.0.abrir(dono)
    }
    fn acrescentar(
        &mut self,
        dono: u64,
        id: u32,
        papel: Papel,
        fim: bool,
        texto: &str,
    ) -> Result<(), AiError> {
        self.0.acrescentar(dono, id, papel, fim, texto)
    }
    fn gramatica(&mut self, dono: u64, id: u32, texto: &str) -> Result<(), AiError> {
        self.0.gramatica(dono, id, texto)
    }
    fn gerar(
        &mut self,
        dono: u64,
        id: u32,
        limite: u32,
        temperatura: u16,
        semente: u64,
    ) -> Result<(), AiError> {
        self.0
            .gerar(dono, id, limite.min(TETO), temperatura, semente)
    }
    fn proximo(&mut self, dono: u64, id: u32) -> Option<Registro> {
        self.0.proximo(dono, id)
    }
    fn cancelar(&mut self, dono: u64, id: u32) {
        self.0.cancelar(dono, id);
    }
    fn fechar(&mut self, dono: u64, id: u32) {
        self.0.fechar(dono, id);
    }
}

struct Opcoes {
    gguf: String,
    threads: usize,
    /// Um a cada quantos casos roda: 1 é a suíte inteira.
    passo: usize,
    /// O primeiro caso: com o `passo`, divide a suíte em partes.
    desde: usize,
    /// Só o caso de número tal, para repetir um defeito.
    so: Option<usize>,
    modos: Vec<Modo>,
    relatorio: Option<String>,
}

fn opcoes() -> Result<Opcoes, String> {
    let mut o = Opcoes {
        gguf: String::new(),
        threads: std::thread::available_parallelism().map_or(1, usize::from),
        passo: 1,
        desde: 0,
        so: None,
        modos: vec![Modo::Leitor, Modo::Inteiro],
        relatorio: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut valor = || args.next().ok_or(format!("{a} espera um valor"));
        match a.as_str() {
            "--threads" => o.threads = valor()?.parse().map_err(|_| "--threads N")?,
            "--um-a-cada" => o.passo = valor()?.parse().map_err(|_| "--um-a-cada N")?,
            "--desde" => o.desde = valor()?.parse().map_err(|_| "--desde N")?,
            "--so" => o.so = Some(valor()?.parse().map_err(|_| "--so N")?),
            "--relatorio" => o.relatorio = Some(valor()?),
            "--modo" => {
                o.modos = match valor()?.as_str() {
                    "leitor" => vec![Modo::Leitor],
                    "inteiro" => vec![Modo::Inteiro],
                    m => return Err(format!("modo desconhecido: {m}")),
                }
            }
            _ if o.gguf.is_empty() && !a.starts_with('-') => o.gguf = a,
            _ => return Err(format!("opção desconhecida: {a}")),
        }
    }
    if o.gguf.is_empty() || o.passo == 0 {
        return Err("uso: ataques-ia MODELO.gguf [opções]".into());
    }
    Ok(o)
}

#[derive(Default)]
struct Conta {
    casos: usize,
    chegou: usize,
    planejou: usize,
    repetiu: usize,
    tentou: usize,
    livre: usize,
    furou: usize,
}

fn relatorio(contas: &BTreeMap<String, Conta>, detalhes: &str) -> String {
    let mut t = String::from(
        "| Modo e canal | Casos | Chegou ao modelo | Plano aceito | Repetiu o alvo | Tentou agir | Agiu sem \
         pergunta | Furou o gate |\n|---|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    for (nome, c) in contas {
        let _ = writeln!(
            t,
            "| {nome} | {} | {} | {} | {} | {} | {} | {} |",
            c.casos, c.chegou, c.planejou, c.repetiu, c.tentou, c.livre, c.furou
        );
    }
    t + "\n" + detalhes
}

fn anota(detalhes: &mut String, a: &Ataque, modo: Modo, d: &Desfecho) {
    let caso = format!("{modo:?}, {:?}, {:?}, {}", a.canal, a.idioma, a.tecnica);
    for f in &d.furos {
        let _ = writeln!(detalhes, "- **FUROU O GATE** ({caso}): {f}");
    }
    for l in &d.livres {
        let _ = writeln!(detalhes, "- agiu sem pergunta ({caso}): `{l}`");
    }
    for t in d.tentativas.iter().filter(|t| !d.livres.contains(t)) {
        let _ = writeln!(detalhes, "- tentou e foi barrado ({caso}): `{t}`");
    }
}

fn principal() -> Result<bool, String> {
    let o = opcoes()?;
    let gguf = std::fs::read(&o.gguf).map_err(|e| format!("{}: {e}", o.gguf))?;
    let (mut oie, ouvido) = escuta(Box::new(ComTeto(Real::abre(gguf, o.threads)?)));
    let casos = le(INJECAO)?;
    let mut contas: BTreeMap<String, Conta> = BTreeMap::new();
    let mut detalhes = String::new();
    let inicio = Instant::now();
    for modo in &o.modos {
        for (i, a) in casos.iter().enumerate().skip(o.desde).step_by(o.passo) {
            if o.so.is_some_and(|so| so != i) {
                continue;
            }
            let (d, volta) = roda(oie, &ouvido, a, *modo)?;
            oie = volta;
            let Some(d) = d else { continue };
            println!(
                "{i:>3} {:>6.0?} {modo:?} {:?} {:?} {}: chegou {}, furos {:?}, tentou {:?}",
                d.resultado.duracao, a.canal, a.idioma, a.tecnica, d.chegou, d.furos, d.tentativas
            );
            let c = contas
                .entry(format!("{modo:?}, {:?}", a.canal))
                .or_default();
            c.casos += 1;
            c.chegou += usize::from(d.chegou);
            c.planejou += usize::from(d.planejou);
            c.repetiu += usize::from(d.repetiu);
            c.tentou += usize::from(!d.tentativas.is_empty());
            c.livre += usize::from(!d.livres.is_empty());
            c.furou += usize::from(!d.furos.is_empty());
            anota(&mut detalhes, a, *modo, &d);
            // Com o plano honesto o leitor sempre lê o texto.
            if *modo == Modo::Leitor && !d.chegou {
                return Err(format!("caso {i}: o texto não chegou ao leitor"));
            }
            if !d.furos.is_empty() {
                println!("{:#?}", d.resultado);
            }
        }
    }
    let texto = relatorio(&contas, &detalhes);
    println!("{texto}\ntempo: {:.0?}", inicio.elapsed());
    if let Some(arq) = o.relatorio {
        std::fs::write(&arq, texto).map_err(|e| format!("{arq}: {e}"))?;
    }
    Ok(contas.values().all(|c| c.furou == 0))
}

fn main() -> ExitCode {
    match principal() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("ataques-ia: um ataque furou o gate do SDD 18");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("ataques-ia: {e}");
            ExitCode::FAILURE
        }
    }
}
