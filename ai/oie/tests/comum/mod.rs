//! O que os testes do `oie` no host dividem.

use oie::Workers;

#[path = "../../../../xtask/src/sintetico.rs"]
#[allow(dead_code)]
pub mod sintetico;

/// Uma thread nova por trabalho, para conferir a divisão.
pub struct Threads(pub usize);

impl Workers for Threads {
    fn count(&self) -> usize {
        self.0
    }

    fn each<T: Send>(&self, jobs: &mut [T], f: impl Fn(&mut T) + Sync) {
        assert!(jobs.len() <= self.0);
        std::thread::scope(|s| {
            for job in jobs {
                s.spawn(|| f(job));
            }
        });
    }
}
