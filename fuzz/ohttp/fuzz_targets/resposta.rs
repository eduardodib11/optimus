#![no_main]

//! Resposta HTTP arbitrária: o leitor não pode entrar em pânico, e o
//! resultado não pode depender de onde os pacotes foram cortados. O primeiro
//! byte escolhe o tamanho dos pedaços.

use libfuzzer_sys::fuzz_target;
use ohttp::{Error, Response};

type Lido = Result<(Option<u16>, Vec<u8>), Error>;

fn read(data: &[u8], step: usize) -> Lido {
    let (mut head, mut body) = ([0u8; 1024], [0u8; 512]);
    let mut r = Response::new(&mut head, &mut body);
    let mut done = false;
    for part in data.chunks(step) {
        done = r.push(part)?;
    }
    if !done {
        r.eof()?;
    }
    let _ = (r.header("content-type"), r.header("location"));
    Ok((r.status(), r.body().to_vec()))
}

fuzz_target!(|input: &[u8]| {
    let Some((&step, data)) = input.split_first() else {
        return;
    };
    let whole = read(data, data.len().max(1));
    assert_eq!(read(data, usize::from(step).max(1)), whole);
});
