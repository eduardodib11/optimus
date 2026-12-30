//! `svcmgr`: o corretor de capabilities (ADR 0034). Criado pelo `root`
//! (T-351), que lhe entrega, nesta ordem em `rdi`, `rsi` e `rdx`:
//!
//! - `rdi`: o endpoint do `root` (badge 1);
//! - `rsi`: o bootfs só de leitura e a cota de partida;
//! - `rdx`: a `DebugLog` do `kernel:debug` e o anel do `kernel:log` (0 se o
//!   `root` não tiver).
//!
//! A resposta do `root` ao anúncio traz, no buffer de IPC, a janela ECAM
//! (`kernel:ecam`) e a cota de dispositivo (`kernel:device`) (T-402).
//!
//! O `svcmgr` não recebe a capability da própria thread (ADR 0034, item 2):
//! ela fecharia o ciclo thread ↔ `CapSpace` da ADR 0029 e prenderia o
//! processo na cota do `root` depois da saída. Para configurar a si mesmo,
//! usa `thread = 0` (ADR 0039, item 3).
//!
//! Ele se anuncia, lê os manifestos do bootfs ([`svcmgr::plan`]) e parte os
//! serviços nível a nível (ADR 0034, itens 6 e 7): `process::load`, entrega
//! das capabilities pelo [`svcmgr::broker::Broker`], `start` com o canal
//! de controle em `rdi` e a cota em `rsi`, e atende `bootstrap` e `ready`
//! no canal de controle. Um nível só começa quando o anterior está todo em
//! `Running`; quem não chega lá em [`READY_NS`] fica fora (o reinício pelo
//! [`svcmgr::supervisor`] vem depois).

#![no_std]
#![no_main]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;
use ostd::ipc::{self, Message};

use ostd::ipc::Buffer;
use ostd::kabi::{Error, Handle, ObjectType, split_handle_pair};
use ostd::process::{self, Spec};
use ostd::rt::Start;
use ostd::vm::{Mapping, SELF};
use osvc::{Method, SvcError};
use svcmgr::broker::{Boot as Desc, Quotas, interface_id};
use svcmgr::plan::Plan;
use svcmgr::supervisor::{Action, Exit, Policy, Supervisor};

ostd::entry!(main);

/// Quanto o `svcmgr` espera a resposta do `root`, em ns.
const CALL_WAIT_NS: u64 = 15_000_000_000;
/// Rótulo do "olá" ao `root` (o `root` aceita só esse rótulo do badge 1).
const LABEL_OLA: u64 = 1;

/// Onde o `svcmgr` mapeia o bootfs.
const BOOTFS_VA: u64 = 0x10_0000_0000;

/// Faixa livre para os mapeamentos temporários do `process::load`.
const SCRATCH_VA: u64 = 0x8000_0000;
/// Prazo para um serviço chamar `ready` depois do `start` (ADR 0034, item 7).
const READY_NS: u64 = 5_000_000_000;
/// Onde fica o buffer de IPC do `svcmgr`.
const BUFFER_VA: u64 = ostd::ipc::DEFAULT_BUFFER_VA;

/// Mapeia o bootfs inteiro (o tamanho está no byte 32 do cabeçalho).
fn map_bootfs(bootfs: Handle) -> Result<Mapping, Error> {
    let len = {
        let head = Mapping::new(SELF, bootfs, BOOTFS_VA, 4096, 0)?;
        let field = head.bytes().get(32..40).ok_or(Error::InvalidArgument)?;
        u64::from_le_bytes(field.try_into().map_err(|_| Error::InvalidArgument)?)
    };
    Mapping::new(SELF, bootfs, BOOTFS_VA, len, 0)
}

/// Lê os manifestos e monta o plano.
fn plan(fs: &obfs::Image<'_>) -> Result<Plan, Error> {
    let entries: Vec<(&str, &[u8])> = fs.entries().map(|e| (e.name, e.data)).collect();
    svcmgr::plan::build(&entries).map_err(|e| {
        ostd::debug::print_fmt(format_args!("svcmgr: plano recusado: {e:?}"));
        Error::InvalidArgument
    })
}

/// Um serviço partido e o descritor dele.
struct Started {
    desc: Desc,
    child: process::Child,
    /// A cota de `mem:pages:`, se o manifesto a pede.
    pages: Option<Handle>,
    /// Recursos de dispositivo que o `devmgr` deu (só num driver): as
    /// cópias do `svcmgr` ficam até o fim da instância.
    devices: Vec<(Handle, u32)>,
}

/// Parte o serviço `id`: carrega, entrega as capabilities e inicia. `pages`
/// é a cota de `mem:pages:`, que em caso de erro continua com quem chama.
#[allow(
    clippy::too_many_arguments,
    reason = "o plano, a origem e o que o filho recebe"
)]
fn spawn(
    plan: &mut Plan,
    fs: &obfs::Image<'_>,
    id: u32,
    boot: &Boot,
    control: Handle,
    devices: Option<&[(Handle, u32)]>,
    reuse: Option<Handle>,
    pages: Option<Handle>,
) -> Result<Started, Error> {
    let m = plan.broker.manifest(id).ok_or(Error::InvalidArgument)?;
    let elf = fs.find(&m.binary).ok_or(Error::InvalidArgument)?;
    let child = process::load_in(
        &Spec {
            elf: elf.data,
            quota: boot.quota,
            quota_bytes: m.quota_bytes(),
            own_aspace: SELF,
            scratch_va: SCRATCH_VA,
            priority: m.priority,
        },
        reuse,
    )?;
    let mut pool: Vec<(&str, Handle)> = Vec::new();
    if boot.log.raw() != 0 {
        pool.push(("debug", boot.log));
    }
    if boot.klog.raw() != 0 {
        pool.push(("log", boot.klog));
    }
    if boot.ecam.raw() != 0 {
        pool.push(("ecam", boot.ecam));
    }
    if boot.device.raw() != 0 {
        pool.push(("device", boot.device));
    }
    if boot.acpi.raw() != 0 {
        pool.push(("acpi", boot.acpi));
    }
    for line in boot.pressure {
        if line.raw() != 0 {
            pool.push(("mem-pressure", line));
        }
    }
    if boot.stats.raw() != 0 {
        pool.push(("stats", boot.stats));
    }
    let kernel = &mut svcmgr::kernel::Kernel;
    let started = deliver_and_start(plan, id, &child, pages, control, &pool, devices, kernel);
    match started {
        Ok(desc) => Ok(Started {
            desc,
            child,
            pages,
            devices: Vec::new(),
        }),
        Err(e) => {
            // Partida que não terminou: sem isto o processo e a cota dele
            // ficariam presos a cada tentativa (T-541).
            discard(child);
            Err(e)
        }
    }
}

/// A cota de `mem:pages:` de `service`, tirada da do `svcmgr` com `SPLIT`
/// (ADR 0082, item 6). `None` se o manifesto não a pede ou se a pede com `?`
/// e a reserva não a cobre.
fn split_pages(
    service: &str,
    need: Option<&oman::Need>,
    boot: &Boot,
) -> Result<Option<Handle>, Error> {
    let Some(need) = need else {
        return Ok(None);
    };
    let split = if boot.pages.raw() == 0 {
        Err(Error::QuotaExceeded)
    } else {
        ostd::cap::create(boot.pages, ObjectType::MemoryQuota, need.value)
    };
    split.map(Some).or_else(|e| {
        ostd::debug::print_fmt(format_args!(
            "svcmgr: {service}: sem {} MiB em páginas de 2 MiB",
            need.value >> 20
        ));
        if need.optional { Ok(None) } else { Err(e) }
    })
}

/// Fica com o perfil de páginas grandes mais alto que a reserva cobre (ADR
/// 0097, item 2). Quem responde se cabe é o próprio kernel: um `SPLIT` do
/// tamanho da soma, desfeito em seguida.
fn choose_profile(plan: &mut Plan, pages: Handle) {
    let (profile, bytes) = plan.broker.choose_profile(|bytes| {
        pages.raw() != 0
            && ostd::cap::create(pages, ObjectType::MemoryQuota, bytes)
                .map(|probe| drop_quota(Some(probe)))
                .is_ok()
    });
    ostd::debug::print_fmt(format_args!(
        "svcmgr: perfil {} em páginas de 2 MiB: {} MiB",
        profile.label(),
        bytes >> 20
    ));
}

fn drop_quota(quota: Option<Handle>) {
    if let Some(h) = quota {
        let _ = ostd::cap::delete(h);
    }
}

/// Apaga um filho que não chegou a `Running`.
fn discard(child: process::Child) {
    let _ = ostd::cap::destroy(child.cspace);
    for h in [child.thread, child.aspace, child.cspace, child.quota] {
        if h.raw() != 0 {
            let _ = ostd::cap::delete(h);
        }
    }
}

/// Entrega as capabilities a `child` e o inicia.
#[allow(
    clippy::too_many_arguments,
    reason = "o `deliver` do corretor mais o filho"
)]
fn deliver_and_start(
    plan: &mut Plan,
    id: u32,
    child: &process::Child,
    pages: Option<Handle>,
    control: Handle,
    pool: &[(&str, Handle)],
    devices: Option<&[(Handle, u32)]>,
    kernel: &mut svcmgr::kernel::Kernel,
) -> Result<svcmgr::broker::Boot, Error> {
    let cs = child.cspace;
    let quotas = Quotas {
        common: child.quota,
        pages,
    };
    let delivered = match devices {
        Some(d) => plan
            .broker
            .deliver_driver(id, cs, control, quotas, pool, d, kernel),
        None => plan.broker.deliver(id, cs, control, quotas, pool, kernel),
    };
    let desc = delivered.map_err(|e| {
        ostd::debug::print_fmt(format_args!("svcmgr: entrega recusada: {e:?}"));
        Error::InvalidArgument
    })?;
    let find = |kind: u8, index: u16| {
        desc.caps
            .iter()
            .find(|c| c.kind == kind && c.index == index)
            .map_or(0, |c| u64::from(c.handle))
    };
    let args = [
        find(osvc::KIND_CONTROL, 0),
        find(osvc::KIND_MEM, osvc::QUOTA_INDEX),
        0,
    ];
    child.start(args)?;
    Ok(desc)
}

/// Supervisão a mais depois de `svcmgr.mata` (T-541), em ns.
const MATA_EXTRA_NS: u64 = 6_000_000_000;

/// Interface que não existe: o `connect` nela é o aviso do `drvcli` de que
/// já gravou o primeiro commit (`svcmgr.mata` com `escrita`).
const AVISO_ESCRITA: &str = "optimus.test.Escrita";

/// Quanto `svcmgr.mata` com `escrita` espera o aviso: folgado, porque o
/// cliente leva mais de 1 min para começar sob TCG carregado (o teto do
/// cenário é o do `xtask`).
const AVISO_NS: u64 = 300_000_000_000;

/// Quanto `svcmgr.mata` espera o alvo voltar. Mais que [`READY_NS`]: o teste
/// é de recuperação, não de tempo, e sob carga o reinício passa de 5 s.
const MATA_VOLTA_NS: u64 = 30_000_000_000;

/// Quanto o desligamento espera um serviço sair sozinho depois de perder o
/// endpoint, antes de apagá-lo (T-612).
const SHUTDOWN_GRACE_NS: u64 = 50_000_000;
/// Espera final, somada para todos, antes de destruir quem não saiu (T-740).
const STRAGGLER_GRACE_NS: u64 = 500_000_000;

/// Espera entre duas tentativas de reiniciar um serviço que não partiu.
const RETRY_NS: u64 = 250_000_000;

/// Quanto o laço espera por mensagem antes de olhar as mortes, em ns.
const TICK_NS: u64 = 20_000_000;
/// Janela de supervisão do M3: quanto o `svcmgr` supervisiona depois da
/// partida antes do desligamento ordenado. Até existir quem peça o
/// desligamento (M4), é ela que devolve a cota ao `root` nos testes. Os
/// drivers partem pelo `devmgr` já dentro dela; 3 s dão folga ao boot lento
/// do TCG com IOMMU (o `ps2mouse` ficava pronto no fim de 1 s). Passou a 6 s
/// com o `OptFS` no `drvcli` (T-522), cujos 35 pedidos de bloco rodam dentro
/// dela. Num boot por slot não há janela: o `svcmgr` supervisiona sem fim
/// (ADR 0057, item 12).
const SUPERVISE_NS: u64 = 6_000_000_000;

/// O `svcmgr` em execução: plano, canal de controle e instâncias vivas.
struct Svcmgr<'a> {
    plan: Plan,
    fs: obfs::Image<'a>,
    boot: Boot,
    control: Handle,
    reply: Handle,
    deaths: Handle,
    buffer: Buffer,
    sup: Supervisor,
    live: Vec<Option<Started>>,
    /// Mortes que o próprio `svcmgr` causou (teste de caos).
    induced: Vec<u32>,
    /// Drivers parados por falta de DMA, para o `health` (T-819).
    dma_faults: u32,
    /// O cliente do teste de caos avisou que está gravando.
    escrevendo: bool,
    /// Recursos dos drivers que morreram sozinhos, guardados para o reinício
    /// (ADR 0067, item 3); `driver_stop` e o desligamento os apagam.
    kept: Vec<(u32, Vec<(Handle, u32)>)>,
    /// A cota do filho que morreu sozinho e vai voltar: o reinício a
    /// reaproveita, pois objetos do morto que outro processo ainda segura
    /// (anéis que o cliente ou o `netd` mapeiam) a prendem (T-732).
    kept_quota: Vec<(u32, Handle)>,
    /// O mesmo para a cota de `mem:pages:`, que os pesos de um modelo
    /// prendem. Só sai daqui quando o serviço parte: uma tentativa que falha
    /// não a perde (T-812).
    kept_pages: Vec<(u32, Handle)>,
    /// Quem não partiu porque a reserva de páginas grandes não cobre o que
    /// pede, e quem depende dele.
    without_pages: Vec<u32>,
    /// `CapSpace`s de quem não saiu no prazo do desligamento.
    stragglers: Vec<Handle>,
    /// Recursos que o `devmgr` deu a cada driver, até o `driver_start`.
    pending: Vec<(u32, Vec<(Handle, u32)>)>,
}

/// Teto de recursos de dispositivo de um driver.
const MAX_DEVICE_CAPS: usize = 16;

/// O erro do corretor no fio.
const fn wire(e: svcmgr::broker::SvcError) -> SvcError {
    use svcmgr::broker::SvcError as B;
    match e {
        B::NotInManifest => SvcError::NotInManifest,
        B::NotRunning => SvcError::NotRunning,
        B::VersionTooOld => SvcError::VersionTooOld,
        B::Busy => SvcError::Busy,
    }
}

/// Encerra o processo inteiro de `cspace` (`cap_delete` com `DESTROY` numa
/// cópia do `CapSpace`; ADR 0035, item 4): todas as threads morrem como
/// `Killed`, inclusive as que esperam sem prazo (a segunda thread do
/// `devmgr`, ADR 0055, item 6), e a capability original fica para ler o
/// registro de morte.
fn kill(cspace: Handle) -> Result<(), Error> {
    let copy = ostd::cap::mint(cspace, ostd::kabi::Rights::DESTROY, 0, None)?;
    ostd::cap::destroy(copy).inspect_err(|_| {
        let _ = ostd::cap::delete(copy);
    })
}

/// Apaga as cópias dos recursos de um driver.
fn delete_all(resources: &[(Handle, u32)]) {
    for &(h, _) in resources {
        let _ = ostd::cap::delete(h);
    }
}

fn name(plan: &Plan, id: u32) -> &str {
    plan.broker.manifest(id).map_or("?", |m| m.name.as_str())
}

impl Svcmgr<'_> {
    /// Parte `id` e liga a morte do processo ao bit dele em `deaths`.
    fn launch(&mut self, id: u32) -> bool {
        // Driver que morreu sozinho: parte de novo com os mesmos recursos.
        let reuse = self.take_quota(id);
        if let Some(i) = self.kept.iter().position(|(d, _)| *d == id) {
            let (_, res) = self.kept.swap_remove(i);
            return self.launch_with(id, Some(&res), reuse);
        }
        self.launch_with(id, None, reuse)
    }

    fn take_quota(&mut self, id: u32) -> Option<Handle> {
        let i = self.kept_quota.iter().position(|(d, _)| *d == id)?;
        Some(self.kept_quota.swap_remove(i).1)
    }

    fn take_pages(&mut self, id: u32) -> Option<Handle> {
        let i = self.kept_pages.iter().position(|(d, _)| *d == id)?;
        Some(self.kept_pages.swap_remove(i).1)
    }

    /// [`spawn`] com a cota de `mem:pages:`: a guardada, se houver, ou uma
    /// nova da reserva. Se o serviço não parte, a guardada volta para a
    /// lista e a nova se apaga.
    fn spawn_with_pages(
        &mut self,
        id: u32,
        devices: Option<&[(Handle, u32)]>,
        reuse: Option<Handle>,
    ) -> Result<Started, Error> {
        let kept = self.take_pages(id);
        let pages = if kept.is_some() {
            kept
        } else {
            let need = self.plan.broker.pages(id);
            match split_pages(name(&self.plan, id), need, &self.boot) {
                Ok(pages) => pages,
                Err(e) => {
                    self.without_pages.push(id);
                    drop_quota(reuse);
                    return Err(e);
                }
            }
        };
        let started = spawn(
            &mut self.plan,
            &self.fs,
            id,
            &self.boot,
            self.control,
            devices,
            reuse,
            pages,
        );
        if started.is_err() {
            match kept {
                Some(h) => self.kept_pages.push((id, h)),
                None => drop_quota(pages),
            }
        }
        started
    }

    /// Como [`Svcmgr::launch`]; um driver leva os recursos `devices`, que
    /// ficam com a instância (ou são apagados se ela não partir).
    fn launch_with(
        &mut self,
        id: u32,
        devices: Option<&[(Handle, u32)]>,
        reuse: Option<Handle>,
    ) -> bool {
        let r = self.spawn_with_pages(id, devices, reuse);
        let handles: Vec<(Handle, u32)> = devices.unwrap_or(&[]).to_vec();
        match r {
            Ok(mut s) => {
                s.devices = handles;
                let bit = 1u64 << (id % 64);
                if let Err(e) = ostd::cap::bind_notify(s.child.cspace, self.deaths, bit) {
                    ostd::debug::print_fmt(format_args!("svcmgr: sem aviso de morte: {e:?}"));
                }
                self.sup.started(id, ostd::time::now_ns());
                if let Some(slot) = usize::try_from(id).ok().and_then(|i| self.live.get_mut(i)) {
                    *slot = Some(s);
                }
                true
            }
            Err(e) => {
                let n = name(&self.plan, id);
                ostd::debug::print_fmt(format_args!("svcmgr: {n} não partiu: {e:?}"));
                for (h, _) in handles {
                    let _ = ostd::cap::delete(h);
                }
                false
            }
        }
    }

    fn started(&self, id: u32) -> Option<&Started> {
        self.live.get(usize::try_from(id).ok()?)?.as_ref()
    }

    /// Fim da instância de `id` (item 9): revoga os endpoints e apaga o
    /// processo.
    fn retire(&mut self, id: u32) {
        let _ = self.retire_keep(id, false, 0);
    }

    /// Como [`Svcmgr::retire`], dando ao serviço até `SHUTDOWN_GRACE_NS`
    /// para sair sozinho depois de perder o endpoint (ele registra a linha
    /// de encerramento; sem a espera o processo era apagado antes de
    /// escrevê-la, e o desligamento do kernel podia vir antes, T-612).
    fn retire_graceful(&mut self, id: u32) {
        let _ = self.retire_keep(id, false, SHUTDOWN_GRACE_NS);
    }

    /// Como [`Svcmgr::retire`]; com `keep` devolve as cotas do filho em vez
    /// de apagá-las.
    fn retire_keep(&mut self, id: u32, keep: bool, grace_ns: u64) -> Option<Quotas> {
        let s = usize::try_from(id)
            .ok()
            .and_then(|i| self.live.get_mut(i))
            .and_then(Option::take)?;
        let _ = ostd::cap::bind_notify(s.child.cspace, self.deaths, 0);
        let _ = svcmgr::supervisor::revoke_instance(
            &mut self.plan.broker,
            id,
            &mut svcmgr::kernel::Kernel,
        );
        if grace_ns != 0 {
            let until = ostd::time::now_ns().saturating_add(grace_ns);
            while ostd::time::now_ns() < until {
                if matches!(ostd::cap::death(s.child.cspace), Ok(Some(_)) | Err(_)) {
                    break;
                }
                ostd::thread::yield_now();
            }
        }
        for &(h, _) in &s.devices {
            let _ = ostd::cap::delete(h);
        }
        // Recursos que um `devmgr` morto deu e não chegou a partir: sem soltá-
        // los, o domínio de DMA segue vivo e o `devmgr` seguinte pensa que o
        // dispositivo tem driver (T-856).
        if self.plan.broker.is_device_manager(id) {
            for (_, res) in core::mem::take(&mut self.pending) {
                delete_all(&res);
            }
        }
        let mut c = s.child;
        // Quem não saiu no prazo fica para o fim do desligamento, que ainda
        // lhe dá tempo antes de o destruir.
        if grace_ns != 0 && matches!(ostd::cap::death(c.cspace), Ok(None)) {
            self.stragglers.push(c.cspace);
            c.cspace = Handle::from_raw(0);
        }
        for h in [c.thread, c.aspace, c.cspace] {
            if h.raw() != 0 {
                let _ = ostd::cap::delete(h);
            }
        }
        if keep && c.quota.raw() != 0 {
            return Some(Quotas {
                common: c.quota,
                pages: s.pages,
            });
        }
        if c.quota.raw() != 0 {
            let _ = ostd::cap::delete(c.quota);
        }
        drop_quota(s.pages);
        None
    }

    /// Olha as mortes sinalizadas e decide cada uma; parte os reinícios
    /// vencidos.
    fn reap(&mut self) {
        let bits = ostd::cap::ntfy_poll(self.deaths).unwrap_or(0);
        let ids: Vec<u32> = (0..self.live.len())
            .filter_map(|i| u32::try_from(i).ok())
            .filter(|&id| bits & (1u64 << (id % 64)) != 0)
            .collect();
        for id in ids {
            let Some(s) = self.started(id) else { continue };
            let Ok(Some(d)) = ostd::cap::death(s.child.cspace) else {
                continue;
            };
            let exit = if d.cause == ostd::kabi::exit::CAUSE_EXITED && d.code == 0 {
                Exit::Clean
            } else {
                Exit::Failed
            };
            // Um driver que morreu sozinho guarda os recursos para o reinício.
            let kept = self.live[id as usize]
                .as_mut()
                .map(|s| core::mem::take(&mut s.devices));
            let quota = self.retire_keep(id, true, 0);
            if let Some(k) = kept.filter(|k| !k.is_empty()) {
                self.kept.retain(|(d, _)| *d != id);
                self.kept.push((id, k));
            }
            if let Some(q) = quota {
                self.kept_quota.retain(|(d, _)| *d != id);
                self.kept_quota.push((id, q.common));
                self.kept_pages.extend(q.pages.map(|h| (id, h)));
            }
            let now = ostd::time::now_ns();
            let n = name(&self.plan, id);
            if let Some(i) = self.induced.iter().position(|&x| x == id) {
                self.induced.swap_remove(i);
                self.sup.induced(id, now);
                continue;
            }
            match self.sup.exited(id, exit, now) {
                Action::Restart { backoff_ns, .. } => ostd::debug::print_fmt(format_args!(
                    "svcmgr: {n} morreu ({exit:?}); volta em {} ms",
                    backoff_ns / 1_000_000
                )),
                Action::Stop => {
                    ostd::debug::print_fmt(format_args!("svcmgr: {n} terminou ({exit:?})"));
                    self.abandon(id);
                }
                Action::Alert { failures } => {
                    ostd::debug::print_fmt(format_args!(
                        "svcmgr: error: {n} falhou {failures} vezes em 1 min; fica Failed"
                    ));
                    self.abandon(id);
                }
            }
        }
        for id in self.sup.due(ostd::time::now_ns()) {
            if self.launch(id) {
                let n = name(&self.plan, id);
                ostd::debug::print_fmt(format_args!("svcmgr: {n} reiniciado"));
            } else {
                // Sem recuo, a falha repetiria a cada volta do laço.
                self.sup
                    .induced(id, ostd::time::now_ns().saturating_add(RETRY_NS));
            }
        }
    }

    /// Quem não volta devolve já a cota e, se é driver, os recursos do
    /// dispositivo: o domínio de DMA morre com eles (T-856).
    fn abandon(&mut self, id: u32) {
        if let Some(i) = self.kept.iter().position(|(d, _)| *d == id) {
            delete_all(&self.kept.swap_remove(i).1);
        }
        drop_quota(self.take_quota(id));
        drop_quota(self.take_pages(id));
    }

    /// Resposta de `bootstrap`: o descritor de `id`.
    fn boot_answer(&self, id: u32, body: &mut [u8]) -> (u64, usize) {
        let Some(s) = self.started(id) else {
            return (osvc::REPLY_ERR, 0);
        };
        let caps: Vec<osvc::CapDesc> = s
            .desc
            .caps
            .iter()
            .map(|c| osvc::CapDesc {
                kind: c.kind,
                index: c.index,
                handle: c.handle,
                name_hash: c.name_hash,
            })
            .collect();
        match osvc::encode_boot(&caps, s.desc.generation, body) {
            Ok(n) => (osvc::REPLY_OK, n),
            Err(_) => (osvc::REPLY_ERR, 0),
        }
    }

    /// `driver_give(id, names)`: guarda os recursos que chegaram com a
    /// mensagem para o driver `id`. Só o `devmgr`, e só para um driver
    /// parado; o que for recusado é apagado.
    fn driver_give(&mut self, caller: u32, req: &[u8], got: &[Handle]) -> Result<(), SvcError> {
        let mut names = [0u32; osvc::MAX_MSG_CAPS];
        let (id, n) =
            osvc::decode_driver_give(req, &mut names).map_err(|_| SvcError::NotInManifest)?;
        if n != got.len() || !self.may_drive(caller, id) {
            return Err(SvcError::NotInManifest);
        }
        let i = if let Some(i) = self.pending.iter().position(|p| p.0 == id) {
            i
        } else {
            self.pending.push((id, Vec::new()));
            self.pending.len() - 1
        };
        let list = &mut self.pending[i].1;
        if list.len() + n > MAX_DEVICE_CAPS {
            return Err(SvcError::Busy);
        }
        list.extend(got.iter().copied().zip(names));
        Ok(())
    }

    /// `driver_start(id)`: parte o driver com os recursos guardados.
    fn driver_start(&mut self, caller: u32, id: u32) -> Result<(), SvcError> {
        if !self.may_drive(caller, id) {
            return Err(SvcError::NotInManifest);
        }
        let devices = match self.pending.iter().position(|p| p.0 == id) {
            Some(i) => self.pending.swap_remove(i).1,
            None => Vec::new(),
        };
        if self.launch_with(id, Some(&devices), None) {
            Ok(())
        } else {
            Err(SvcError::Busy)
        }
    }

    /// `driver_stop(id)` (ADR 0051, item 3): mata o driver em `Running` e
    /// apaga os recursos dele já, sem reinício (quem o parte de novo é o
    /// `devmgr`, com recursos novos).
    fn driver_stop(&mut self, caller: u32, id: u32) -> Result<(), SvcError> {
        if !self.plan.broker.is_device_manager(caller) || !self.plan.drivers.contains(&id) {
            return Err(SvcError::NotInManifest);
        }
        // O `devmgr` só para um driver quando ele faz DMA fora do domínio. A
        // falta conta mesmo que ele já tenha morrido.
        self.dma_faults = self.dma_faults.saturating_add(1);
        let cspace = self
            .started(id)
            .map(|s| s.child.cspace)
            .ok_or(SvcError::NotRunning)?;
        if kill(cspace).is_err() {
            return Err(SvcError::Busy);
        }
        self.retire(id);
        let n = name(&self.plan, id);
        ostd::debug::print_fmt(format_args!("svcmgr: {n} parado pelo devmgr"));
        // Morte limpa: a política do driver não o parte sozinho.
        let _ = self.sup.exited(id, Exit::Clean, ostd::time::now_ns());
        Ok(())
    }

    /// Os métodos do `devmgr` (1.1 a 1.3); devolve a resposta e se os
    /// recursos que chegaram ficaram guardados.
    fn serve_driver(
        &mut self,
        id: u32,
        m: Method,
        req: &[u8],
        got: &[Handle],
        body: &mut [u8],
    ) -> ((u64, usize), bool) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        match m {
            Method::Driver => match osvc::decode_driver(req) {
                Ok(index) => (self.driver_answer(id, index, body), false),
                Err(_) => ((osvc::REPLY_BAD_MESSAGE, 0), false),
            },
            Method::DriverGive => match self.driver_give(id, req, got) {
                Ok(()) => ((osvc::REPLY_OK, 0), true),
                Err(e) => (err(e, body), false),
            },
            Method::DriverStart => match osvc::decode_driver_start(req) {
                Ok(driver) => match self.driver_start(id, driver) {
                    Ok(()) => ((osvc::REPLY_OK, 0), false),
                    Err(e) => (err(e, body), false),
                },
                Err(_) => ((osvc::REPLY_BAD_MESSAGE, 0), false),
            },
            Method::DriverStop => match osvc::decode_driver_stop(req) {
                Ok(driver) => match self.driver_stop(id, driver) {
                    Ok(()) => ((osvc::REPLY_OK, 0), false),
                    Err(e) => (err(e, body), false),
                },
                Err(_) => ((osvc::REPLY_BAD_MESSAGE, 0), false),
            },
            _ => ((osvc::REPLY_UNKNOWN_METHOD, 0), false),
        }
    }

    /// `caller` é o `devmgr` e `id` é um driver parado.
    fn may_drive(&self, caller: u32, id: u32) -> bool {
        self.plan.broker.is_device_manager(caller)
            && self.plan.drivers.contains(&id)
            && self.started(id).is_none()
    }

    /// Resposta de `net_policy(who)`: só o `netd` lê a política dos clientes.
    /// Sem a necessidade `net:access:` o texto é vazio: o `netd` entende
    /// como "sem política" e nega tudo (ADR 0068).
    fn policy_answer(&self, id: u32, req: &[u8], body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        let Ok(who) = osvc::decode_name_of(req) else {
            return (osvc::REPLY_BAD_MESSAGE, 0);
        };
        if !self.plan.broker.is_net_server(id) {
            return err(SvcError::NotInManifest, body);
        }
        let text = self.plan.broker.net_policy(who).unwrap_or("");
        match osvc::encode_policy(text, body) {
            Ok(n) => (osvc::REPLY_OK, n),
            Err(_) => err(SvcError::Busy, body),
        }
    }

    /// Resposta de `folder(badge)`: só o `optfs` pergunta de que pasta é um
    /// badge (ADR 0083, item 2).
    fn folder_answer(&self, id: u32, req: &[u8], body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        let Ok(badge) = osvc::decode_folder_request(req) else {
            return (osvc::REPLY_BAD_MESSAGE, 0);
        };
        let folder = self.plan.broker.folder(badge);
        let (Some(f), true) = (folder, self.plan.broker.is_file_server(id)) else {
            return err(SvcError::NotInManifest, body);
        };
        match osvc::encode_folder(f.write, f.path, body) {
            Ok(n) => (osvc::REPLY_OK, n),
            Err(_) => err(SvcError::Busy, body),
        }
    }

    /// Resposta de `net_dns()`: só o `netd` lê o `netd.dns` do bootfs (T-730;
    /// ADR 0076, item 7). Sem o arquivo o texto é vazio: o `netd` fica com o
    /// padrão (sem servidor `DoT`, `claro=nega`).
    fn dns_answer(&self, id: u32, body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        if !self.plan.broker.is_net_server(id) {
            return err(SvcError::NotInManifest, body);
        }
        let text = self
            .fs
            .find("netd.dns")
            .and_then(|e| core::str::from_utf8(e.data).ok())
            .unwrap_or("");
        match osvc::encode_policy(text, body) {
            Ok(n) => (osvc::REPLY_OK, n),
            Err(_) => err(SvcError::Busy, body),
        }
    }

    /// Resposta de `health()`: só o `statd` (T-819; ADR 0089, item 3).
    fn health_answer(&self, id: u32, body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        if !self.plan.broker.is_status_server(id) {
            return err(SvcError::NotInManifest, body);
        }
        let health = osvc::Health {
            restarted: self.sup.restarted(),
            dma_faults: self.dma_faults,
        };
        match osvc::encode_health(health, body) {
            Ok(n) => (osvc::REPLY_OK, n),
            Err(_) => err(SvcError::Busy, body),
        }
    }

    /// Resposta de `instance(who)`: o `netd` pergunta se o cliente dos
    /// sockets abertos ainda vive (ADR 0068, item 6), o `memd`, se o dono
    /// das regiões registradas vive (T-855), e o `oie`, se o dono de uma
    /// sessão vive (T-827).
    fn instance_answer(&self, id: u32, req: &[u8], body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        let Ok(who) = osvc::decode_name_of(req) else {
            return (osvc::REPLY_BAD_MESSAGE, 0);
        };
        let broker = &self.plan.broker;
        if !(broker.is_net_server(id) || broker.is_memory_server(id) || broker.is_infer_server(id))
        {
            return err(SvcError::NotInManifest, body);
        }
        // A geração é a metade alta do badge; serviço não partido (morto ou
        // ainda sem partir) responde 0.
        let generation = self
            .started(who)
            .and_then(|_| self.plan.broker.badge_of(who))
            .map_or(0, |b| u16::try_from(b >> 32).unwrap_or(0));
        match osvc::encode_instance(generation, body) {
            Ok(n) => (osvc::REPLY_OK, n),
            Err(_) => err(SvcError::Busy, body),
        }
    }

    /// `fault_denied`: o `memd` conta que negou uma falta (T-921). Só registra;
    /// a thread que faltou já foi encerrada pela resposta do `memd`.
    fn fault_answer(&self, id: u32, req: &[u8], body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        let Ok((who, reason, address)) = osvc::decode_fault(req) else {
            return (osvc::REPLY_BAD_MESSAGE, 0);
        };
        if !self.plan.broker.is_memory_server(id) {
            return err(SvcError::NotInManifest, body);
        }
        let n = name(&self.plan, who);
        ostd::debug::print_fmt(format_args!(
            "svcmgr: memd negou uma falta de {n} (id {who}): {reason:?} em {address:#x}"
        ));
        (osvc::REPLY_OK, 0)
    }

    /// Resposta de `driver(index)`: só o `devmgr` lê a lista de drivers.
    fn driver_answer(&self, id: u32, index: u16, body: &mut [u8]) -> (u64, usize) {
        let err = |e, body: &mut [u8]| (osvc::REPLY_ERR, osvc::encode_error(e, body).unwrap_or(0));
        let drivers = &self.plan.drivers;
        let found = drivers
            .get(usize::from(index))
            .and_then(|&d| Some((d, self.plan.broker.manifest(d)?)));
        let (Some((driver, m)), true) = (found, self.plan.broker.is_device_manager(id)) else {
            return err(SvcError::NotInManifest, body);
        };
        let rules: Vec<&str> = m
            .needs
            .iter()
            .filter(|n| n.kind == oman::NeedKind::Dev)
            .map(|n| n.name.as_str())
            .collect();
        let total = u16::try_from(drivers.len()).unwrap_or(u16::MAX);
        let encoded = osvc::DriverInfo::new(driver, total, &m.name, &rules)
            .and_then(|info| osvc::encode_driver_info(&info, body).ok());
        match encoded {
            Some(n) => (osvc::REPLY_OK, n),
            None => err(SvcError::Busy, body),
        }
    }

    /// Responde pelo `Reply` (com a capability de um `connect`, se houver)
    /// e apaga as capabilities recebidas que não ficaram guardadas.
    fn respond(
        &mut self,
        answer: (u64, usize),
        body: &[u8],
        cap: Option<Handle>,
        drop: Vec<Handle>,
    ) {
        for h in drop {
            let _ = ostd::cap::delete(h);
        }
        match cap {
            Some(h) => {
                let mut msg = Message::new(answer.0, &[]);
                msg.info.caps = 1;
                self.buffer.get().caps[0] = h.raw();
                let _ = ipc::send(self.reply, &msg, 0);
                let _ = ostd::cap::delete(h);
            }
            None => {
                let _ = ipc::responde_corpo(
                    self.reply,
                    &mut self.buffer,
                    answer.0,
                    &body[..answer.1],
                    0,
                );
            }
        }
    }

    /// Atende uma mensagem do canal de controle (ou nada, até `until`).
    /// Devolve o id que chamou `ready`, se foi isso.
    fn serve_one(&mut self, until: u64) -> Option<u32> {
        let mut body = [0u8; osvc::MAX_REPLY_BYTES];
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let tick = ostd::time::now_ns().saturating_add(TICK_NS);
        let deadline = match self.sup.next_due() {
            Some(at) => until.min(tick).min(at),
            None => until.min(tick),
        };
        let r = ipc::recv_corpo(
            self.control,
            self.reply,
            &mut self.buffer,
            &mut req,
            deadline,
        );
        let Ok(r) = r else {
            self.reap();
            return None;
        };
        let id = u32::try_from(r.badge & 0xFFFF_FFFF).unwrap_or(u32::MAX);
        let live = self.plan.broker.badge_of(id) == Some(r.badge) && self.started(id).is_some();
        // Capabilities só valem num `driver_give`; nas outras mensagens são
        // apagadas aqui.
        let got: Vec<Handle> = {
            let caps = &self.buffer.get().caps;
            caps.iter()
                .take(r.caps.min(caps.len()))
                .map(|&h| Handle::from_raw(h))
                .collect()
        };
        let mut kept = false;
        let mut ready = None;
        let mut cap = None;
        let err = |e, body: &mut [u8]| match osvc::encode_error(e, body) {
            Ok(n) => (osvc::REPLY_ERR, n),
            Err(_) => (osvc::REPLY_ERR, 0),
        };
        let answer = match (live, osvc::method_of(r.rotulo)) {
            (false, _) => err(SvcError::NotRunning, &mut body),
            (true, Some(Method::Bootstrap)) => self.boot_answer(id, &mut body),
            (true, Some(Method::Ready)) => {
                self.plan.broker.set_running(id, true);
                ready = Some(id);
                let n = name(&self.plan, id);
                ostd::debug::print_fmt(format_args!("svcmgr: {n} em Running"));
                (osvc::REPLY_OK, 0)
            }
            (true, Some(Method::Connect)) => match osvc::decode_connect(&req[..r.corpo]) {
                Ok((interface, minor)) => {
                    // Cai no `connect` normal, que recusa: não há provedor.
                    self.escrevendo |= interface == interface_id(AVISO_ESCRITA, 1);
                    let got = self.plan.broker.connect(
                        r.badge,
                        interface,
                        minor,
                        &mut svcmgr::kernel::Kernel,
                    );
                    match got {
                        Ok(h) => {
                            cap = Some(h);
                            (osvc::REPLY_OK, 0)
                        }
                        Err(e) => err(wire(e), &mut body),
                    }
                }
                Err(_) => (osvc::REPLY_BAD_MESSAGE, 0),
            },
            (true, Some(Method::NameOf)) => match osvc::decode_name_of(&req[..r.corpo]) {
                Ok(who) => match self.plan.broker.manifest(who) {
                    Some(m) => match osvc::encode_name(&m.name, &mut body) {
                        Ok(n) => (osvc::REPLY_OK, n),
                        Err(_) => (osvc::REPLY_ERR, 0),
                    },
                    None => err(SvcError::NotInManifest, &mut body),
                },
                Err(_) => (osvc::REPLY_BAD_MESSAGE, 0),
            },
            (true, Some(Method::NetPolicy)) => self.policy_answer(id, &req[..r.corpo], &mut body),
            (true, Some(Method::Instance)) => self.instance_answer(id, &req[..r.corpo], &mut body),
            (true, Some(Method::NetDns)) => self.dns_answer(id, &mut body),
            (true, Some(Method::Health)) => self.health_answer(id, &mut body),
            (true, Some(Method::Folder)) => self.folder_answer(id, &req[..r.corpo], &mut body),
            (true, Some(Method::FaultDenied)) => self.fault_answer(id, &req[..r.corpo], &mut body),
            (
                true,
                Some(
                    m @ (Method::Driver
                    | Method::DriverGive
                    | Method::DriverStart
                    | Method::DriverStop),
                ),
            ) => {
                let (answer, keep) = self.serve_driver(id, m, &req[..r.corpo], &got, &mut body);
                kept = keep;
                answer
            }
            (true, None) => (osvc::REPLY_UNKNOWN_METHOD, 0),
        };
        self.respond(answer, &body, cap, if kept { Vec::new() } else { got });
        self.reap();
        ready
    }

    /// Parte um nível e espera todos em `Running` até [`READY_NS`]. Devolve
    /// quantos chegaram lá e se o nível está completo. Quem ficou sem páginas
    /// grandes, e quem depende dele, não segura os níveis seguintes: é o que
    /// se espera de uma máquina de pouca RAM ou com `paginas=0` (ADR 0082).
    fn start_level(&mut self, level: &[u32]) -> (usize, bool) {
        let mut here: Vec<u32> = Vec::new();
        let mut failed = false;
        for &id in level {
            if self.plan.broker.depends_on(id, &self.without_pages) {
                ostd::debug::print_fmt(format_args!(
                    "svcmgr: {} não partiu: sem a dependência",
                    name(&self.plan, id)
                ));
                self.without_pages.push(id);
            } else if self.launch(id) {
                here.push(id);
            } else {
                failed |= !self.without_pages.contains(&id);
            }
        }
        let deadline = ostd::time::now_ns().saturating_add(READY_NS);
        let mut ready: Vec<u32> = Vec::new();
        while ready.len() < here.len() && ostd::time::now_ns() < deadline {
            if let Some(id) = self.serve_one(deadline)
                && here.contains(&id)
                && !ready.contains(&id)
            {
                ready.push(id);
            }
        }
        (ready.len(), !failed && ready.len() == here.len())
    }

    /// Supervisiona até `until`: atende o canal de controle e reinicia.
    fn supervise(&mut self, until: u64) {
        while ostd::time::now_ns() < until {
            let _ = self.serve_one(until);
        }
    }

    /// Supervisão do boot por slot, sem fim (ADR 0057, item 12). Quem
    /// confirma e pede o reinício é o `updated` (T-557); até lá, só o teste:
    /// `svcmgr.boot` = `<ms até confirmar> <ms até terminar> [reinicia]`.
    /// `true` se é para reiniciar a máquina depois do desligamento.
    fn supervise_slot(&mut self) -> bool {
        let text = self
            .fs
            .find("svcmgr.boot")
            .and_then(|e| core::str::from_utf8(e.data).ok())
            .unwrap_or_default();
        let mut w = text.split_whitespace();
        let mut wait = || {
            let ms = w.next()?.parse::<u64>().ok()?;
            Some(ostd::time::now_ns().saturating_add(ms.saturating_mul(1_000_000)))
        };
        let (Some(confirm), Some(end)) = (wait(), wait()) else {
            self.supervise(u64::MAX);
            return false;
        };
        self.supervise(confirm);
        if let Err(e) = ostd::boot::confirm(self.boot.kernel_ntfy) {
            ostd::debug::print_fmt(format_args!("svcmgr: boot não confirmado: {e:?}"));
        }
        self.supervise(end);
        w.next() == Some("reinicia")
    }

    /// Mata o processo de `id` ([`kill`]) e espera que volte a `Running`
    /// em `wait_ns`. Devolve o tempo da volta, em ns.
    fn kill_and_wait(&mut self, id: u32, wait_ns: u64) -> Option<u64> {
        let cspace = self.started(id).map(|s| s.child.cspace)?;
        let t0 = ostd::time::now_ns();
        self.induced.push(id);
        if kill(cspace).is_err() {
            self.induced.retain(|&x| x != id);
            return None;
        }
        let deadline = t0.saturating_add(wait_ns);
        loop {
            if ostd::time::now_ns() >= deadline {
                return None;
            }
            if self.serve_one(deadline) == Some(id) {
                return Some(ostd::time::now_ns().saturating_sub(t0));
            }
        }
    }

    /// Atende o canal de controle até o aviso de [`AVISO_ESCRITA`].
    fn esperar_escrita(&mut self) {
        let until = ostd::time::now_ns().saturating_add(AVISO_NS);
        while !self.escrevendo && ostd::time::now_ns() < until {
            let _ = self.serve_one(until);
        }
        if !self.escrevendo {
            ostd::debug::print("svcmgr: mata: sem aviso de escrita");
        }
    }

    /// Teste de queda de serviço (T-541): depois de `delay_ns` mata o
    /// serviço `nome` e registra a volta. Os clientes recebem `PeerClosed`.
    fn kill_named(&mut self, nome: &str, delay_ns: u64) {
        self.supervise(ostd::time::now_ns().saturating_add(delay_ns));
        let id = (0..self.live.len())
            .filter_map(|i| u32::try_from(i).ok())
            .find(|&id| name(&self.plan, id) == nome && self.started(id).is_some());
        let Some(id) = id else {
            ostd::debug::print_fmt(format_args!("svcmgr: mata: {nome} não está vivo"));
            return;
        };
        match self.kill_and_wait(id, MATA_VOLTA_NS) {
            Some(ns) => ostd::debug::print_fmt(format_args!(
                "svcmgr: mata: {nome} voltou em {} ms",
                ns / 1_000_000
            )),
            None => ostd::debug::print_fmt(format_args!("svcmgr: mata: {nome} não voltou")),
        }
    }

    /// Teste de caos (T-366; §18, "volta em ≤ 1 s"): `rounds` vezes, mata
    /// um serviço em `Running` escolhido ao acaso ([`kill`], o processo
    /// inteiro) e espera que volte a `Running`. Registra o tempo de cada volta; quem não volta em [`READY_NS`] conta como falha.
    fn chaos(&mut self, rounds: u64) {
        let mut seed = ostd::time::now_ns() | 1;
        let mut worst = 0;
        let mut failed = 0u64;
        for k in 0..rounds {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let alive: Vec<u32> = (0..self.live.len())
                .filter_map(|i| u32::try_from(i).ok())
                // Driver fica de fora: os recursos dele são do `devmgr`, e
                // só um novo `driver_start` o parte de novo.
                .filter(|&id| {
                    self.started(id).is_some()
                        && self.plan.broker.badge_of(id).is_some()
                        && !self.plan.drivers.contains(&id)
                })
                .collect();
            let Some(&id) =
                alive.get(usize::try_from(seed % alive.len().max(1) as u64).unwrap_or(0))
            else {
                ostd::debug::print("svcmgr: caos: nenhum serviço vivo");
                return;
            };
            let back = self.kill_and_wait(id, READY_NS);
            let n = name(&self.plan, id);
            if let Some(ns) = back {
                worst = worst.max(ns);
                ostd::debug::print_fmt(format_args!(
                    "svcmgr: caos {k}: {n} voltou em {} ms",
                    ns / 1_000_000
                ));
            } else {
                failed += 1;
                ostd::debug::print_fmt(format_args!("svcmgr: caos {k}: {n} não voltou"));
            }
        }
        ostd::debug::print_fmt(format_args!(
            "svcmgr: caos: {rounds} rodadas, {failed} sem volta, pior volta {} ms",
            worst / 1_000_000
        ));
    }

    /// Espera quem perdeu o endpoint e ainda não saiu (o `logd` escoando o
    /// log) e destrói o resto: um processo dormindo num `Timer` da própria
    /// tabela (o `cockpit`) não sai sozinho, e só apagar as capabilities o
    /// deixaria preso na cota (o ciclo da ADR 0029).
    fn destroy_stragglers(&mut self) {
        let until = ostd::time::now_ns().saturating_add(STRAGGLER_GRACE_NS);
        for cspace in core::mem::take(&mut self.stragglers) {
            // Dormindo, e não cedendo a vez: quem falta tem prioridade menor.
            while matches!(ostd::cap::death(cspace), Ok(None)) && ostd::time::now_ns() < until {
                ostd::time::sleep(ostd::time::Duration::from_millis(10));
            }
            if matches!(ostd::cap::death(cspace), Ok(None)) {
                let _ = ostd::cap::destroy(cspace);
            }
            let _ = ostd::cap::delete(cspace);
        }
    }

    /// Desligamento ordenado: encerra os drivers e quem os usa
    /// ([`Plan::stop_first`]) e depois o resto em ordem inversa de partida,
    /// para a cota voltar ao `root`.
    fn shutdown(&mut self) {
        // Os drivers e quem os usa primeiro, cada um antes de quem lhe provê
        // um contrato: um driver que espera uma IRQ não sai sozinho, e o
        // `displayd` vivo depois do `virtio-gpu` perde o vídeo (T-884).
        // As cópias dos recursos dos drivers ficam até o fim: um `devmgr`
        // reiniciado não tem as originais, e os domínios de DMA têm de durar
        // até ele desligar o bus master (T-856).
        let mut held: Vec<(Handle, u32)> = Vec::new();
        for id in self.plan.stop_first.clone() {
            if !self.plan.drivers.contains(&id) {
                self.retire_graceful(id);
                continue;
            }
            // Quem usava o driver e não saiu no prazo sai antes dele: o
            // `yield_now` desta prioridade não o deixou rodar.
            self.destroy_stragglers();
            // `DESTROY` no `CapSpace` mata a thread parada na notificação
            // da própria tabela; só apagar deixaria o processo preso na
            // cota (o ciclo da ADR 0029).
            if let Some(cspace) = self.started(id).map(|s| s.child.cspace) {
                let _ = ostd::cap::destroy(cspace);
            }
            if let Some(Some(s)) = self.live.get_mut(id as usize) {
                held.append(&mut s.devices);
            }
            self.retire(id);
        }
        let common = core::mem::take(&mut self.kept_quota);
        for (_, q) in common
            .into_iter()
            .chain(core::mem::take(&mut self.kept_pages))
        {
            drop_quota(Some(q));
        }
        for (_, res) in core::mem::take(&mut self.kept) {
            held.extend(res);
        }
        let levels = self.plan.levels.clone();
        for level in levels.iter().rev() {
            for &id in level.iter().rev() {
                self.retire_graceful(id);
            }
        }
        self.destroy_stragglers();
        delete_all(&held);
        ostd::debug::print("svcmgr: serviços encerrados");
    }
}

/// Parte todos os serviços do plano, nível a nível, supervisiona e desliga.
fn start_all(boot: &Boot, buffer: Buffer) -> Result<(), Error> {
    let map = map_bootfs(boot.bootfs)?;
    let fs = obfs::Image::parse(map.bytes()).map_err(|_| Error::InvalidArgument)?;
    let mut plan = plan(&fs)?;
    choose_profile(&mut plan, boot.pages);
    // Todos os manifestos, não só os do plano de partida: um driver, que o
    // `devmgr` parte depois, também precisa de lugar em `live` (T-411).
    let mut count = 0u32;
    while plan.broker.manifest(count).is_some() {
        count += 1;
    }
    let count = count as usize;
    let policies: Vec<Policy> = (0..count)
        .map(|i| {
            let id = u32::try_from(i).unwrap_or(u32::MAX);
            plan.broker
                .manifest(id)
                .map_or(Policy::Never, |m| Policy::from_manifest(m.restart))
        })
        .collect();
    let control = ostd::cap::create(boot.quota, ObjectType::Endpoint, 0)?;
    let reply = ostd::cap::create(boot.quota, ObjectType::Reply, 0)?;
    let deaths = ostd::cap::create(boot.quota, ObjectType::Notification, 0)?;
    let mut live = Vec::new();
    live.resize_with(count, || None);
    let mut s = Svcmgr {
        plan,
        fs,
        boot: *boot,
        control,
        reply,
        deaths,
        buffer,
        sup: Supervisor::new(&policies),
        live,
        induced: Vec::new(),
        dma_faults: 0,
        escrevendo: false,
        kept: Vec::new(),
        kept_quota: Vec::new(),
        kept_pages: Vec::new(),
        without_pages: Vec::new(),
        stragglers: Vec::new(),
        pending: Vec::new(),
    };
    let levels = s.plan.levels.clone();
    let t0 = ostd::time::now_ns();
    let mut running = 0;
    for level in &levels {
        let (ready, complete) = s.start_level(level);
        running += ready;
        if !complete {
            break;
        }
    }
    ostd::debug::print_fmt(format_args!("svcmgr: {running} serviços em Running"));
    ostd::debug::print_fmt(format_args!(
        "svcmgr: partida em {} us",
        ostd::time::now_ns().saturating_sub(t0) / 1_000
    ));
    if let Some(rounds) =
        s.fs.find("svcmgr.caos")
            .and_then(|e| core::str::from_utf8(e.data).ok())
            .and_then(|t| t.trim().parse::<u64>().ok())
    {
        s.chaos(rounds);
    }
    // T-541: `svcmgr.mata` = `<serviço> <atraso em ms> [escrita]`, uma queda
    // por linha (T-862); com `escrita` o atraso conta do aviso do cliente, não
    // da partida.
    let quedas =
        s.fs.find("svcmgr.mata")
            .and_then(|e| core::str::from_utf8(e.data).ok())
            .unwrap_or_default();
    for (nome, ms, escrita) in quedas.lines().filter_map(|t| {
        let mut w = t.split_whitespace();
        let nome = w.next()?;
        let ms = w.next()?.parse::<u64>().ok()?;
        Some((nome, ms, w.next() == Some("escrita")))
    }) {
        if escrita {
            s.esperar_escrita();
            s.escrevendo = false;
        }
        s.kill_named(nome, ms.saturating_mul(1_000_000));
        // A recuperação dos clientes (prazo de conclusão de 2 s, remontagem e
        // novos commits) cabe depois da queda.
        s.supervise(ostd::time::now_ns().saturating_add(MATA_EXTRA_NS));
    }
    // `svcmgr.janela` = ms a mais de supervisão (T-540: o volume cifrado
    // espera o Argon2id do `keyd` sob TCG).
    let extra =
        s.fs.find("svcmgr.janela")
            .and_then(|e| core::str::from_utf8(e.data).ok())
            .and_then(|t| t.trim().parse::<u64>().ok())
            .map_or(0, |ms| ms.saturating_mul(1_000_000));
    let reboot = if ostd::boot::by_slot() {
        s.supervise_slot()
    } else {
        s.supervise(ostd::time::now_ns().saturating_add(SUPERVISE_NS.saturating_add(extra)));
        false
    };
    s.shutdown();
    for h in [s.deaths, s.reply, s.control] {
        let _ = ostd::cap::delete(h);
    }
    if reboot {
        ostd::boot::reboot(boot.kernel_ntfy)?;
    }
    Ok(())
}

/// Capabilities recebidas do `root`, já separadas.
#[derive(Clone, Copy)]
struct Boot {
    root_ep: Handle,
    bootfs: Handle,
    quota: Handle,
    log: Handle,
    klog: Handle,
    /// `kernel:ecam` e `kernel:device` (T-402), que o `root` manda na
    /// resposta ao anúncio; 0 se não vierem.
    ecam: Handle,
    device: Handle,
    /// `kernel:acpi`: a cópia da DSDT (T-405); 0 se não vier.
    acpi: Handle,
    /// `kernel:mem-pressure`: as linhas baixa e crítica (ADR 0038, item 5),
    /// que o `root` manda nas palavras da resposta; 0 se não vierem.
    pressure: [Handle; 2],
    /// A cota de páginas grandes (ADR 0082, item 6), na palavra seguinte; 0
    /// se não houver reserva.
    pages: Handle,
    /// `kernel:stats`: a página de contadores do kernel (ADR 0089, item 2),
    /// que o `root` manda na palavra seguinte; 0 se não vier.
    stats: Handle,
    /// `kernel:boot` (ADR 0057, item 10), na palavra seguinte; só daqui, nunca
    /// de um serviço. 0 fora do boot por slot.
    kernel_ntfy: Handle,
}

fn main(start: Start) -> ! {
    let [a, b, c] = start.args;
    let (root_ep, _) = split_handle_pair(a);
    let (bootfs, quota) = split_handle_pair(b);
    let (log, klog) = split_handle_pair(c);
    let boot = Boot {
        root_ep,
        bootfs,
        quota,
        log,
        klog,
        ecam: Handle::from_raw(0),
        device: Handle::from_raw(0),
        acpi: Handle::from_raw(0),
        pressure: [Handle::from_raw(0); 2],
        pages: Handle::from_raw(0),
        stats: Handle::from_raw(0),
        kernel_ntfy: Handle::from_raw(0),
    };
    let mut boot = boot;
    if boot.log.raw() != 0 {
        ostd::debug::set_log(boot.log);
    }
    ostd::rt::init(ostd::rt::Env { quota: boot.quota });
    ostd::debug::print("svcmgr: iniciado pelo root");
    ostd::debug::print_fmt(format_args!(
        "svcmgr: caps recebidas: root_ep={} bootfs={} quota={}",
        boot.root_ep.raw(),
        boot.bootfs.raw(),
        boot.quota.raw()
    ));
    // Prazo: se o `root` não responder, o `svcmgr` sai em vez de ficar preso
    // e segurar a cota de partida (ADR 0034, item 2).
    let deadline = ostd::time::now_ns() + CALL_WAIT_NS;
    // O buffer vem antes do anúncio: a resposta traz as capabilities de
    // dispositivo (T-402).
    let mut buffer = match Buffer::new(boot.quota, SELF, Handle::from_raw(0), BUFFER_VA) {
        Ok(b) => b,
        Err(e) => {
            ostd::debug::print_fmt(format_args!("svcmgr: sem buffer de IPC: {e:?}"));
            ostd::thread::exit()
        }
    };
    match ipc::call(boot.root_ep, &Message::new(LABEL_OLA, &[]), deadline) {
        Ok(r) if r.msg.label == 0 => {
            let caps = buffer.get().caps;
            if r.msg.info.caps >= 2 {
                boot.ecam = Handle::from_raw(caps[0]);
                boot.device = Handle::from_raw(caps[1]);
            }
            if r.msg.info.caps >= 3 {
                boot.acpi = Handle::from_raw(caps[2]);
            }
            if r.msg.info.words >= 3 {
                let [low, critical, pages] = [r.msg.words[0], r.msg.words[1], r.msg.words[2]]
                    .map(|w| Handle::from_raw(u32::try_from(w).unwrap_or(0)));
                boot.pressure = [low, critical];
                boot.pages = pages;
            }
            if r.msg.info.words >= 4 {
                boot.stats = Handle::from_raw(u32::try_from(r.msg.words[3]).unwrap_or(0));
            }
            if r.msg.info.words >= 5 {
                boot.kernel_ntfy = Handle::from_raw(u32::try_from(r.msg.words[4]).unwrap_or(0));
            }
            ostd::debug::print("svcmgr: o root aceitou o anúncio");
        }
        Ok(_) => ostd::debug::print("svcmgr: o root respondeu com erro"),
        Err(Error::AccessDenied) => ostd::debug::print("svcmgr: o root recusou o anúncio"),
        Err(_) => ostd::debug::print("svcmgr: falha ao falar com o root"),
    }
    if let Err(e) = start_all(&boot, buffer) {
        ostd::debug::print_fmt(format_args!("svcmgr: partida falhou: {e:?}"));
    }
    ostd::thread::exit()
}
