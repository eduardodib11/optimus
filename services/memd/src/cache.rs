//! Lado do dono de uma região [`crate::Kind::Cache`] (T-733; ADR 0038, item
//! 6; ADR 0056, item 7): slots do `obcache` num `MemoryObject` `LAZY`. O dono
//! mapeia o objeto, registra-o no `memd` e o `memd` tira as páginas frias sob
//! pressão (`DECOMMIT`). Página tirada volta zerada na próxima falta; o
//! `obcache::BlockCache` nota pela soma e relê o bloco do disco.

use ostd::kabi::vm::{LAZY, PAGE_SIZE, WRITE};
use ostd::kabi::{Error, Handle};
use ostd::mem;
use ostd::vm::{Mapping, SELF};

use obcache::{BLOCK_SIZE, Slots};

// Um slot é uma página: o `memd` leva páginas inteiras.
const _: () = assert!(BLOCK_SIZE as u64 == PAGE_SIZE);

/// `slots` páginas de um objeto `LAZY`, mapeadas em `va`.
pub struct LazySlots {
    object: Handle,
    map: Mapping,
}

impl LazySlots {
    /// Cria o objeto `LAZY` (cobrado só pelas páginas que forem tocadas,
    /// da cota `quota`) e o mapeia gravável em `va`.
    ///
    /// # Errors
    ///
    /// Os de `obj_create` e `vm_map`.
    pub fn new(quota: Handle, va: u64, slots: usize) -> Result<Self, Error> {
        let len = (slots * BLOCK_SIZE) as u64;
        let object = mem::create_lazy(quota, len)?;
        let map = Mapping::new(SELF, object, va, len, WRITE | LAZY)?;
        Ok(Self { object, map })
    }

    /// O objeto, para registrar no `memd` (`manage` com `Kind::Cache`).
    #[must_use]
    pub fn object(&self) -> Handle {
        self.object
    }
}

impl Slots for LazySlots {
    const VOLATILE: bool = true;

    fn page(&mut self, slot: usize) -> &mut [u8; BLOCK_SIZE] {
        let bytes = self.map.bytes_mut().expect("o mapeamento é gravável");
        let page = &mut bytes[slot * BLOCK_SIZE..(slot + 1) * BLOCK_SIZE];
        page.try_into().expect("um slot tem BLOCK_SIZE bytes")
    }

    fn release(&mut self, slot: usize) {
        // `DECOMMIT` de página ausente não faz nada; o erro (objeto
        // destruído) só deixa a página onde está.
        let _ = mem::op(
            self.object,
            ostd::kabi::mem::DECOMMIT,
            (slot * BLOCK_SIZE) as u64,
            PAGE_SIZE,
            0,
        );
    }
}

impl Drop for LazySlots {
    fn drop(&mut self) {
        // O mapeamento (desfeito depois, ao soltar `map`) mantém o objeto
        // vivo até lá.
        let _ = ostd::cap::delete(self.object);
    }
}
