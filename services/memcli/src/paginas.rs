//! O aceite de `mem:pages:` na imagem (T-812; ADR 0082, item 6): o serviço
//! recebe do `svcmgr` a cota de páginas grandes, gasta-a inteira num objeto e
//! usa a primeira e a última página dele. Depois fica parado, para o cenário o
//! matar e conferir que a instância nova recebe a cota de volta.

use core::time::Duration;

use ostd::kabi::vm::WRITE;
use ostd::kabi::{Error, Handle, ObjectType};
use ostd::vm::{Mapping, SELF};

const VA: u64 = 0x40_0000_0000;
/// O que `paginas.toml` pede.
const BYTES: u64 = 200 << 20;

pub fn run(pages: Handle) -> Result<(), &'static str> {
    let create = |bytes| ostd::cap::create(pages, ObjectType::MemoryObject, bytes);
    let object = create(BYTES).map_err(|_| "a cota não cobre o que o manifesto pede")?;
    if create(2 << 20) != Err(Error::QuotaExceeded) {
        return Err("a cota passa do que o manifesto pede");
    }
    let mut map = Mapping::new(SELF, object, VA, BYTES, WRITE).map_err(|_| "vm_map")?;
    let bytes = map.bytes_mut().ok_or("não gravável")?;
    for at in [0, bytes.len() - 1] {
        if bytes[at] != 0 {
            return Err("a página devia chegar zerada");
        }
        bytes[at] = 0xA5;
    }
    ostd::debug::print_fmt(format_args!(
        "memcli: {} MiB em páginas de 2 MiB ok",
        BYTES >> 20
    ));
    loop {
        ostd::time::sleep(Duration::from_secs(1));
    }
}
