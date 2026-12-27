//! O dublê com o roteiro do cenário de ponta a ponta (T-861).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod servico;

use ostd::rt::Start;

ostd::entry!(main);

fn main(start: Start) -> ! {
    servico::roda(&start, include_str!("../roteiro-ponta.txt"))
}
