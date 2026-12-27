//! T-852: o `web.fetch` contra o `tlshost`. O `fetch-teste` faz o `ai-exec` e
//! o `xtask` é o usuário: confere cada pergunta pixel a pixel na Faixa e
//! confirma pelo teclado.

use super::*;
use displayd::faixa::Kind;

/// O `netd` já resolve pelo DNS seguro. A primeira resposta espera por ele: o
/// prazo do `web.fetch` corre a partir dela, e sob TCG o enlace pode levar mais.
const LINK_UP: &str = "netd: dns: enlace seguro ";
/// Linha do cliente a cada confirmação aberta.
const ASKED: &str = "fetch-teste: pergunta aberta";
/// As URLs que o cliente pede para buscar, na ordem das perguntas.
const URLS: [&str; 5] = [
    "https://eco.optimus.test:47109/pagina",
    "https://eco.optimus.test:47109/pagina",
    "https://eco.optimus.test:47109/interno",
    "https://eco.optimus.test:47109/fora",
    "https://eco.optimus.test:47111/",
];
/// O aceite: uma linha do cliente para cada caso.
const MARKERS: &[&str] = &[
    "fetchd: pronto",
    "fetch-teste: URL com IP recusada",
    "fetch-teste: autorização de outra URL recusada",
    "fetch-teste: autorização gasta",
    "fetch-teste: página externa gravada",
    "fetch-teste: redirecionamento interno",
    "fetch-teste: redirecionamento para fora devolvido",
    // O nome resolveu, e foi o endereço interno que o `netd` barrou.
    "tcp 10.0.2.2:47111 negado (rebinding)",
    "fetch-teste: nome com endereço interno recusado",
    "fetch-teste: página gravada depois da queda",
    "fetch-teste: fim",
];
const FORBIDDEN: &[&str] = &[
    "okernel: FALTA",
    "PÂNICO",
    "fetch-teste: falhou",
    "fetchd: falhou",
    "netd: falhou",
    "tlsd: falhou",
    "policyd: falhou",
    "displayd: falhou",
    "optfs: falhou",
];
/// Os serviços da imagem de sempre que o cenário usa; o `keyd` é o do console.
const SERVICES: [&str; 19] = [
    "memd",
    "logd",
    "timed",
    "devmgr",
    "pcid",
    "acpid",
    "virtio-blk",
    "virtio-rng",
    "virtio-console",
    "virtio-net",
    "virtio-gpu",
    "inputd",
    "i8042d",
    "storaged",
    "optfsd",
    "netd",
    "tlsd",
    "displayd",
    "policyd",
];

/// No bootfs do cenário, só o essencial.
pub(super) fn manifests(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    if bootfs != Bootfs::Web {
        return;
    }
    inputs.retain(|p| {
        SERVICES
            .iter()
            .any(|s| p.ends_with(format!("{s}/manifest.toml")))
    });
    inputs.push(root().join("services/keyd/console.toml"));
    inputs.push(root().join("ai/fetchd/teste.toml"));
    inputs.push(root().join("ai/fetch-teste/teste.toml"));
}

/// Quantas confirmações já foram respondidas.
#[derive(Default)]
pub(super) struct Walk {
    answered: usize,
}

impl Walk {
    /// Se há uma confirmação nova, confere a captura dela e confirma.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        // Depois das cinco, a página de antes: uma vez, ou mais depois da
        // queda do `optfs`.
        let url = URLS.get(self.answered).unwrap_or(&URLS[0]);
        let text = String::from_utf8_lossy(raw);
        let open = text.matches(ASKED).count() > self.answered;
        if shot.as_ref().is_some_and(std::result::Result::is_err)
            || !text.contains(KEY_READY)
            || !text.contains(LINK_UP)
            || !open
        {
            return;
        }
        let summary = format!("Buscar na internet: \"{url}\". Origem: você. Risco R2.");
        if let Err(e) = senha_faixa::check_frame(monitor, "policyd", Kind::Confirm, &summary) {
            *shot = Some(Err(e));
            return;
        }
        self.answered += 1;
        println!("xtask: web: pergunta {} da Faixa conferida", self.answered);
        // A faixa só aceita teclas 700 ms depois de o pedido sair.
        thread::sleep(Duration::from_millis(1_500));
        monitor_command(monitor, "sendkey ret");
        if self.answered > URLS.len() {
            *shot = Some(Ok(()));
        }
    }
}

/// Um boot com rede, o volume de teste e a Faixa.
pub(super) fn scenarios(opts: &Options) -> Result {
    status(cargo().args(["test", "--package", "fetchd"]))?;
    let _tls = HostTls::start()?;
    let web = Options {
        bootfs: Bootfs::Web,
        // Sem teclado virtio: as respostas da Faixa vão pelo PS/2.
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
            "virtio-net-pci,netdev=vn0,disable-legacy=on",
            VGPU,
        ],
        hostfwd: Vec::new(),
        // Cinco perguntas e handshakes de verdade sob TCG.
        window: Some(300_000),
        ..net_options(opts)
    };
    build_test(&web)?;
    let sc = Scenario {
        name: "web.fetch",
        markers: MARKERS,
        forbidden: FORBIDDEN,
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot(&web, &sc)?;
    // Outra vez com o `optfs` morrendo antes da última busca (T-894).
    let web = Options {
        kill: Some("optfs 500 escrita".into()),
        ..web
    };
    build_test(&web)?;
    let sc = Scenario {
        name: "web.fetch depois da queda do optfs",
        ..sc
    };
    boot(&web, &sc)
}

fn boot(web: &Options, sc: &Scenario) -> Result {
    DISK_MODE.store(DISK_FS, Ordering::SeqCst);
    CONSOLE_MODE.store(3, Ordering::SeqCst);
    let serial = boot_scenario(web, sc);
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    serial.map(drop)
}
