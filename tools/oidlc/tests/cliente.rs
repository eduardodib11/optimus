//! Cliente gerado (T-345): golden do `hello.oidl` e formas esperadas.

use oidlc::parser::parse;
use oidlc::servidor::{formata, gera_cliente};

const HELLO: &str = include_str!("../../../idl/optimus/hello.oidl");
const GOLDEN: &str = include_str!("golden/gen/hello_cliente.rs");

fn gerado() -> String {
    let file = parse(HELLO).expect("hello.oidl analisa");
    assert!(
        oidlc::analyze(&file).is_empty(),
        "hello.oidl passa na semântica"
    );
    formata(&gera_cliente(&file).expect("gera o cliente"))
}

#[test]
fn hello_gera_o_golden() {
    assert_eq!(gerado(), GOLDEN);
}

#[test]
fn cada_metodo_tem_um_envio_com_rotulo_do_ordinal() {
    let g = gerado();
    // Ordinal 0, 1 e 2 em rótulos de pedido: a parte baixa do rótulo é o ordinal.
    for (nome, ordinal) in [("saudacao", 0), ("ping", 1), ("bye", 2)] {
        assert!(g.contains(&format!("pub fn {nome}(")), "falta {nome}");
        assert!(
            g.contains(&format!("0x0C5F05E3{ordinal:08X}")),
            "rótulo do ordinal {ordinal}"
        );
    }
}

#[test]
fn resposta_separa_ok_de_erro_pelo_tipo_do_rotulo() {
    let g = gerado();
    assert!(g.contains("if rotulo >> 62 == 0"));
    // `ping` cabe em registradores: o erro é a palavra 0 (u8).
    assert!(g.contains("Ok(Err(u8::try_from(w[0]).unwrap_or(u8::MAX)))"));
}

#[test]
fn metodo_que_cabe_em_registradores_nao_passa_por_bytes() {
    let g = gerado();
    // `ping` (seis u64 e resposta Seis) vai por `call_palavras`.
    let ping = g.split("pub fn ping(").nth(1).expect("ping existe");
    let ping = &ping[..ping.find("pub fn bye(").unwrap_or(ping.len())];
    assert!(ping.contains("ostd::ipc::call_palavras("), "{ping}");
    assert!(!ping.contains("codifica_hello_1"), "{ping}");
    // `saudacao` tem string: continua pelo caminho de bytes.
    let saud = g.split("pub fn saudacao(").nth(1).expect("saudacao existe");
    assert!(saud.contains("ostd::ipc::call_corpo("), "{saud}");
}

#[test]
fn handle_na_resposta_le_o_handle_do_buffer() {
    let src = "package optimus.t @1.0;\ninterface I {\n    m() -> result<handle<I>, u8>;\n}\n";
    let file = parse(src).expect("analisa");
    let g = formata(&gera_cliente(&file).expect("gera o cliente"));
    assert!(g.contains("Result<Result<ostd::kabi::Handle, u8>"), "{g}");
    assert!(g.contains("buf.get().caps[0]"), "{g}");
    assert!(g.contains("ostd::ipc::call_corpo("), "{g}");
}

#[test]
fn handle_no_pedido_vai_nas_capabilities() {
    let src = "package optimus.t @1.0;\ninterface I {\n    m(a: handle<I>, n: u32) -> result<(), u8>;\n}\n";
    let file = parse(src).expect("analisa");
    let g = formata(&gera_cliente(&file).expect("gera o cliente"));
    assert!(g.contains("a: ostd::kabi::Handle"), "{g}");
    assert!(g.contains("ostd::ipc::call_corpo_caps("), "{g}");
    assert!(g.contains("&[a]"), "{g}");
}

#[test]
fn handle_no_erro_e_recusado_com_erro() {
    let src = "package optimus.t @1.0;\ninterface I {\n    m() -> result<u8, handle<I>>;\n}\n";
    let file = parse(src).expect("analisa");
    let erros = gera_cliente(&file).expect_err("handle no erro não tem cliente");
    assert!(erros.iter().any(|e| e.msg.contains("handle")), "{erros:?}");
}

#[test]
fn vec_de_bytes_na_resposta_vira_oidl_rt_bytes() {
    let src = "package optimus.t @1.0;\nenum E : u8 { A }\ninterface S { ler(n: u8) -> result<vec<u8, 64>, E>; }\n";
    let file = parse(src).expect("analisa");
    assert!(oidlc::analyze(&file).is_empty());
    let g = formata(&gera_cliente(&file).expect("gera o cliente"));
    assert!(g.contains("Result<oidl_rt::Bytes<64>, E>"), "{g}");
    assert!(g.contains("r.bytes(64)?"));
}

#[test]
fn vec_de_bytes_no_pedido_vai_como_fatia() {
    let src = "package optimus.t @1.0;\nenum E : u8 { A }\ninterface S { por(n: u8, dados: vec<u8, 64>) -> result<u8, E>; }\n";
    let file = parse(src).expect("analisa");
    assert!(oidlc::analyze(&file).is_empty());
    let cliente = formata(&gera_cliente(&file).expect("gera o cliente"));
    assert!(cliente.contains("dados: &[u8]"), "{cliente}");
    // Cabeça de 12 bytes (`n` e o ponteiro) e 64 de cauda, a partir do 16.
    assert!(cliente.contains("let mut pedido = [0u8; 80]"), "{cliente}");
    let servidor = formata(&oidlc::servidor::gera_servidor(&file).expect("gera o servidor"));
    assert!(servidor.contains("dados: &[u8]"), "{servidor}");
    assert!(servidor.contains("r.bytes(64)?"), "{servidor}");
}

#[test]
fn vec_de_outros_tipos_no_pedido_continua_recusado() {
    let src = "package optimus.t @1.0;\nenum E : u8 { A }\ninterface S { por(dados: vec<u32, 4>) -> result<u8, E>; }\n";
    let file = parse(src).expect("analisa");
    assert!(gera_cliente(&file).is_err());
    assert!(oidlc::servidor::gera_servidor(&file).is_err());
}

#[test]
fn vec_de_bytes_dentro_de_struct_ou_apelido_continua_recusado() {
    // O cliente devolveria uma fatia do buffer local dele.
    for ty in [
        "struct R { n: u32, dados: vec<u8, 64> }",
        "type R = vec<u8, 64>;",
    ] {
        let src = format!(
            "package optimus.t @1.0;\nenum E : u8 {{ A }}\n{ty}\ninterface S {{ ler(n: u8) -> result<R, E>; }}\n"
        );
        let file = parse(&src).expect("analisa");
        assert!(gera_cliente(&file).is_err(), "{ty}");
    }
}

#[test]
fn as_chamadas_do_cliente_levam_o_prazo_dele() {
    // Uma por palavras, uma por bytes e uma com capability.
    let src = "package optimus.t @1.0;\nenum E : u8 { A }\ninterface S { a(n: u64) -> result<u64, E>; b(t: string<9>) -> result<u8, E>; c(h: handle<Notification>) -> result<u8, E>; }\n";
    let file = parse(src).expect("analisa");
    let g = formata(&gera_cliente(&file).expect("gera o cliente"));
    assert!(g.contains("pub prazo: u64"), "{g}");
    assert_eq!(g.matches("self.prazo").count(), 3, "{g}");
}
