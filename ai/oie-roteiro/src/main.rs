//! O `oie-roteiro` do cenário de IA, com `roteiro.txt`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod servico;

use ostd::rt::Start;

ostd::entry!(main);

fn main(start: Start) -> ! {
    servico::roda(&start, include_str!("../roteiro.txt"))
}
