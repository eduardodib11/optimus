//! Corretor de capabilities (ADR 0034, itens 5, 6, 8 e 9; T-353).
//!
//! Para cada serviço, [`Broker::deliver`] põe no `CapSpace` do filho só o
//! que o manifesto lista, na ordem do item 6: canal de controle, cota,
//! `needs` e `provides`. Devolve o descritor de partida ([`Boot`]).
//! [`Broker::connect`] atende o `Supervisor.connect`: só entrega interfaces
//! que estão em `needs`, e o resto dá [`SvcError::NotInManifest`] (no kabi,
//! `AccessDenied`).
//!
//! Regras de TCB (revisão dupla, SDD 17.1):
//!
//! - Toda capability de `Endpoint` entregue a um serviço leva badge
//!   `(generation << 32) | id`, com `generation` de 1 a `u16::MAX`, então
//!   nunca é zero. `cap_mint` com badge 0 mantém a capability sem badge, e
//!   o dono de uma cópia sem badge poderia cunhar outra com qualquer badge e
//!   se passar por outro cliente. O canal de controle usa o mesmo badge (o
//!   item 6 da ADR diz "badge = id"; os 32 bits baixos continuam sendo o
//!   id).
//! - Os clientes recebem só `SEND`. O provedor recebe `RECV|SEND|GRANT` e
//!   a raiz de derivação fica com o `svcmgr`, que a revoga no reinício.
//! - Tudo que pode ser recusado é conferido antes de qualquer syscall. Se
//!   um `cap_mint` falhar no meio, as raízes já criadas são apagadas e o
//!   chamador destrói o `CapSpace` do filho, que leva as cópias.
//!
//! O corretor não chama o kernel: as operações passam por [`Caps`], que no
//! alvo são syscalls do `ostd` e no host um registro de teste.

use alloc::format;
use alloc::vec::Vec;

use kabi::{Badge, Error as KError, Handle, Rights};
use oman::{Need, NeedKind, Oman, Profile};

/// `CapDesc.kind` do canal de controle.
pub const KIND_CONTROL: u8 = 0;
/// `CapDesc.kind` de um `svc:` (como no `OMAN`).
pub const KIND_SVC: u8 = 1;
/// `CapDesc.kind` das cotas (`mem:quota:` e `mem:pages:`).
pub const KIND_MEM: u8 = 2;
/// `CapDesc.kind` de um recurso de dispositivo de um driver.
pub const KIND_DEV: u8 = 3;
/// `CapDesc.kind` de um `fs:`: o endpoint de uma pasta.
pub const KIND_FS: u8 = 4;
/// `CapDesc.kind` de um `kernel:`.
pub const KIND_KERNEL: u8 = 5;
/// `CapDesc.kind` de um `provide`.
pub const KIND_PROVIDE: u8 = 6;
/// `CapDesc.index` da cota do processo.
pub const QUOTA_INDEX: u16 = 0xFFFF;

/// Interface do `devmgr` (ADR 0042, item 1).
pub const DEVICE_BUS: &str = "optimus.dev.DeviceBus";
/// A interface de sockets do `netd` (ADR 0068).
pub const SOCKET: &str = "optimus.net.Socket";
/// A interface de TLS do `tlsd` (ADR 0070).
pub const TLS: &str = "optimus.net.Tls";
/// A interface de superfícies do `displayd` (ADR 0074).
pub const SURFACE: &str = "optimus.display.Surface";
/// Os pedidos à Faixa de Confiança do `displayd` (ADR 0074, item 6).
pub const TRUSTED: &str = "optimus.display.Trusted";

/// A entrega de HUD Spec ao `cockpit` (ADR 0077).
pub const HUD: &str = "optimus.hud.Hud";
/// A interface do `memd` (ADR 0038, item 4): o `manage` leva o objeto.
pub const MEM: &str = "optimus.mem.Mem";
/// A interface de inferência do `oie` (ADR 0084, item 8).
pub const INFER: &str = "optimus.ai.Infer";
const STATUS: &str = "optimus.sys.Status";

/// Os contratos do AI Core (`idl/optimus/ai.oidl`): todos recebem anel,
/// `Notification` ou `MemoryObject`.
pub const AI: [&str; 7] = [
    "optimus.ai.Infer",
    "optimus.ai.Embed",
    "optimus.ai.Chat",
    "optimus.ai.Exec",
    "optimus.ai.Planner",
    "optimus.ai.Leitor",
    "optimus.ai.Recall",
];

/// Direitos do cliente sobre o endpoint de um provedor.
pub const CLIENT_RIGHTS: Rights = Rights::SEND;
/// Clientes do `netd` e do `tlsd` também levam `GRANT`: abrir um socket ou uma
/// conexão entrega os anéis de dados, a `Notification` e, no `tlsd`, o
/// endpoint do `netd` (ADR 0068, item 3; ADR 0070, item 1). Os do `displayd`
/// também: entregam a superfície e a `Notification` (ADR 0074, também na
/// Faixa de Confiança), os do `cockpit` entregam a spec (ADR 0077) e os dos
/// serviços de IA, os anéis de texto (ADR 0084).
pub const NET_CLIENT_RIGHTS: Rights = Rights::SEND.union(Rights::GRANT);

/// Os direitos de um cliente de `p`.
fn client_rights(p: &Entry) -> Rights {
    if p.provide_ids.contains(&interface_id(SOCKET, 1))
        || p.provide_ids.contains(&interface_id(TLS, 1))
        || p.provide_ids.contains(&interface_id(SURFACE, 1))
        || p.provide_ids.contains(&interface_id(TRUSTED, 1))
        || p.provide_ids.contains(&interface_id(HUD, 1))
        || p.provide_ids.contains(&interface_id(MEM, 1))
        || AI
            .iter()
            .any(|n| p.provide_ids.contains(&interface_id(n, 1)))
    {
        NET_CLIENT_RIGHTS
    } else {
        CLIENT_RIGHTS
    }
}

/// Direitos do provedor sobre o próprio endpoint.
pub const PROVIDER_RIGHTS: Rights = Rights::RECV.union(Rights::SEND).union(Rights::GRANT);
/// Direitos do serviço sobre a própria cota.
pub const QUOTA_RIGHTS: Rights = Rights::CREATE.union(Rights::SPLIT);

/// As cotas de um serviço, no `CapSpace` do `svcmgr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quotas {
    /// A do processo (`mem:quota:`).
    pub common: Handle,
    /// A de páginas grandes (`mem:pages:`; ADR 0082, item 6), se o manifesto
    /// a pede e a reserva a cobriu.
    pub pages: Option<Handle>,
}

/// Operações de capability que o corretor pede.
pub trait Caps {
    /// `obj_create(quota, Endpoint)`: devolve a capability completa no
    /// `CapSpace` do `svcmgr` (a raiz de derivação).
    ///
    /// # Errors
    /// Os do kernel.
    fn create_endpoint(&mut self, quota: Handle) -> Result<Handle, KError>;
    /// `cap_mint(src, rights, badge, dest)`; `dest = None` é o próprio
    /// `CapSpace` do `svcmgr`.
    ///
    /// # Errors
    /// Os do kernel.
    fn mint(
        &mut self,
        src: Handle,
        rights: Rights,
        badge: Badge,
        dest: Option<Handle>,
    ) -> Result<Handle, KError>;
    /// `cap_revoke`: apaga todas as cópias derivadas de `h` (as dos
    /// clientes e a do provedor), mantendo `h`.
    ///
    /// # Errors
    /// Os do kernel.
    fn revoke(&mut self, h: Handle) -> Result<(), KError>;
    /// `cap_delete` de uma capability do `svcmgr`.
    ///
    /// # Errors
    /// Os do kernel.
    fn delete(&mut self, h: Handle) -> Result<(), KError>;
}

/// Onde fica, no badge de uma pasta, a posição em `needs` mais 1 (ADR 0083,
/// item 2). Um badge comum tem zero ali.
pub const FOLDER_SHIFT: u32 = 48;

/// Badge do endpoint da pasta da necessidade `index` de um cliente, com a
/// origem que o manifesto dela fixou (`origin`; ver [`oman::ORIGIN_SHIFT`]).
/// A posição cabe em 8 bits: um manifesto tem poucas dezenas de necessidades.
#[must_use]
pub const fn folder_badge(client: Badge, index: u16, origin: u8) -> Badge {
    client | ((index as u64 + 1) << FOLDER_SHIFT) | ((origin as u64) << oman::ORIGIN_SHIFT)
}

/// Uma capability do descritor de partida (layout da ADR 0033, 12 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CapDesc {
    /// 0 controle, 1 a 5 como em `needs`, 6 `provide`.
    pub kind: u8,
    /// Posição em `needs` ou `provides`; 0 no controle; [`QUOTA_INDEX`].
    pub index: u16,
    /// Handle no `CapSpace` do filho.
    pub handle: u32,
    /// `interface_id` (kinds 1 e 6), hash do nome (3 a 5) ou 0.
    pub name_hash: u32,
}

/// Descritor de partida (`Supervisor.bootstrap`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Boot {
    /// Capabilities entregues, na ordem do item 6.
    pub caps: Vec<CapDesc>,
    /// Geração desta instância.
    pub generation: u16,
}

/// Erros do protocolo `optimus.svc.Supervisor@1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcError {
    /// Fora do manifesto; corresponde a `AccessDenied` no kabi.
    NotInManifest,
    /// Provedor sem instância em `Running`, ou badge de instância velha.
    NotRunning,
    /// O provedor tem versão menor abaixo da pedida.
    VersionTooOld,
    /// O kernel recusou a cópia (cota, slots).
    Busy,
}

/// Recusa de [`Broker::new`] ou [`Broker::deliver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverError {
    /// Id sem serviço.
    NoSuchService,
    /// Duas provisões com o mesmo `interface_id`.
    DuplicateProvider,
    /// `dev:` fora de um driver, `fs:` mal formado, `svc:` do `Directory`, ou
    /// mais de um `mem:quota`.
    NotSupported,
    /// `mem:pages:` obrigatório sem cota de páginas grandes.
    MissingPages,
    /// Dependência obrigatória sem provedor em `Running`.
    NotRunning,
    /// `kernel:` obrigatório que o `root` não repassou.
    MissingKernelCap,
    /// Máscara de direitos de `kernel:` zero ou inválida no manifesto.
    BadRights,
    /// O serviço já tem endpoints; falta [`Broker::retire`].
    Busy,
    /// O kernel recusou uma operação.
    Kernel(KError),
}

/// `interface_id` da ADR 0033: os quatro primeiros bytes, em
/// little-endian, de `BLAKE3("<pacote>.<Interface>@<maior>")`.
#[must_use]
pub fn interface_id(name: &str, major: u16) -> u32 {
    name_hash(&format!("{name}@{major}"))
}

/// Os quatro primeiros bytes, em little-endian, de `BLAKE3(text)`.
#[must_use]
pub fn name_hash(text: &str) -> u32 {
    let h = optcrypt::blake3::hash(text.as_bytes());
    u32::from_le_bytes([h[0], h[1], h[2], h[3]])
}

/// Badge do cliente (ADR 0034, item 8).
#[must_use]
pub const fn badge(id: u32, generation: u16) -> Badge {
    ((generation as u64) << 32) | id as u64
}

struct Entry {
    manifest: Oman,
    generation: u16,
    running: bool,
    /// `interface_id` de cada `provide`.
    provide_ids: Vec<u32>,
    /// Raiz de cada `provide`, enquanto a instância existe.
    roots: Vec<Handle>,
}

/// Uma capability a cunhar no filho, já conferida.
enum Step {
    Mint {
        src: Handle,
        rights: Rights,
        badge: Badge,
        kind: u8,
        index: u16,
        name_hash: u32,
    },
    Provide(u16),
}

/// O corretor: manifestos, gerações e raízes dos endpoints.
pub struct Broker {
    svcs: Vec<Entry>,
    /// O perfil de páginas grandes da máquina (ADR 0097).
    profile: Profile,
}

impl Broker {
    /// Corretor para o conjunto compilado; o id de um serviço é a posição
    /// dele em `manifests`.
    ///
    /// # Errors
    /// [`DeliverError::DuplicateProvider`] se duas provisões têm o mesmo
    /// `interface_id`.
    pub fn new(manifests: Vec<Oman>) -> Result<Self, DeliverError> {
        let mut seen: Vec<u32> = Vec::new();
        let mut svcs = Vec::with_capacity(manifests.len());
        for manifest in manifests {
            let mut provide_ids = Vec::with_capacity(manifest.provides.len());
            for p in &manifest.provides {
                let iid = interface_id(&p.name, p.major);
                if seen.contains(&iid) {
                    return Err(DeliverError::DuplicateProvider);
                }
                seen.push(iid);
                provide_ids.push(iid);
            }
            svcs.push(Entry {
                manifest,
                generation: 1,
                running: false,
                provide_ids,
                roots: Vec::new(),
            });
        }
        Ok(Self {
            svcs,
            profile: Profile::Lite,
        })
    }

    /// Escolhe o perfil de páginas grandes da máquina, o mais alto cuja
    /// soma nos manifestos `fits` diz caber na reserva (ADR 0097, item 2), e
    /// devolve com ele a soma, em bytes. Se nenhum cabe, fica o Lite, e cada
    /// serviço recebe ou não a sua parte.
    pub fn choose_profile(&mut self, mut fits: impl FnMut(u64) -> bool) -> (Profile, u64) {
        let sum = |p| {
            self.svcs
                .iter()
                .filter_map(|e| e.manifest.pages(p))
                .fold(0u64, |acc, (_, n)| acc.saturating_add(n.value))
        };
        let chosen = Profile::ALL
            .into_iter()
            .skip(1)
            .rev()
            .map(|p| (p, sum(p)))
            .find(|&(_, bytes)| bytes != 0 && fits(bytes))
            .unwrap_or_else(|| (Profile::Lite, sum(Profile::Lite)));
        self.profile = chosen.0;
        chosen
    }

    /// A necessidade `mem:pages:` de `id` no perfil da máquina.
    #[must_use]
    pub fn pages(&self, id: u32) -> Option<&Need> {
        let (_, need) = self.manifest(id)?.pages(self.profile)?;
        Some(need)
    }

    /// Manifesto do serviço `id`.
    #[must_use]
    pub fn manifest(&self, id: u32) -> Option<&Oman> {
        self.entry(id).map(|e| &e.manifest)
    }

    /// `id` é o `devmgr`: provê `optimus.dev.DeviceBus@1`, o único que
    /// pode ler a lista de drivers e pedir a partida de um (ADR 0042).
    #[must_use]
    pub fn is_device_manager(&self, id: u32) -> bool {
        let bus = interface_id(DEVICE_BUS, 1);
        self.entry(id).is_some_and(|e| e.provide_ids.contains(&bus))
    }

    /// `id` é o `netd`: provê `optimus.net.Socket@1`, o único que pode ler a
    /// política de rede dos clientes (ADR 0068, item 2).
    #[must_use]
    pub fn is_net_server(&self, id: u32) -> bool {
        let sock = interface_id(SOCKET, 1);
        self.entry(id)
            .is_some_and(|e| e.provide_ids.contains(&sock))
    }

    /// `id` é o `memd`: provê `optimus.mem.Mem@1`, que também pergunta se um
    /// cliente ainda vive (T-855).
    #[must_use]
    pub fn is_memory_server(&self, id: u32) -> bool {
        let mem = interface_id(MEM, 1);
        self.entry(id).is_some_and(|e| e.provide_ids.contains(&mem))
    }

    /// `id` é o `oie`: provê `optimus.ai.Infer@1` e solta as sessões de
    /// cliente morto (ADR 0084, item 9).
    #[must_use]
    pub fn is_infer_server(&self, id: u32) -> bool {
        let infer = interface_id(INFER, 1);
        self.entry(id)
            .is_some_and(|e| e.provide_ids.contains(&infer))
    }

    /// `id` é o `optfs`: provê `optimus.fs.Directory@1`, o único que pode
    /// perguntar de que pasta é um badge.
    #[must_use]
    pub fn is_file_server(&self, id: u32) -> bool {
        let dir = interface_id(oman::DIRECTORY, 1);
        self.entry(id).is_some_and(|e| e.provide_ids.contains(&dir))
    }

    /// A pasta do badge que o corretor deu (ver [`folder_badge`]), se é da
    /// instância atual do cliente.
    #[must_use]
    pub fn folder(&self, badge: Badge) -> Option<oman::Folder<'_>> {
        let e = self.entry(u32::try_from(badge & 0xFFFF_FFFF).ok()?)?;
        if (badge >> 32) & 0xFFFF != u64::from(e.generation) {
            return None;
        }
        let index = usize::try_from((badge >> FOLDER_SHIFT & 0xFF).checked_sub(1)?).ok()?;
        let need = e.manifest.needs.get(index)?;
        (need.kind == NeedKind::Fs).then(|| oman::folder(&need.name))?
    }

    /// `id` é o `statd`: provê `optimus.sys.Status@1` e lê o `health`
    /// (T-819).
    #[must_use]
    pub fn is_status_server(&self, id: u32) -> bool {
        let status = interface_id(STATUS, 1);
        self.entry(id)
            .is_some_and(|e| e.provide_ids.contains(&status))
    }

    /// O texto da política `net:access:` de `id`, se o manifesto tem.
    #[must_use]
    pub fn net_policy(&self, id: u32) -> Option<&str> {
        self.manifest(id)?
            .needs
            .iter()
            .find(|n| n.kind == NeedKind::Net)
            .map(|n| n.name.as_str())
    }

    /// Badge da instância atual de `id`.
    #[must_use]
    pub fn badge_of(&self, id: u32) -> Option<Badge> {
        self.entry(id).map(|e| badge(id, e.generation))
    }

    fn entry(&self, id: u32) -> Option<&Entry> {
        self.svcs.get(usize::try_from(id).ok()?)
    }

    /// Provedor em `Running` de `iid`: (serviço, posição em `provides`).
    fn provider(&self, iid: u32) -> Option<(&Entry, usize)> {
        self.svcs.iter().find_map(|e| {
            let j = e.provide_ids.iter().position(|&x| x == iid)?;
            (e.running && j < e.roots.len()).then_some((e, j))
        })
    }

    /// Verdadeiro se um `svc:` ou `fs:` obrigatório de `id` é provido por um dos
    /// serviços de `absent`.
    #[must_use]
    pub fn depends_on(&self, id: u32, absent: &[u32]) -> bool {
        let needs = self.entry(id).map_or(&[][..], |e| &e.manifest.needs);
        needs
            .iter()
            .filter(|n| !n.optional)
            .filter_map(oman::Need::interface)
            .map(|(name, major, _)| interface_id(name, major))
            .any(|iid| {
                absent
                    .iter()
                    .filter_map(|&a| self.entry(a))
                    .any(|e| e.provide_ids.contains(&iid))
            })
    }

    /// Marca `id` como `Running` (`Supervisor.ready`) ou não.
    pub fn set_running(&mut self, id: u32, running: bool) {
        if let Some(e) = usize::try_from(id).ok().and_then(|i| self.svcs.get_mut(i)) {
            e.running = running;
        }
    }

    /// O endpoint da pasta de uma necessidade `fs:`, cunhado do `Directory`
    /// com o badge dela. `None`: opcional e sem o `optfs`.
    fn folder_step(
        &self,
        need: &oman::Need,
        client: Badge,
        index: u16,
    ) -> Result<Option<Step>, DeliverError> {
        let folder = oman::folder(&need.name).ok_or(DeliverError::NotSupported)?;
        match self.provider(interface_id(oman::DIRECTORY, 1)) {
            Some((p, j)) => Ok(Some(Step::Mint {
                src: p.roots[j],
                rights: CLIENT_RIGHTS,
                badge: folder_badge(client, index, folder.origin),
                kind: KIND_FS,
                index,
                name_hash: name_hash(folder.full),
            })),
            None if need.optional => Ok(None),
            None => Err(DeliverError::NotRunning),
        }
    }

    /// Confere o manifesto de `id` e monta os passos, sem efeito.
    /// `devices` são os recursos de um driver (só em
    /// [`Broker::deliver_driver`]); sem eles, `dev:` é recusado.
    fn plan(
        &self,
        id: u32,
        control: Handle,
        quotas: Quotas,
        pool: &[(&str, Handle)],
        devices: Option<&[(Handle, u32)]>,
    ) -> Result<Vec<Step>, DeliverError> {
        let e = self.entry(id).ok_or(DeliverError::NoSuchService)?;
        if !e.roots.is_empty() {
            return Err(DeliverError::Busy);
        }
        let b = badge(id, e.generation);
        let mint = |src, rights, badge, kind, index, name_hash| Step::Mint {
            src,
            rights,
            badge,
            kind,
            index,
            name_hash,
        };
        let mut steps = Vec::new();
        // O `devmgr` manda ao `svcmgr` os recursos dos drivers, então o
        // canal de controle dele leva `GRANT` (ADR 0042, item 4).
        let control_rights = if self.is_device_manager(id) {
            Rights::SEND.union(Rights::GRANT)
        } else {
            Rights::SEND
        };
        steps.push(mint(control, control_rights, b, KIND_CONTROL, 0, 0));
        steps.push(mint(
            quotas.common,
            QUOTA_RIGHTS,
            0,
            KIND_MEM,
            QUOTA_INDEX,
            0,
        ));
        let mut count = 0;
        // Das `mem:pages:`, só a do perfil da máquina vale.
        let pages = e.manifest.pages(self.profile).map(|(i, _)| i);
        for (i, need) in e.manifest.needs.iter().enumerate() {
            let index = u16::try_from(i).map_err(|_| DeliverError::NotSupported)?;
            match need.kind {
                NeedKind::Mem if need.is_pages() && pages != Some(i) => {}
                NeedKind::Mem if need.is_pages() => match quotas.pages {
                    Some(q) => steps.push(mint(q, QUOTA_RIGHTS, 0, KIND_MEM, index, 0)),
                    None if need.optional => {}
                    None => return Err(DeliverError::MissingPages),
                },
                NeedKind::Mem => count += 1,
                // `dev:` são as regras de `[match]`: o driver recebe os
                // recursos do nó casado, não uma capability por regra.
                NeedKind::Dev if devices.is_some() => {}
                NeedKind::Dev => return Err(DeliverError::NotSupported),
                NeedKind::Fs => steps.extend(self.folder_step(need, b, index)?),
                // A política de rede não vira capability: o `netd` a pede
                // pelo `net_policy` (ADR 0068, item 2).
                NeedKind::Net => {}
                // O endpoint das pastas só sai por `fs:`: um `svc:` daria um
                // badge sem pasta.
                NeedKind::Svc if need.name == oman::DIRECTORY => {
                    return Err(DeliverError::NotSupported);
                }
                NeedKind::Svc => {
                    let iid = interface_id(&need.name, need.major);
                    match self.provider(iid) {
                        Some((p, j)) if p.manifest.provides[j].minor >= need.minor => {
                            steps.push(mint(p.roots[j], client_rights(p), b, KIND_SVC, index, iid));
                        }
                        _ if need.optional => {}
                        _ => return Err(DeliverError::NotRunning),
                    }
                }
                NeedKind::Kernel => {
                    // Menor privilégio: a máscara é obrigatória (o
                    // `mkmanifest` a grava por nome); 0 ou bits
                    // desconhecidos recusam a partida, nunca abrem tudo.
                    let rights = Rights::try_from(need.value)
                        .ok()
                        .filter(|r| *r != Rights::NONE)
                        .ok_or(DeliverError::BadRights)?;
                    // Um nome pode ter mais de uma capability no pool (as
                    // duas linhas de pressão): vão todas, na ordem dele.
                    let mut found = false;
                    for &(_, h) in pool.iter().filter(|(n, _)| *n == need.name) {
                        found = true;
                        steps.push(mint(
                            h,
                            rights,
                            0,
                            KIND_KERNEL,
                            index,
                            name_hash(&need.name),
                        ));
                    }
                    if !found && !need.optional {
                        return Err(DeliverError::MissingKernelCap);
                    }
                }
            }
        }
        if count != 1 {
            return Err(DeliverError::NotSupported);
        }
        for (i, &(src, name)) in devices.unwrap_or(&[]).iter().enumerate() {
            let index = u16::try_from(i).map_err(|_| DeliverError::NotSupported)?;
            steps.push(mint(src, Rights::ALL, 0, KIND_DEV, index, name));
        }
        for j in 0..e.provide_ids.len() {
            let j = u16::try_from(j).map_err(|_| DeliverError::NotSupported)?;
            steps.push(Step::Provide(j));
        }
        Ok(steps)
    }

    /// Entrega ao filho `child` (`CapSpace` com `MANAGE`) as capabilities
    /// do manifesto de `id`: o canal de controle a partir de `control`
    /// (endpoint do `svcmgr`), as `quotas` (a comum também paga os endpoints
    /// dos `provides`, ADR 0034, decisão 4), os `needs` e os `provides`.
    /// `pool` são as capabilities de origem do kernel, por nome
    /// (`kernel:<nome>`).
    ///
    /// # Errors
    /// Ver [`DeliverError`]. Nada é cunhado se a recusa vier do manifesto;
    /// se o kernel recusar no meio, as raízes criadas são apagadas e o
    /// chamador deve destruir `child`.
    pub fn deliver<C: Caps>(
        &mut self,
        id: u32,
        child: Handle,
        control: Handle,
        quotas: Quotas,
        pool: &[(&str, Handle)],
        caps: &mut C,
    ) -> Result<Boot, DeliverError> {
        let steps = self.plan(id, control, quotas, pool, None)?;
        self.run(id, child, quotas.common, &steps, caps)
    }

    /// Como [`Broker::deliver`], para um driver: as necessidades `dev:`
    /// não viram capability, e `devices` (os recursos do nó que o `devmgr`
    /// mandou, com o hash do nome) entram com `kind` [`KIND_DEV`], com os
    /// mesmos direitos que chegaram.
    ///
    /// # Errors
    /// Ver [`DeliverError`].
    #[allow(
        clippy::too_many_arguments,
        reason = "o deliver com os recursos do driver"
    )]
    pub fn deliver_driver<C: Caps>(
        &mut self,
        id: u32,
        child: Handle,
        control: Handle,
        quotas: Quotas,
        pool: &[(&str, Handle)],
        devices: &[(Handle, u32)],
        caps: &mut C,
    ) -> Result<Boot, DeliverError> {
        let steps = self.plan(id, control, quotas, pool, Some(devices))?;
        self.run(id, child, quotas.common, &steps, caps)
    }

    fn run<C: Caps>(
        &mut self,
        id: u32,
        child: Handle,
        quota: Handle,
        steps: &[Step],
        caps: &mut C,
    ) -> Result<Boot, DeliverError> {
        let i = usize::try_from(id).map_err(|_| DeliverError::NoSuchService)?;
        let mut roots = Vec::new();
        let mut out = Vec::with_capacity(steps.len());
        let mut run = || -> Result<(), KError> {
            for step in steps {
                let desc = match *step {
                    Step::Mint {
                        src,
                        rights,
                        badge,
                        kind,
                        index,
                        name_hash,
                    } => {
                        let h = caps.mint(src, rights, badge, Some(child))?;
                        CapDesc {
                            kind,
                            index,
                            handle: h.raw(),
                            name_hash,
                        }
                    }
                    Step::Provide(j) => {
                        let root = caps.create_endpoint(quota)?;
                        roots.push(root);
                        let h = caps.mint(root, PROVIDER_RIGHTS, 0, Some(child))?;
                        CapDesc {
                            kind: KIND_PROVIDE,
                            index: j,
                            handle: h.raw(),
                            name_hash: self.svcs[i].provide_ids[usize::from(j)],
                        }
                    }
                };
                out.push(desc);
            }
            Ok(())
        };
        if let Err(err) = run() {
            for root in roots {
                let _ = caps.delete(root);
            }
            return Err(DeliverError::Kernel(err));
        }
        let e = &mut self.svcs[i];
        e.roots = roots;
        e.running = false;
        Ok(Boot {
            caps: out,
            generation: e.generation,
        })
    }

    /// `Supervisor.connect` do cliente com badge `client`: uma capability
    /// `SEND` com o badge dele, no `CapSpace` do `svcmgr`, para ir na
    /// resposta.
    ///
    /// # Errors
    /// [`SvcError::NotInManifest`] para interface fora dos `needs` do
    /// cliente ou badge que não é de serviço; [`SvcError::NotRunning`] para
    /// instância velha ou provedor parado; [`SvcError::VersionTooOld`];
    /// [`SvcError::Busy`] se o kernel recusar.
    pub fn connect<C: Caps>(
        &self,
        client: Badge,
        interface: u32,
        minor: u16,
        caps: &mut C,
    ) -> Result<Handle, SvcError> {
        let id = u32::try_from(client & 0xFFFF_FFFF).map_err(|_| SvcError::NotInManifest)?;
        let generation = client >> 32;
        let e = self.entry(id).ok_or(SvcError::NotInManifest)?;
        if generation != u64::from(e.generation) {
            return Err(SvcError::NotRunning);
        }
        let listed = e
            .manifest
            .needs
            .iter()
            .any(|n| n.kind == NeedKind::Svc && interface_id(&n.name, n.major) == interface);
        if !listed {
            return Err(SvcError::NotInManifest);
        }
        let (p, j) = self.provider(interface).ok_or(SvcError::NotRunning)?;
        if p.manifest.provides[j].minor < minor {
            return Err(SvcError::VersionTooOld);
        }
        caps.mint(p.roots[j], client_rights(p), client, None)
            .map_err(|_| SvcError::Busy)
    }

    /// Fim da instância atual de `id` (morte ou reinício, item 9): devolve
    /// as raízes dos endpoints dela, para o chamador fazer `cap_revoke` e
    /// apagá-las, e avança a geração (de 1 a `u16::MAX`, nunca 0).
    pub fn retire(&mut self, id: u32) -> Vec<Handle> {
        let Some(e) = usize::try_from(id).ok().and_then(|i| self.svcs.get_mut(i)) else {
            return Vec::new();
        };
        e.running = false;
        e.generation = if e.generation == u16::MAX {
            1
        } else {
            e.generation + 1
        };
        core::mem::take(&mut e.roots)
    }
}

#[cfg(test)]
mod tests;
