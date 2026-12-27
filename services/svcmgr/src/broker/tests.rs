use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::*;

/// Registro das operações: cada `mint` guarda `(src, rights, badge, dest)`.
#[derive(Default)]
struct Fake {
    next: u32,
    endpoints: Vec<Handle>,
    mints: Vec<(Handle, Rights, Badge, Option<Handle>)>,
    deleted: Vec<Handle>,
    revoked: Vec<Handle>,
    /// Falha o `mint` de número `fail_at` (a partir de 0).
    fail_at: Option<usize>,
}

impl Fake {
    fn fresh(&mut self) -> Handle {
        self.next += 1;
        Handle::from_raw(1000 + self.next)
    }

    fn sent_to(&self, child: Handle) -> Vec<(Handle, Rights, Badge)> {
        self.mints
            .iter()
            .filter(|m| m.3 == Some(child))
            .map(|m| (m.0, m.1, m.2))
            .collect()
    }
}

impl Caps for Fake {
    fn create_endpoint(&mut self, _quota: Handle) -> Result<Handle, KError> {
        let h = self.fresh();
        self.endpoints.push(h);
        Ok(h)
    }

    fn mint(
        &mut self,
        src: Handle,
        rights: Rights,
        badge: Badge,
        dest: Option<Handle>,
    ) -> Result<Handle, KError> {
        if self.fail_at == Some(self.mints.len()) {
            return Err(KError::QuotaExceeded);
        }
        self.mints.push((src, rights, badge, dest));
        Ok(self.fresh())
    }

    fn revoke(&mut self, h: Handle) -> Result<(), KError> {
        self.revoked.push(h);
        Ok(())
    }

    fn delete(&mut self, h: Handle) -> Result<(), KError> {
        self.deleted.push(h);
        Ok(())
    }
}

const CONTROL: Handle = Handle::from_raw(7);
const QUOTA: Handle = Handle::from_raw(8);
const PAGES: Handle = Handle::from_raw(11);
const QUOTAS: Quotas = Quotas {
    common: QUOTA,
    pages: None,
};
const DEBUG: Handle = Handle::from_raw(9);
const PRESSURE: Handle = Handle::from_raw(10);

fn child(id: u32) -> Handle {
    Handle::from_raw(500 + id)
}

fn manifest(name: &str, needs: &[&str], provides: &[&str]) -> Oman {
    let quote = |v: &[&str]| {
        v.iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<String>>()
            .join(",")
    };
    let mut all: Vec<&str> = needs.to_vec();
    all.push("mem:quota:4MiB");
    let src = format!(
        "[service]\nname = \"{name}\"\nbinary = \"svc/{name}\"\npriority = 130\nrestart = \"never\"\n\
         [capabilities]\nneeds = [{}]\nprovides = [{}]\n[limits]\nmax_threads = 2\n",
        quote(&all),
        quote(provides)
    );
    let m = mkmanifest::parse(&src).expect("manifesto de teste");
    oman::parse(&mkmanifest::encode(&m, b"elf").expect("codifica")).expect("lê")
}

/// `timed` (0) provê o relógio, `logd` (1) precisa dele e o `hello` (2)
/// precisa do log e, opcionalmente, do `memd`, que não existe.
fn sistema() -> Broker {
    Broker::new(vec![
        manifest("timed", &["kernel:debug"], &["optimus.time.Clock@1.2"]),
        manifest(
            "logd",
            &["svc:optimus.time.Clock@1.1"],
            &["optimus.log.Log@1.0"],
        ),
        manifest(
            "hello",
            &["svc:optimus.log.Log@1", "svc:optimus.mem.Mem@1?"],
            &[],
        ),
    ])
    .expect("corretor")
}

fn sobe(b: &mut Broker, id: u32, caps: &mut Fake) -> Boot {
    let pool = [("debug", DEBUG), ("mem-pressure", PRESSURE)];
    let boot = b
        .deliver(id, child(id), CONTROL, QUOTAS, &pool, caps)
        .expect("entrega");
    b.set_running(id, true);
    boot
}

#[test]
fn interface_id_da_adr_0033() {
    assert_eq!(interface_id("optimus.fs.Directory", 1), 0xA17C_D8BB);
    assert_ne!(
        interface_id("optimus.fs.Directory", 1),
        interface_id("optimus.fs.Directory", 2)
    );
}

#[test]
fn servico_so_recebe_o_que_o_manifesto_lista() {
    let mut b = sistema();
    let mut caps = Fake::default();
    let boot = sobe(&mut b, 0, &mut caps);
    // timed: controle, cota, kernel:debug e o provide. Sem mem-pressure.
    let got = caps.sent_to(child(0));
    let clock_root = caps.endpoints[0];
    assert_eq!(
        got,
        vec![
            (CONTROL, Rights::SEND, badge(0, 1)),
            (QUOTA, QUOTA_RIGHTS, 0),
            (DEBUG, Rights::WRITE | Rights::BIND, 0),
            (clock_root, PROVIDER_RIGHTS, 0),
        ]
    );
    let kinds: Vec<(u8, u16)> = boot.caps.iter().map(|c| (c.kind, c.index)).collect();
    assert_eq!(kinds, vec![(0, 0), (2, QUOTA_INDEX), (5, 0), (6, 0)]);
    assert_eq!(boot.caps[2].name_hash, name_hash("debug"));
    assert_eq!(
        boot.caps[3].name_hash,
        interface_id("optimus.time.Clock", 1)
    );
    assert_eq!(boot.generation, 1);
}

#[test]
fn clientes_recebem_send_com_o_proprio_badge() {
    let mut b = sistema();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    let boot = sobe(&mut b, 2, &mut caps);
    let clock_root = caps.endpoints[0];
    let log_root = caps.endpoints[1];
    assert!(
        caps.sent_to(child(1))
            .contains(&(clock_root, CLIENT_RIGHTS, badge(1, 1)))
    );
    // hello: o log (obrigatório); o memd opcional não existe, fica sem cap.
    let got = caps.sent_to(child(2));
    assert_eq!(
        got,
        vec![
            (CONTROL, Rights::SEND, badge(2, 1)),
            (QUOTA, QUOTA_RIGHTS, 0),
            (log_root, CLIENT_RIGHTS, badge(2, 1)),
        ]
    );
    assert_eq!(boot.caps.len(), 3);
    // Nenhum endpoint vai a um filho sem badge, salvo a cópia do provedor.
    for (src, rights, badge, _) in &caps.mints {
        if *rights != PROVIDER_RIGHTS && *src != QUOTA && *src != DEBUG {
            assert_ne!(*badge, 0);
        }
    }
}

#[test]
fn pedido_fora_do_manifesto_e_access_denied() {
    let mut b = sistema();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    sobe(&mut b, 2, &mut caps);
    let clock = interface_id("optimus.time.Clock", 1);
    let log = interface_id("optimus.log.Log", 1);
    // hello não lista o relógio.
    assert_eq!(
        b.connect(badge(2, 1), clock, 0, &mut caps),
        Err(SvcError::NotInManifest)
    );
    // Badge que não é de serviço.
    assert_eq!(
        b.connect(badge(99, 1), clock, 0, &mut caps),
        Err(SvcError::NotInManifest)
    );
    // Reconexão ao que está listado: SEND com o badge do cliente, no svcmgr.
    let before = caps.mints.len();
    assert!(b.connect(badge(2, 1), log, 0, &mut caps).is_ok());
    assert_eq!(
        caps.mints[before],
        (caps.endpoints[1], CLIENT_RIGHTS, badge(2, 1), None)
    );
    // Versão menor acima da do provedor.
    assert_eq!(
        b.connect(badge(1, 1), clock, 3, &mut caps),
        Err(SvcError::VersionTooOld)
    );
    assert!(b.connect(badge(1, 1), clock, 2, &mut caps).is_ok());
    // Opcional listado, mas sem provedor.
    let mem = interface_id("optimus.mem.Mem", 1);
    assert_eq!(
        b.connect(badge(2, 1), mem, 0, &mut caps),
        Err(SvcError::NotRunning)
    );
}

#[test]
fn reinicio_troca_a_geracao_e_recusa_o_badge_velho() {
    let mut b = sistema();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    let clock = interface_id("optimus.time.Clock", 1);
    // O provedor morre: raízes para revogar, e o cliente vê NotRunning.
    assert_eq!(b.retire(0), vec![caps.endpoints[0]]);
    assert_eq!(
        b.connect(badge(1, 1), clock, 0, &mut caps),
        Err(SvcError::NotRunning)
    );
    let boot = sobe(&mut b, 0, &mut caps);
    assert_eq!(boot.generation, 2);
    assert!(b.connect(badge(1, 1), clock, 0, &mut caps).is_ok());
    // O cliente reinicia: o badge da instância anterior deixa de valer.
    b.retire(1);
    assert_eq!(b.badge_of(1), Some(badge(1, 2)));
    assert_eq!(
        b.connect(badge(1, 1), clock, 0, &mut caps),
        Err(SvcError::NotRunning)
    );
    // A geração dá a volta sem passar por zero.
    for _ in 0..u32::from(u16::MAX) {
        b.retire(2);
    }
    assert_eq!(b.badge_of(2), Some(badge(2, 1)));
}

#[test]
fn recusas_antes_de_qualquer_syscall() {
    let mut b = Broker::new(vec![
        manifest("a", &["svc:optimus.b.B@1"], &[]),
        manifest("b", &["kernel:mem-pressure"], &["optimus.b.B@1.0"]),
        manifest("c", &["dev:net/*"], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    let pool = [("debug", DEBUG)];
    let mut tenta =
        |b: &mut Broker, id| b.deliver(id, child(id), CONTROL, QUOTAS, &pool, &mut caps);
    assert_eq!(tenta(&mut b, 0), Err(DeliverError::NotRunning));
    assert_eq!(tenta(&mut b, 1), Err(DeliverError::MissingKernelCap));
    assert_eq!(tenta(&mut b, 2), Err(DeliverError::NotSupported));
    assert_eq!(tenta(&mut b, 3), Err(DeliverError::NoSuchService));
    assert!(caps.mints.is_empty() && caps.endpoints.is_empty());
}

#[test]
fn kernel_sem_mascara_e_recusado() {
    let mut m = manifest("a", &["kernel:debug"], &[]);
    m.needs[0].value = 0;
    let mut b = Broker::new(vec![m]).expect("corretor");
    let mut caps = Fake::default();
    let pool = [("debug", DEBUG)];
    let r = b.deliver(0, child(0), CONTROL, QUOTAS, &pool, &mut caps);
    assert_eq!(r, Err(DeliverError::BadRights));
    assert!(caps.mints.is_empty());
}

#[test]
fn falha_no_meio_apaga_as_raizes() {
    let mut b = Broker::new(vec![manifest(
        "a",
        &[],
        &["optimus.a.A@1.0", "optimus.a.B@1.0"],
    )])
    .expect("corretor");
    // Mints: controle, cota, provide A; o do provide B falha.
    let mut caps = Fake {
        fail_at: Some(3),
        ..Fake::default()
    };
    assert_eq!(
        b.deliver(0, child(0), CONTROL, QUOTAS, &[], &mut caps),
        Err(DeliverError::Kernel(KError::QuotaExceeded))
    );
    assert_eq!(caps.deleted, caps.endpoints);
    assert_eq!(caps.deleted.len(), 2);
    // Pode tentar de novo: nada ficou preso no corretor.
    caps.fail_at = None;
    assert!(
        b.deliver(0, child(0), CONTROL, QUOTAS, &[], &mut caps)
            .is_ok()
    );
    assert_eq!(
        b.deliver(0, child(0), CONTROL, QUOTAS, &[], &mut caps),
        Err(DeliverError::Busy)
    );
}

#[test]
fn provedor_duplicado_e_recusado() {
    let r = Broker::new(vec![
        manifest("a", &[], &["optimus.x.X@1.0"]),
        manifest("b", &[], &["optimus.x.X@1.1"]),
    ]);
    assert!(matches!(r, Err(DeliverError::DuplicateProvider)));
}

/// T-354: a morte do provedor revoga e apaga a raiz; depois do reinício o
/// cliente reconecta e recebe uma cópia da raiz nova.
#[test]
fn reinicio_revoga_e_o_cliente_reconecta() {
    let mut b = sistema();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    let old = caps.endpoints[0];
    crate::supervisor::revoke_instance(&mut b, 0, &mut caps).expect("revoga");
    assert_eq!(caps.revoked, [old]);
    assert!(caps.deleted.contains(&old));
    let clock = interface_id("optimus.time.Clock", 1);
    sobe(&mut b, 0, &mut caps);
    let new = *caps.endpoints.last().expect("raiz nova");
    assert_ne!(new, old);
    b.connect(badge(1, 1), clock, 0, &mut caps)
        .expect("reconecta");
    let last = caps.mints.last().copied().expect("mint");
    assert_eq!((last.0, last.1, last.2), (new, CLIENT_RIGHTS, badge(1, 1)));
}

#[test]
fn driver_recebe_os_recursos_do_no() {
    let mut b = Broker::new(vec![
        manifest("devmgr", &[], &["optimus.dev.DeviceBus@1.0"]),
        manifest("drv", &["dev:pci:1234:11e8"], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    // O canal de controle do `devmgr` leva `GRANT`; o do driver, não.
    sobe(&mut b, 0, &mut caps);
    assert_eq!(
        caps.sent_to(child(0))[0],
        (CONTROL, Rights::SEND.union(Rights::GRANT), badge(0, 1))
    );
    // Sem os recursos, um driver não parte pelo `deliver` comum.
    let r = b.deliver(1, child(1), CONTROL, QUOTAS, &[], &mut caps);
    assert_eq!(r, Err(DeliverError::NotSupported));
    let (bar, irq) = (Handle::from_raw(40), Handle::from_raw(41));
    let devices = [(bar, 0xB0), (irq, 0x10)];
    let boot = b
        .deliver_driver(1, child(1), CONTROL, QUOTAS, &[], &devices, &mut caps)
        .expect("entrega do driver");
    let sent = caps.sent_to(child(1));
    assert_eq!(sent[0], (CONTROL, Rights::SEND, badge(1, 1)));
    assert_eq!(sent[2..], [(bar, Rights::ALL, 0), (irq, Rights::ALL, 0)]);
    let dev: Vec<(u8, u16, u32)> = boot
        .caps
        .iter()
        .filter(|c| c.kind == KIND_DEV)
        .map(|c| (c.kind, c.index, c.name_hash))
        .collect();
    assert_eq!(dev, [(KIND_DEV, 0, 0xB0), (KIND_DEV, 1, 0x10)]);
}

/// `netd` (0) provê os sockets; `cli` (1) tem `NetAccess` e `semrede` (2)
/// pede o serviço sem política (ADR 0068, item 2).
fn rede() -> Broker {
    Broker::new(vec![
        manifest("netd", &["kernel:debug"], &["optimus.net.Socket@1.0"]),
        manifest(
            "cli",
            &[
                "svc:optimus.net.Socket@1",
                "net:access:connect=tcp:10.0.2.2:47108;conns=4",
            ],
            &[],
        ),
        manifest("semrede", &["svc:optimus.net.Socket@1"], &[]),
    ])
    .expect("corretor")
}

#[test]
fn politica_de_rede_nao_vira_capability_e_o_netd_a_le() {
    let mut b = rede();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    let boot = sobe(&mut b, 1, &mut caps);
    // controle, cota e o endpoint do netd: a política não entra.
    assert_eq!(boot.caps.len(), 3);
    assert_eq!(boot.caps[2].kind, KIND_SVC);
    assert!(b.is_net_server(0) && !b.is_net_server(1));
    assert_eq!(b.net_policy(1), Some("connect=tcp:10.0.2.2:47108;conns=4"));
    // Sem a necessidade: sem política (o netd nega tudo).
    assert_eq!(b.net_policy(2), None);
    assert_eq!(b.net_policy(99), None);
}

#[test]
fn so_quem_prove_mem_e_o_servidor_de_memoria() {
    let b = Broker::new(vec![
        manifest("memd", &[], &["optimus.mem.Mem@1.0"]),
        manifest("hello", &[], &[]),
    ])
    .expect("corretor");
    assert!(b.is_memory_server(0) && !b.is_memory_server(1));
    assert!(!b.is_memory_server(99));
}

#[test]
fn so_quem_prove_infer_e_o_servidor_de_inferencia() {
    let b = Broker::new(vec![
        manifest("oie", &[], &["optimus.ai.Infer@1.0"]),
        manifest("hello", &[], &[]),
    ])
    .expect("corretor");
    assert!(b.is_infer_server(0) && !b.is_infer_server(1));
    assert!(!b.is_infer_server(99));
}

/// Quem pede o `tlsd` leva `SEND|GRANT` (entrega o endpoint do `netd` e os
/// anéis); quem pede o `timed` leva só `SEND` (ADR 0070, item 1).
#[test]
fn clientes_do_tlsd_levam_grant_e_os_do_timed_nao() {
    let mut b = Broker::new(vec![
        manifest("timed", &["kernel:debug"], &["optimus.time.Clock@1.0"]),
        manifest(
            "tlsd",
            &["svc:optimus.time.Clock@1"],
            &["optimus.net.Tls@1.0"],
        ),
        manifest("cli", &["svc:optimus.net.Tls@1"], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    sobe(&mut b, 2, &mut caps);
    let rights_of = |id: u32| -> Vec<Rights> {
        caps.sent_to(child(id))
            .into_iter()
            .filter(|(_, _, badge)| *badge != 0)
            .map(|(_, r, _)| r)
            .collect()
    };
    // O `tlsd` (1) chama o `timed`: só `SEND`; o cliente (2) chama o `tlsd`.
    assert!(rights_of(1).contains(&CLIENT_RIGHTS));
    assert!(rights_of(2).contains(&NET_CLIENT_RIGHTS));
    assert!(!rights_of(1).contains(&NET_CLIENT_RIGHTS));
}

/// Quem pede o `displayd` leva `SEND|GRANT`: entrega o `MemoryObject` da
/// superfície e a `Notification` (ADR 0074, itens 2 e 3).
#[test]
fn clientes_do_displayd_levam_grant() {
    let mut b = Broker::new(vec![
        manifest(
            "displayd",
            &["kernel:debug"],
            &["optimus.display.Surface@1.0"],
        ),
        manifest("cli", &["svc:optimus.display.Surface@1"], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    assert!(
        caps.sent_to(child(1))
            .into_iter()
            .any(|(_, r, badge)| badge != 0 && r == NET_CLIENT_RIGHTS)
    );
}

/// ADR 0082, item 6: a cota de `mem:pages:` chega com a posição dela em
/// `needs`; sem ela, só parte quem a pede com `?`.
#[test]
fn paginas_grandes_so_para_quem_pede() {
    let mut b = Broker::new(vec![
        manifest("modeld", &["mem:pages:64MiB"], &[]),
        manifest("oie", &["kernel:debug?", "mem:pages:64MiB?"], &[]),
        manifest("timed", &[], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    let mut tenta = |id, pages| {
        let quotas = Quotas { pages, ..QUOTAS };
        let r = b.deliver(id, child(id), CONTROL, quotas, &[], &mut caps);
        r.map(|boot| {
            let mem = boot.caps.iter().filter(|c| c.kind == KIND_MEM);
            mem.map(|c| c.index).collect::<Vec<u16>>()
        })
    };
    assert_eq!(tenta(0, None), Err(DeliverError::MissingPages));
    assert_eq!(tenta(0, Some(PAGES)), Ok(vec![QUOTA_INDEX, 0]));
    assert_eq!(tenta(1, None), Ok(vec![QUOTA_INDEX]));
    assert_eq!(tenta(1, Some(PAGES)), Ok(vec![QUOTA_INDEX, 1]));
    // Quem não pede não recebe, mesmo que o `svcmgr` se engane.
    assert_eq!(tenta(2, Some(PAGES)), Ok(vec![QUOTA_INDEX]));
}

/// ADR 0097, item 2: um perfil só para a máquina, o mais alto cuja soma
/// cabe na reserva; o Lite quando nenhum outro cabe.
#[test]
fn o_perfil_e_o_mais_alto_que_cabe() {
    let mut b = Broker::new(vec![
        manifest(
            "modeld",
            &["mem:pages:228MiB", "mem:pages:medio:1092MiB"],
            &[],
        ),
        manifest(
            "oie",
            &["mem:pages:62MiB?", "mem:pages:basico:1360MiB?"],
            &[],
        ),
        manifest("timed", &[], &[]),
    ])
    .expect("corretor");
    let mut escolhe = |reserva: u64| {
        let (perfil, bytes) = b.choose_profile(|bytes| bytes <= reserva << 20);
        (perfil, bytes >> 20)
    };
    assert_eq!(escolhe(8000), (Profile::Basico, 1092 + 1360));
    assert_eq!(escolhe(2452), (Profile::Basico, 2452));
    assert_eq!(escolhe(2451), (Profile::Medio, 1092 + 62));
    assert_eq!(escolhe(1153), (Profile::Lite, 290));
    // Nem o Lite cabe: fica ele, e cada um recebe ou não como antes.
    assert_eq!(escolhe(0), (Profile::Lite, 290));
}

/// Só a cota do perfil escolhido chega, uma vez, e o `?` que vale é o dela.
#[test]
fn entrega_as_paginas_do_perfil() {
    let needs = ["mem:pages:64MiB?", "mem:pages:medio:128MiB"];
    let mut b = Broker::new(vec![
        manifest("modeld", &needs, &[]),
        manifest("oie", &["mem:pages:medio:64MiB"], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    let tenta = |b: &mut Broker, caps: &mut Fake, id, pages| {
        let quotas = Quotas { pages, ..QUOTAS };
        let r = b.deliver(id, child(id), CONTROL, quotas, &[], caps);
        b.retire(id);
        r.map(|boot| {
            let mem = boot.caps.iter().filter(|c| c.kind == KIND_MEM);
            mem.map(|c| c.index).collect::<Vec<u16>>()
        })
    };
    assert_eq!(b.pages(0).map(|n| n.value >> 20), Some(64));
    assert_eq!(b.pages(1), None);
    assert_eq!(tenta(&mut b, &mut caps, 0, None), Ok(vec![QUOTA_INDEX]));
    assert_eq!(
        tenta(&mut b, &mut caps, 0, Some(PAGES)),
        Ok(vec![QUOTA_INDEX, 0])
    );
    assert_eq!(tenta(&mut b, &mut caps, 1, None), Ok(vec![QUOTA_INDEX]));

    b.choose_profile(|_| true);
    assert_eq!(b.pages(0).map(|n| n.value >> 20), Some(128));
    assert_eq!(
        tenta(&mut b, &mut caps, 0, None),
        Err(DeliverError::MissingPages)
    );
    assert_eq!(
        tenta(&mut b, &mut caps, 0, Some(PAGES)),
        Ok(vec![QUOTA_INDEX, 1])
    );
    assert_eq!(
        tenta(&mut b, &mut caps, 1, Some(PAGES)),
        Ok(vec![QUOTA_INDEX, 0])
    );
}

#[test]
fn depende_so_pelo_svc_obrigatorio() {
    let b = Broker::new(vec![
        manifest("modeld", &["mem:pages:64MiB"], &["optimus.ai.Model@1"]),
        manifest("oie", &["svc:optimus.ai.Model@1"], &["optimus.ai.Infer@1"]),
        manifest("router", &["svc:optimus.ai.Infer@1?"], &[]),
        manifest("timed", &[], &[]),
    ])
    .expect("corretor");
    assert!(b.depends_on(1, &[0]));
    assert!(!b.depends_on(1, &[2, 3]));
    assert!(!b.depends_on(2, &[1]));
    assert!(!b.depends_on(3, &[0, 1]));
    assert!(!b.depends_on(1, &[]));
}

fn grant(b: &Broker, badge: Badge) -> Option<(&str, bool)> {
    b.folder(badge).map(|f| (f.path, f.write))
}

/// `optfs` (0) provê o `Directory`; `cli` (1) pede duas pastas e `sem` (2),
/// nenhuma (ADR 0083, item 2).
fn arquivos() -> Broker {
    Broker::new(vec![
        manifest("optfs", &[], &["optimus.fs.Directory@1.0"]),
        manifest(
            "cli",
            &["fs:dir:/data/ai:rw", "fs:dir:/data/casa/docs:ro"],
            &[],
        ),
        manifest("sem", &[], &[]),
    ])
    .expect("corretor")
}

#[test]
fn cada_pasta_ganha_um_endpoint_com_o_badge_dela() {
    let mut b = arquivos();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    let boot = sobe(&mut b, 1, &mut caps);
    let folders: Vec<(u16, u32)> = boot
        .caps
        .iter()
        .filter(|c| c.kind == KIND_FS)
        .map(|c| (c.index, c.name_hash))
        .collect();
    assert_eq!(
        folders,
        [
            (0, name_hash("/data/ai")),
            (1, name_hash("/data/casa/docs"))
        ]
    );
    let sent: Vec<(Rights, Badge)> = caps.sent_to(child(1))[2..]
        .iter()
        .map(|&(_, r, b)| (r, b))
        .collect();
    let (ai, docs) = (
        folder_badge(badge(1, 1), 0, 0),
        folder_badge(badge(1, 1), 1, 0),
    );
    assert_eq!(sent, [(CLIENT_RIGHTS, ai), (CLIENT_RIGHTS, docs)]);
    assert_eq!(grant(&b, ai), Some(("ai", true)));
    assert_eq!(grant(&b, docs), Some(("casa/docs", false)));
    assert!(b.is_file_server(0) && !b.is_file_server(1));
    // Badge sem pasta, de uma necessidade que não é `fs:` (a cota) ou que não
    // existe: nada.
    for bad in [
        badge(1, 1),
        folder_badge(badge(1, 1), 2, 0),
        folder_badge(badge(1, 1), 9, 0),
        folder_badge(badge(2, 1), 0, 0),
        folder_badge(badge(7, 1), 0, 0),
    ] {
        assert_eq!(grant(&b, bad), None, "{bad:#x}");
    }
    // Instância nova: o badge velho não vale mais.
    b.retire(1);
    assert_eq!(grant(&b, ai), None);
}

#[test]
fn a_origem_fixada_no_manifesto_vai_no_badge() {
    let mut b = Broker::new(vec![
        manifest("optfs", &[], &["optimus.fs.Directory@1.1"]),
        manifest("web", &["fs:dir:/data/casa/web:rw:external"], &[]),
    ])
    .expect("corretor");
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    sobe(&mut b, 1, &mut caps);
    let want = folder_badge(badge(1, 1), 0, 8);
    let sent = caps.sent_to(child(1));
    assert_eq!(sent.last().map(|s| s.2), Some(want));
    assert_eq!(want >> oman::ORIGIN_SHIFT, 8);
    assert_eq!(grant(&b, want), Some(("casa/web", true)));
}

#[test]
fn sem_fs_nao_ha_endpoint() {
    let mut b = arquivos();
    let mut caps = Fake::default();
    sobe(&mut b, 0, &mut caps);
    let boot = sobe(&mut b, 2, &mut caps);
    assert!(
        boot.caps
            .iter()
            .all(|c| c.kind != KIND_FS && c.kind != KIND_SVC)
    );
    let dir = interface_id(oman::DIRECTORY, 1);
    let r = b.connect(badge(2, 1), dir, 0, &mut caps);
    assert_eq!(r, Err(SvcError::NotInManifest));
    // Quem pede pasta também não ganha o `Directory` por `connect`.
    let r = b.connect(badge(1, 1), dir, 0, &mut caps);
    assert_eq!(r, Err(SvcError::NotInManifest));
    assert!(b.depends_on(1, &[0]) && !b.depends_on(2, &[0]));
}
