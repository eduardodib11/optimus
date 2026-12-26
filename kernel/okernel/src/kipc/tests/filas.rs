//! Filas e listas vazias não seguram heap sem cobrança (T-881).
//!
//! Antes da correção, 512 threads que passavam por 11 mil endpoints
//! esgotavam os 98 MiB do heap com 1,3 MiB de cota.

use alloc::sync::Arc;
use alloc::vec::Vec;

use kabi::vm::PAGE_SIZE;
use okernel::cap::MemoryQuota;
use okernel::dma::DmaDomain;
use okernel::ipc::Endpoint;
use okernel::notify::{Notification, Wait};
use okernel::thread::Thread;
use okernel::vm::MemoryObject;

use crate::kcap::root_quota;
use crate::kheap;
use crate::ktest::Outcome;

/// Threads que passam por cada objeto.
const THREADS: usize = 128;
/// Objetos de cada tipo, vivos até o fim.
const OBJECTS: usize = 128;
/// Mapeamentos por domínio de DMA e domínios.
const MAPS: u64 = 500;
const DOMAINS: usize = 8;
/// Folga para slabs e lotes livres dos caches.
const SLABS: u64 = 64 << 10;

/// Roda `fill`, que devolve objetos vivos e já vazios, e confere que o heap
/// cresceu no máximo o que a cota cobrou.
fn heap_pago<T>(
    quota: &Arc<MemoryQuota>,
    what: &str,
    fill: impl FnOnce() -> Result<T, &'static str>,
) -> Outcome {
    let (heap0, used0) = (kheap::usage().1, quota.used());
    let alive = fill()?;
    let heap = kheap::usage().1.saturating_sub(heap0);
    let paid = quota.used() - used0;
    info!("ktest: · {what}: heap +{heap}, cota +{paid}");
    ensure!(heap <= paid + SLABS);
    drop(alive);
    ensure!(quota.used() == used0);
    Ok(())
}

/// Endpoints e notificações por onde muitas threads passaram.
pub fn vazias() -> Outcome {
    let quota = root_quota().ok_or("sem cota raiz")?;
    let platform = okernel::platform::get().ok_or("plataforma")?;
    let mut threads = Vec::with_capacity(THREADS);
    for _ in 0..THREADS {
        let t = Thread::new(&quota, platform).map_err(|_| "thread")?;
        threads.push(Arc::new(t));
    }
    let mut endpoints = Vec::with_capacity(OBJECTS);
    heap_pago(&quota, "endpoints", || {
        for _ in 0..OBJECTS {
            let ep = Endpoint::new(&quota).map_err(|_| "endpoint")?;
            for t in &threads {
                ep.push_sender(t).map_err(|_| "envio")?;
            }
            while ep.pop_sender().is_some() {}
            for t in &threads {
                ep.push_receiver(t).map_err(|_| "recepção")?;
            }
            // Como no prazo e no encerramento: quem sai é achado na fila.
            for t in &threads {
                ensure_removed(ep.remove(t))?;
            }
            endpoints.push(ep);
        }
        Ok(core::mem::take(&mut endpoints))
    })?;
    let mut notifications = Vec::with_capacity(OBJECTS);
    heap_pago(&quota, "notificações", || {
        for _ in 0..OBJECTS {
            let n = Arc::new(Notification::new(&quota).map_err(|_| "notificação")?);
            for t in &threads {
                if n.wait(t) != Ok(Wait::Blocked) {
                    return Err("espera");
                }
            }
            for t in &threads {
                ensure_removed(n.remove(t))?;
            }
            notifications.push(n);
        }
        Ok(core::mem::take(&mut notifications))
    })
}

fn ensure_removed(removed: bool) -> Outcome {
    ensure!(removed);
    Ok(())
}

/// Domínios de DMA que mapearam e desmapearam tudo.
pub fn dominios() -> Outcome {
    let quota = root_quota().ok_or("sem cota raiz")?;
    let platform = okernel::platform::get().ok_or("plataforma")?;
    let page = MemoryObject::new(&quota, PAGE_SIZE, platform).map_err(|_| "objeto")?;
    let page = Arc::new(page);
    let mut domains = Vec::with_capacity(DOMAINS);
    heap_pago(&quota, "domínios de DMA", || {
        for _ in 0..DOMAINS {
            let d = DmaDomain::new(&quota).map_err(|_| "domínio")?;
            for i in 0..MAPS {
                d.map(&page, i * PAGE_SIZE, 0, PAGE_SIZE, false)
                    .map_err(|_| "map")?;
            }
            for i in 0..MAPS {
                d.unmap(i * PAGE_SIZE, PAGE_SIZE).map_err(|_| "unmap")?;
            }
            domains.push(d);
        }
        Ok(core::mem::take(&mut domains))
    })
}
