//! Liga o binário com o script de usuário do `ostd`.

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("o cargo define CARGO_MANIFEST_DIR");
    let script = format!("{dir}/../../lib/ostd/user.ld");
    println!("cargo:rerun-if-changed={script}");
    for bin in ["auditd", "audcli"] {
        println!("cargo:rustc-link-arg-bin={bin}=-T{script}");
    }
}
