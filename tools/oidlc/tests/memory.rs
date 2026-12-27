//! O contrato da memória (ADR 0087; T-848): o servidor do `ai-memory` é o que o
//! compilador gera de `memory.oidl`.

use oidlc::parser::parse;
use oidlc::servidor::{formata, gera_servidor};

const MEMORY: &str = include_str!("../../../idl/optimus/memory.oidl");
const SERVIDOR: &str = include_str!("../../../ai/memory/src/memory_servidor.rs");

#[test]
fn o_servidor_da_memoria_e_o_gerado() {
    let file = parse(MEMORY).expect("memory.oidl analisa");
    assert!(oidlc::analyze(&file).is_empty(), "passa na semântica");
    let gerado = formata(&gera_servidor(&file).expect("gera o servidor"));
    assert_eq!(gerado, SERVIDOR);
}
