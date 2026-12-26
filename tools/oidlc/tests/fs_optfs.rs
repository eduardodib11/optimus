//! O contrato de arquivos (ADR 0083; T-814): o servidor do `optfs` e o
//! cliente do `fscli` são o que o compilador gera. O `optfs` serve as três
//! interfaces; o `fscli` só conhece `Directory` e `File`.

use oidlc::ast::Decl;
use oidlc::parser::parse;
use oidlc::servidor::{formata, gera_cliente, gera_servidor};

const FS: &str = include_str!("../../../idl/optimus/fs.oidl");
const SERVIDOR: &str = include_str!("../../../services/optfsd/src/fs_servidor.rs");
const CLIENTE: &str = include_str!("../../../services/fscli/src/fs_cliente.rs");

/// O contrato inteiro, ou sem as ferramentas `Files`, que o `fscli` não usa.
fn arquivo(com_ferramentas: bool) -> oidlc::ast::File {
    let mut file = parse(FS).expect("fs.oidl analisa");
    assert!(oidlc::analyze(&file).is_empty(), "passa na semântica");
    file.decls.retain(|d| {
        let nome = match d {
            Decl::Alias(x) => &x.name,
            Decl::Enum(x) => &x.name,
            Decl::Flags(x) => &x.name,
            Decl::Struct(x) => &x.name,
            Decl::Interface(x) => &x.name,
        };
        com_ferramentas || !nome.name.starts_with("Files")
    });
    file
}

#[test]
fn o_servidor_do_optfs_e_o_gerado() {
    let gerado = formata(&gera_servidor(&arquivo(true)).expect("gera o servidor"));
    assert_eq!(gerado, SERVIDOR);
}

#[test]
fn o_cliente_do_fscli_e_o_gerado() {
    let gerado = formata(&gera_cliente(&arquivo(false)).expect("gera o cliente"));
    assert_eq!(gerado, CLIENTE);
}
