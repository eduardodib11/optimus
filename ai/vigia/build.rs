//! Liga os binários do `vigia` com o script de usuário do `ostd`.

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let script = format!("{dir}/../../lib/ostd/user.ld");
    println!("cargo:rerun-if-changed={script}");
    for bin in ["vigia", "vigia-caos"] {
        println!("cargo:rustc-link-arg-bin={bin}=-T{script}");
    }
}
