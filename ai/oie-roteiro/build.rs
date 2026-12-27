//! Liga os binários do `oie-roteiro` com o script de usuário do `ostd`.

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let script = format!("{dir}/../../lib/ostd/user.ld");
    println!("cargo:rerun-if-changed={script}");
    for bin in [
        "oie-roteiro",
        "oie-roteiro-exec",
        "oie-roteiro-ponta",
        "oie-roteiro-ataque",
    ] {
        println!("cargo:rustc-link-arg-bin={bin}=-T{script}");
    }
}
