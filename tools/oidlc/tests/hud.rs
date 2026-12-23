//! O contrato da HUD (ADR 0077) ainda não tem código gerado em uso: ao menos
//! ele tem de passar pelo compilador.

use oidlc::parser::parse;
use oidlc::servidor::{gera_cliente, gera_servidor};

const HUD: &str = include_str!("../../../idl/optimus/hud.oidl");

#[test]
fn hud_compila() {
    let file = parse(HUD).expect("hud.oidl analisa");
    assert!(oidlc::analyze(&file).is_empty(), "passa na semântica");
    gera_cliente(&file).expect("gera o cliente");
    gera_servidor(&file).expect("gera o servidor");
}
