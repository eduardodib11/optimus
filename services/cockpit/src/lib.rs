//! O que o `cockpit` desenha (T-718; ADR 0041, itens 3 e 4; ADR 0074).
//!
//! Biblioteca sem IPC, testada no host; o `xtask` a liga para desenhar o
//! quadro esperado e compará-lo com a captura do QEMU.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod estado;
pub mod repouso;
