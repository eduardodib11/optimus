//! `cargo run -p router-treino`: treina e grava `data/router/modelo.bin`, e
//! diz o acerto nos dois conjuntos.

use std::path::Path;

use ai_router::classificador::Modelo;
use router_treino::{exemplos, treina};

fn main() -> Result<(), String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/router");
    let le = |n: &str| std::fs::read_to_string(dir.join(n)).map_err(|e| format!("{n}: {e}"));
    let (treino, teste) = (le("treino.tsv")?, le("teste.tsv")?);
    let modelo = treina(&exemplos(&treino)?);
    std::fs::write(dir.join("modelo.bin"), &modelo).map_err(|e| format!("modelo.bin: {e}"))?;
    let m = Modelo::le(&modelo).ok_or("modelo malformado")?;
    for (nome, fonte) in [("treino", &treino), ("teste", &teste)] {
        let ex = exemplos(fonte)?;
        let certos = ex.iter().filter(|(c, t)| m.conversa(t) == *c).count();
        println!("{nome}: {certos}/{}", ex.len());
        for (c, t) in ex.iter().filter(|(c, t)| m.conversa(t) != *c) {
            println!(
                "  errou ({}): {t}",
                if *c { "conversa" } else { "planejar" }
            );
        }
    }
    Ok(())
}
