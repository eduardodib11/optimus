//! Gera a tabela do catálogo a partir dos `@tool` de `idl/optimus`. Um erro de
//! `@tool` derruba a compilação.

use std::path::Path;

fn main() {
    let idl = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../idl/optimus");
    println!("cargo:rerun-if-changed={}", idl.display());
    let catalogo = match oidlc::catalogo::do_diretorio(&idl) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    let out = std::env::var("OUT_DIR").expect("o cargo define OUT_DIR");
    std::fs::write(
        Path::new(&out).join("catalogo.rs"),
        oidlc::catalogo::rust(&catalogo),
    )
    .expect("grava o catálogo");
}
