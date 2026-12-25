//! Quem executa as partes de uma operação.

use alloc::vec::Vec;

use crate::ShapeError;

/// As threads que dividem o cálculo (ADR 0084, item 3). O `oie` do sistema
/// implementa com as dele; [`Serial`] faz tudo na thread que chama.
pub trait Workers {
    /// Em quantas partes dividir cada operação, sempre o mesmo número. Zero
    /// vale um.
    fn count(&self) -> usize;

    /// Chama `f` uma vez para cada trabalho, em qualquer ordem e em qualquer
    /// thread, e só volta quando todos acabaram. Nunca recebe mais trabalhos
    /// que [`Self::count`].
    fn each<T: Send>(&self, jobs: &mut [T], f: impl Fn(&mut T) + Sync);
}

/// Uma thread só, a que chama.
#[derive(Clone, Copy, Debug)]
pub struct Serial;

impl Workers for Serial {
    fn count(&self) -> usize {
        1
    }

    fn each<T: Send>(&self, jobs: &mut [T], f: impl Fn(&mut T) + Sync) {
        jobs.iter_mut().for_each(f);
    }
}

/// Quantos dos `items` cabem a cada trabalho.
pub(crate) fn share(workers: &impl Workers, items: usize) -> usize {
    items.div_ceil(workers.count().max(1)).max(1)
}

/// Distribui os trabalhos e devolve o primeiro erro, se houver.
pub(crate) fn spread<T: Send>(
    workers: &impl Workers,
    jobs: impl Iterator<Item = T>,
    f: impl Fn(&mut T) -> Result<(), ShapeError> + Sync,
) -> Result<(), ShapeError> {
    let mut jobs: Vec<_> = jobs.map(|job| (job, Ok(()))).collect();
    workers.each(&mut jobs, |(job, done)| *done = f(job));
    jobs.into_iter().try_for_each(|(_, done)| done)
}
