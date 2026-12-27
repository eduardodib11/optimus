//! `cargo xtask qualidade [--modelo <nome>]...`: a suíte de qualidade da IA
//! (ADR 0088, item 5; T-864) no host, sobre os modelos baixados. Sem nomes, o
//! de 1 B, que é o da rodada noturna.

use crate::{Result, cargo, modelos, root, status};

const PADRAO: &str = "granite-4.0-1b";

pub fn qualidade(nomes: &[String]) -> Result {
    let nomes = if nomes.is_empty() {
        vec![PADRAO.to_string()]
    } else {
        nomes.to_vec()
    };
    modelos::modelos(&nomes)?;
    for nome in &nomes {
        let gguf = root().join(format!("target/modelos/cache/{nome}.gguf"));
        status(
            cargo()
                .args(["run", "--release", "-p", "qualidade-ia", "--"])
                .arg(gguf),
        )?;
    }
    Ok(())
}
