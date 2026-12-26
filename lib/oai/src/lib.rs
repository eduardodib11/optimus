//! O fio dos contratos `optimus.ai` (`idl/optimus/ai.oidl`, T-829).
//!
//! [`servidor`] e [`cliente`] são gerados pelo `oidlc` e valem para todos os
//! processos de IA; o teste `tools/oidlc/tests/ai.rs` exige que estejam em
//! dia com o IDL. [`anel`], [`contexto`] e [`itens`] são o que o IDL não
//! descreve: os registros do fluxo de texto, o contexto do planejador e os
//! itens da memória num `MemoryObject`.

#![no_std]
#![forbid(unsafe_code)]

pub mod anel;
/// Clientes gerados. Só na imagem: chamam o kernel pelo `ostd`.
#[cfg(target_os = "none")]
#[rustfmt::skip]
#[allow(clippy::missing_errors_doc, clippy::must_use_candidate, reason = "código gerado")]
pub mod cliente;
pub mod contexto;
pub mod itens;
/// Servidores gerados.
#[rustfmt::skip]
#[allow(clippy::missing_errors_doc, clippy::must_use_candidate, reason = "código gerado")]
pub mod servidor;
#[cfg(test)]
mod testes;
