//! O que o `cockpit` desenha (T-718; ADR 0041, itens 3 e 4; ADR 0074).
//!
//! Biblioteca sem IPC, testada no host; o `xtask` a liga para desenhar o
//! quadro esperado e compará-lo com a captura do QEMU.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod atalhos;
mod cabine;
pub mod cartao;
pub mod conversa;
pub mod estado;
pub mod fabrica;
pub mod fontes;
pub mod formulario;
pub mod guardado;
pub mod modo;
pub mod modos;
pub mod movimento;
mod nucleo;
mod paineis;
pub mod repouso;
pub mod rolagem;
// O teclado ABNT2 da Faixa: o mesmo mapa, sem levar o `displayd` junto.
#[path = "../../displayd/src/faixa/teclas.rs"]
mod teclas;
