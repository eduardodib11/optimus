#![no_main]

//! Um `ai-exec` tomado manda o que quiser: o `policyd` não pode entrar em
//! pânico, o resumo cabe na Faixa, e o que ele autoriza só se resgata com o
//! hash daqueles argumentos.

use catalogo::FERRAMENTAS;
use libfuzzer_sys::fuzz_target;
use policyd::user::User;
use policyd::{Audit, Core, MAX_SUMMARY, Outcome, Record, Step, args_hash, factory};

struct Log;

impl Audit for Log {
    fn record(&mut self, r: &Record<'_>) -> bool {
        assert!(r.summary.chars().count() <= MAX_SUMMARY);
        true
    }
}

fuzz_target!(|data: &[u8]| {
    let [tool, context, count, rest @ ..] = data else {
        return;
    };
    let tool = &FERRAMENTAS[usize::from(*tool) % FERRAMENTAS.len()];
    let Some((labels, args)) = rest.split_at_checked(usize::from(*count % 10)) else {
        return;
    };
    let step = Step {
        caller: 7,
        request: 1,
        tool: tool.nome,
        args,
        labels,
        context: *context,
    };
    let mut core = Core::new(factory());
    match core.authorize(1, &step, 9, &User::NONE, &mut Log) {
        Ok(Outcome::Confirm(9)) => {
            assert!(!core.summary().expect("há o que mostrar").is_empty());
            core.answered(1, Ok(()), &mut Log);
        }
        Ok(Outcome::Granted(9)) => {}
        _ => return,
    }
    let mut other = args_hash(args).expect("todo R2 e R3 tem `auth`");
    if args.len() % 16 == 0 {
        assert!(core.redeem(1, 9, tool.nome, &other, 7, &mut Log));
    } else {
        other[0] ^= 1;
    }
    assert!(!core.redeem(1, 9, tool.nome, &other, 7, &mut Log));
});
