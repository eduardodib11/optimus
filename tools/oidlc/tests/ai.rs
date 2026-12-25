//! `idl/optimus/ai.oidl` (T-829): o código em `lib/oai` está em dia com o IDL.

use std::path::Path;

use oidlc::servidor::{formata, gera_cliente, gera_servidor};

#[test]
fn lib_oai_esta_em_dia_com_o_idl() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let le = |p: &str| std::fs::read_to_string(raiz.join(p)).expect(p);
    let file = oidlc::parse(&le("idl/optimus/ai.oidl")).expect("parse");
    assert!(oidlc::analyze(&file).is_empty());
    let servidor = formata(&gera_servidor(&file).expect("servidor"));
    let cliente = formata(&gera_cliente(&file).expect("cliente"));
    // Regerar: `cargo run -p oidlc -- gera-servidor|gera-cliente <idl>`.
    assert!(
        servidor == le("lib/oai/src/servidor.rs"),
        "servidor.rs velho"
    );
    assert!(cliente == le("lib/oai/src/cliente.rs"), "cliente.rs velho");
}
