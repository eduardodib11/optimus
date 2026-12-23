//! Memória virtual (SDD v1.0, seção 6.4): `vm_map`, `vm_unmap` e
//! [`Mapping`], que dá acesso seguro ao que o processo mapeou no próprio
//! espaço.

use kabi::vm::{PAGE_SIZE, WRITE};
use kabi::{Error, Handle, Syscall};

use crate::cap::raw;
use crate::sys::syscall;

/// `aspace = SELF` em [`map`] e [`unmap`]: o espaço da thread que chama,
/// sem capability (ADR 0039, item 2; o `kabi::vm::SELF`, zero).
/// `vm_protect` ainda exige o handle.
pub const SELF: Handle = Handle::from_raw(0);
const _: () = assert!(kabi::vm::SELF == 0);

/// `vm_map`: mapeia `len` bytes de `object` a partir de `offset` em `va`
/// do espaço `aspace`, com `flags` (`kabi::vm::WRITE` ou `EXEC`). Objeto
/// `LAZY` só com `kabi::vm::LAZY` (ADR 0079): nunca passe a flag para
/// memória que veio de outro processo, que pode tirar as páginas.
///
/// # Errors
///
/// Os do kernel (`AccessDenied` sem `MAP`, `NotSupported` para objeto
/// `LAZY` sem a flag, `InvalidArgument` para faixa
/// desalinhada ou ocupada...).
pub fn map(
    aspace: Handle,
    object: Handle,
    va: u64,
    offset: u64,
    len: u64,
    flags: u64,
) -> Result<(), Error> {
    let args = [raw(aspace), raw(object), va, offset, len, flags];
    syscall(Syscall::VmMap, args).map(drop)
}

/// `vm_unmap`.
///
/// # Errors
///
/// Os do kernel.
pub fn unmap(aspace: Handle, va: u64, len: u64) -> Result<(), Error> {
    syscall(Syscall::VmUnmap, [raw(aspace), va, len, 0, 0, 0]).map(drop)
}

/// Um objeto mapeado no espaço do próprio processo, desmapeado no `Drop`.
///
/// O kernel recusa mapear sobre uma região ocupada, então nenhum outro
/// mapeamento (nem outro `Mapping`) cobre a mesma faixa enquanto este
/// existir. Os empréstimos ([`bytes`](Self::bytes),
/// [`bytes_mut`](Self::bytes_mut)) valem sob duas condições que o kernel
/// não confere: ninguém desmapeia nem protege a faixa por fora (com
/// `vm_unmap`/`vm_protect` crus) e o objeto não está mapeado gravável em
/// outro lugar (outro processo ou outra faixa) enquanto houver empréstimo.
#[derive(Debug)]
pub struct Mapping {
    aspace: Handle,
    va: u64,
    len: u64,
    writable: bool,
}

impl Mapping {
    /// Mapeia os primeiros `len` bytes de `object` em `va` do espaço
    /// `aspace` (o do próprio processo), com `flags`.
    ///
    /// # Errors
    ///
    /// `InvalidArgument` para `len` zero ou desalinhado; os de [`map`].
    pub fn new(
        aspace: Handle,
        object: Handle,
        va: u64,
        len: u64,
        flags: u64,
    ) -> Result<Self, Error> {
        Self::new_at(aspace, object, va, 0, len, flags)
    }

    /// Como [`new`](Self::new), a partir do byte `offset` do objeto.
    ///
    /// # Errors
    ///
    /// Os de [`new`](Self::new).
    pub fn new_at(
        aspace: Handle,
        object: Handle,
        va: u64,
        offset: u64,
        len: u64,
        flags: u64,
    ) -> Result<Self, Error> {
        if len == 0 || !len.is_multiple_of(PAGE_SIZE) || usize::try_from(len).is_err() {
            return Err(Error::InvalidArgument);
        }
        map(aspace, object, va, offset, len, flags)?;
        Ok(Self {
            aspace,
            va,
            len,
            writable: flags & WRITE != 0,
        })
    }

    /// Endereço do início.
    #[must_use]
    pub const fn va(&self) -> u64 {
        self.va
    }

    /// Bytes mapeados (cabe em `usize`, conferido em `new`).
    #[allow(clippy::cast_possible_truncation, reason = "conferido em `new`")]
    pub(crate) const fn size(&self) -> usize {
        self.len as usize
    }

    /// Endereço do início como `usize`.
    #[allow(clippy::cast_possible_truncation, reason = "x86-64: 64 bits")]
    pub(crate) const fn addr(&self) -> usize {
        self.va as usize
    }

    /// Mapeado com escrita.
    pub(crate) const fn writable(&self) -> bool {
        self.writable
    }

    /// Os bytes mapeados.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        crate::arch::mem::bytes(self)
    }

    /// Leitura volátil de 32 bits em `off` (MMIO; T-402); `None` fora da
    /// faixa ou desalinhada.
    #[must_use]
    pub fn read32(&self, off: usize) -> Option<u32> {
        let ok = off.is_multiple_of(4) && off.checked_add(4).is_some_and(|e| e <= self.size());
        ok.then(|| crate::arch::mem::read32(self, off))
    }

    /// Escrita volátil de 32 bits em `off`; `false` fora da faixa,
    /// desalinhada ou sem escrita.
    pub fn write32(&mut self, off: usize, value: u32) -> bool {
        let ok = self.writable
            && off.is_multiple_of(4)
            && off.checked_add(4).is_some_and(|e| e <= self.size());
        if ok {
            crate::arch::mem::write32(self, off, value);
        }
        ok
    }

    /// Leitura volátil de 8 bits em `off`; `None` fora da faixa.
    #[must_use]
    pub fn read8(&self, off: usize) -> Option<u8> {
        (off < self.size()).then(|| crate::arch::mem::read8(self, off))
    }

    /// Leitura volátil de 16 bits em `off`; `None` fora da faixa ou
    /// desalinhada.
    #[must_use]
    pub fn read16(&self, off: usize) -> Option<u16> {
        let ok = off.is_multiple_of(2) && off.checked_add(2).is_some_and(|e| e <= self.size());
        ok.then(|| crate::arch::mem::read16(self, off))
    }

    /// Escrita volátil de 8 bits em `off`; `false` fora da faixa ou sem
    /// escrita.
    pub fn write8(&mut self, off: usize, value: u8) -> bool {
        let ok = self.writable && off < self.size();
        if ok {
            crate::arch::mem::write8(self, off, value);
        }
        ok
    }

    /// Escrita volátil de 16 bits em `off`; `false` fora da faixa,
    /// desalinhada ou sem escrita.
    pub fn write16(&mut self, off: usize, value: u16) -> bool {
        let ok = self.writable
            && off.is_multiple_of(2)
            && off.checked_add(2).is_some_and(|e| e <= self.size());
        if ok {
            crate::arch::mem::write16(self, off, value);
        }
        ok
    }

    /// Os bytes mapeados, para escrita; `None` se o mapeamento não for
    /// gravável.
    #[must_use]
    pub fn bytes_mut(&mut self) -> Option<&mut [u8]> {
        if self.writable {
            Some(crate::arch::mem::bytes_mut(self))
        } else {
            None
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = unmap(self.aspace, self.va, self.len);
    }
}
