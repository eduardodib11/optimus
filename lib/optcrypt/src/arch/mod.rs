//! Código dependente de CPU da `optcrypt`: AES-256-GCM com AES-NI e
//! PCLMULQDQ (ADR 0053, item 1; T-534), em blocos `asm!` (ADR 0078, T-734).
//! Único lugar da crate com `unsafe` e com assembly.
//!
//! # Unsafe
//!
//! O teto de usos está em `unsafe-allowlist.toml`. As invariantes:
//!
//! - Os blocos com AES-NI, PCLMULQDQ e SSSE3 só rodam depois de
//!   [`x86_64::supported`] confirmar as extensões por CPUID: `expand` recusa
//!   sem elas, e `tag` e `ctr` só existem com um `Keys`, que só `expand`
//!   cria.
//! - Cada bloco declara como destruídos todos os XMM que escreve e faz uma
//!   operação inteira; os dados entram e saem pela memória, por
//!   empréstimos cujo tamanho o código seguro confere antes do bloco.
//! - Tempo constante: dentro dos blocos não há desvio nem endereço que
//!   dependa de dado secreto; os laços só dependem do tamanho, que é
//!   público.
//! - Ao fim de cada operação pública, `reset` devolve os XMM ao estado
//!   inicial (ADR 0078, item 6), com `XRSTOR` só se o XSAVE estiver ligado.
//!
//! # Alvos soft-float
//!
//! A imagem compila para `x86_64-unknown-none`, soft-float (ADR 0025): o
//! compilador nunca usa os XMM, e só estes blocos os tocam. O mesmo código
//! roda nos testes do host.
#![allow(unsafe_code)]

#[cfg(target_arch = "x86_64")]
pub mod x86_64;
