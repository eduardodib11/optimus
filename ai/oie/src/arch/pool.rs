//! A equipe de threads que divide o cálculo (ADR 0084, item 3). Fica em
//! `arch` por ser, com os kernels, o que na crate pede `unsafe`: as threads
//! vivem o processo inteiro e os trabalhos são emprestados de quem chama.
//!
//! # Unsafe
//!
//! Quem chama [`Workers::each`] publica na própria pilha um [`Tarefa`], avança
//! a época e só volta depois que **todas** as threads da equipe confirmaram
//! aquela época, tenham trabalho nela ou não. Assim nenhuma guarda o ponteiro
//! depois da volta, nem começa uma época com a anterior por terminar. O
//! trabalho `i` é da thread `i`, então cada elemento tem uma só.

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

use crate::Workers;

/// Como uma thread espera: o sistema usa as dele, o host, as do `std`.
pub trait Park: Sync {
    /// Dorme enquanto `word` vale `seen`; pode voltar à toa.
    fn wait(&self, word: &AtomicU32, seen: u32);

    /// Acorda quem espera em `word`.
    fn wake(&self, word: &AtomicU32);
}

/// Um `each` em curso, com os tipos apagados.
struct Tarefa {
    call: unsafe fn(*const (), usize),
    ctx: *const (),
}

struct Ctx<'f, T, F> {
    jobs: *mut T,
    len: usize,
    f: &'f F,
}

/// Faz o trabalho `i`, se existe.
///
/// # Safety
///
/// `ctx` aponta para um `Ctx<T, F>` vivo e nenhuma outra thread usa o mesmo
/// `i`.
unsafe fn faz<T: Send, F: Fn(&mut T) + Sync>(ctx: *const (), i: usize) {
    // SAFETY: o `Ctx` vive até todas as threads confirmarem a época.
    let ctx = unsafe { &*ctx.cast::<Ctx<'_, T, F>>() };
    if i < ctx.len {
        // SAFETY: `i` está dentro da fatia emprestada por `each`, e é só
        // desta thread.
        let job = unsafe { &mut *ctx.jobs.add(i) };
        (ctx.f)(job);
    }
}

/// [`faz`] para o tipo de `f`, que não tem nome.
fn faz_de<T: Send, F: Fn(&mut T) + Sync>(_: &F) -> unsafe fn(*const (), usize) {
    faz::<T, F>
}

/// O estado partilhado por quem chama e pelas threads da equipe.
pub struct Crew<P> {
    park: P,
    /// Threads além de quem chama.
    ajudantes: u32,
    epoca: AtomicU32,
    feitos: AtomicU32,
    tarefa: AtomicPtr<Tarefa>,
    ocupada: AtomicBool,
}

impl<P: Park> Crew<P> {
    /// Equipe de `ajudantes` threads além de quem chama. Cada uma tem de
    /// rodar [`Self::serve`] com o próprio número; sem isso `each` não volta.
    pub const fn new(park: P, ajudantes: u32) -> Self {
        Self {
            park,
            ajudantes,
            epoca: AtomicU32::new(0),
            feitos: AtomicU32::new(0),
            tarefa: AtomicPtr::new(core::ptr::null_mut()),
            ocupada: AtomicBool::new(false),
        }
    }

    /// O laço da thread `numero` (de 1 ao número de ajudantes); não volta.
    pub fn serve(&self, numero: u32) -> ! {
        let mut vista = 0;
        loop {
            vista = self.atende(numero, vista);
        }
    }

    /// Espera a época seguinte a `vista` e faz a parte dela.
    fn atende(&self, numero: u32, vista: u32) -> u32 {
        let mut epoca = self.epoca.load(Ordering::Acquire);
        while epoca == vista {
            self.park.wait(&self.epoca, vista);
            epoca = self.epoca.load(Ordering::Acquire);
        }
        let tarefa = self.tarefa.load(Ordering::Acquire);
        // SAFETY: publicada antes da época, e quem a publicou espera esta
        // thread confirmar.
        let tarefa = unsafe { &*tarefa };
        // SAFETY: o número é só desta thread.
        unsafe { (tarefa.call)(tarefa.ctx, numero as usize) };
        self.feitos.fetch_add(1, Ordering::Release);
        self.park.wake(&self.feitos);
        epoca
    }
}

impl<P: Park> Workers for &Crew<P> {
    fn count(&self) -> usize {
        self.ajudantes as usize + 1
    }

    fn each<T: Send>(&self, jobs: &mut [T], f: impl Fn(&mut T) + Sync) {
        // Chamada de dentro de um trabalho, ou de outra thread ao mesmo
        // tempo: faz em série.
        if jobs.len() > self.count() || self.ocupada.swap(true, Ordering::Acquire) {
            jobs.iter_mut().for_each(f);
            return;
        }
        let call = faz_de::<T, _>(&f);
        let ctx = Ctx {
            jobs: jobs.as_mut_ptr(),
            len: jobs.len(),
            f: &f,
        };
        let mut tarefa = Tarefa {
            call,
            ctx: (&raw const ctx).cast(),
        };
        self.feitos.store(0, Ordering::Relaxed);
        self.tarefa.store(&raw mut tarefa, Ordering::Release);
        self.epoca.fetch_add(1, Ordering::Release);
        self.park.wake(&self.epoca);
        // SAFETY: o trabalho 0 é de quem chama.
        unsafe { call(tarefa.ctx, 0) };
        loop {
            let feitos = self.feitos.load(Ordering::Acquire);
            if feitos == self.ajudantes {
                break;
            }
            self.park.wait(&self.feitos, feitos);
        }
        self.ocupada.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;

    use super::*;

    #[derive(Default)]
    struct Host(Mutex<()>, Condvar);

    impl Park for Host {
        fn wait(&self, word: &AtomicU32, seen: u32) {
            let mut guarda = self.0.lock().unwrap();
            while word.load(Ordering::Acquire) == seen {
                guarda = self.1.wait(guarda).unwrap();
            }
        }

        fn wake(&self, _: &AtomicU32) {
            drop(self.0.lock().unwrap());
            self.1.notify_all();
        }
    }

    #[test]
    fn cada_trabalho_roda_uma_vez_na_sua_thread() {
        let crew = Arc::new(Crew::new(Host::default(), 3));
        for n in 1..=3 {
            let crew = Arc::clone(&crew);
            thread::spawn(move || crew.serve(n));
        }
        let workers = &*crew;
        assert_eq!(workers.count(), 4);
        for rodada in 0..500usize {
            let mut jobs = vec![(rodada, None); rodada % 5];
            workers.each(&mut jobs, |(x, onde)| {
                *x += 1;
                *onde = Some(thread::current().id());
            });
            assert!(jobs.iter().all(|j| j.0 == rodada + 1));
            // Com até quatro trabalhos, um por thread.
            let ids: std::collections::HashSet<_> = jobs.iter().filter_map(|j| j.1).collect();
            assert_eq!(ids.len(), if jobs.len() > 4 { 1 } else { jobs.len() });
        }
        // Dentro de um trabalho, em série.
        let mut de_fora = [0u32; 2];
        workers.each(&mut de_fora, |x| {
            let mut de_dentro = [1u32; 3];
            workers.each(&mut de_dentro, |y| *y += 1);
            *x = de_dentro.iter().sum();
        });
        assert_eq!(de_fora, [6, 6]);
    }
}
