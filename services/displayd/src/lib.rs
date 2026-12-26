//! `displayd` (T-713; ADR 0074): a parte que não toca no kernel, testada no
//! host. O serviço (IPC, mapeamentos e `gpu-hal`) fica no binário.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod compositor;
pub mod cursor;
pub mod entrada;
pub mod faixa;
pub mod modo;
