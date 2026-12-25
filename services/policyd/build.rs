//! Compila as regras de fábrica (`data/policy/fabrica.opl`) para dentro do
//! `policyd`, em que uma regra inválida derruba a compilação, e liga o binário
//! com o script de usuário do `ostd`.

use std::path::Path;

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("o cargo define CARGO_MANIFEST_DIR");
    let script = format!("{dir}/../../lib/ostd/user.ld");
    println!("cargo:rerun-if-changed={script}");
    println!("cargo:rustc-link-arg-bin=policyd=-T{script}");
    let rules = Path::new(&dir).join("../../data/policy/fabrica.opl");
    println!("cargo:rerun-if-changed={}", rules.display());
    let text = std::fs::read_to_string(&rules).expect("lê as regras de fábrica");
    let binary = match opl::compile(&text) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{}:{}: {}", rules.display(), e.line, e.reason);
            std::process::exit(1);
        }
    };
    let out = std::env::var("OUT_DIR").expect("o cargo define OUT_DIR");
    std::fs::write(Path::new(&out).join("fabrica.bin"), binary).expect("grava as regras");
}
