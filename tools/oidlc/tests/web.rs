//! `idl/optimus/web.oidl` (T-852): o código gerado em `ai/fetchd` está em dia.

use std::path::Path;

use oidlc::servidor::{formata, gera_cliente, gera_servidor};

#[test]
fn fetchd_esta_em_dia_com_os_idl() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let le = |p: &str| std::fs::read_to_string(raiz.join(p)).expect(p);
    // Regerar: `cargo run -p oidlc -- gera-servidor|gera-cliente <idl>`.
    for (idl, servidor, destino) in [
        ("web", true, "fetchd/src/web_servidor.rs"),
        ("policy", false, "fetchd/src/policy_cliente.rs"),
        ("tls", false, "fetchd/src/tls_cliente.rs"),
    ] {
        let file = oidlc::parse(&le(&format!("idl/optimus/{idl}.oidl"))).expect("parse");
        assert!(oidlc::analyze(&file).is_empty());
        let gerado = if servidor {
            gera_servidor(&file)
        } else {
            gera_cliente(&file)
        };
        let gerado = formata(&gerado.expect("gera"));
        assert!(gerado == le(&format!("ai/{destino}")), "{destino} velho");
    }
}
