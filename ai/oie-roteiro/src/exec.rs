//! O `oie-roteiro` do cenário do `ai-exec` (T-841), com `roteiro-exec.txt`.

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

mod servico;

use ostd::rt::Start;

ostd::entry!(main);

fn main(start: Start) -> ! {
    servico::roda(&start, include_str!("../roteiro-exec.txt"))
}
