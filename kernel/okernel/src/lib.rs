//! Lógica portável do Optimus Kernel (`okernel`).
//!
//! Tudo o que não depende do hardware fica nesta biblioteca, que compila para o
//! alvo do kernel (`no_std`) e roda os testes no host (`cargo xtask test unit`).
//! A entrada e o código de arquitetura ficam no binário (`main.rs`).

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod acpi;
pub mod cap;
pub mod console;
pub mod dma;
pub mod fault;
pub mod futex;
pub mod ioport;
pub mod ipc;
pub mod ipi;
pub mod log;
pub mod mm;
pub mod notify;
pub mod platform;
pub mod process;
pub mod rand;
pub mod sched;
pub mod sync;
pub mod sys;
pub mod thread;
pub mod time;
pub mod timer;
pub mod tlb;
pub mod trial;
pub mod vm;
pub(crate) mod waitq;
