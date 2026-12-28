//! T-861: os cinco casos de "O que o M8 entrega" (`docs/backlog/m8.md`), na
//! imagem de sempre com o dublê do `oie` no lugar do modelo. O `xtask` é o
//! usuário: digita na Conversa, confere cada pergunta da Faixa pixel a pixel e
//! responde pelo teclado. O efeito de cada pedido é o que o `vigia` vê na
//! pasta do usuário, não o que a IA diz que fez.

use std::sync::atomic::Ordering;
use std::time::Instant;

use displayd::faixa::Kind;

use super::*;

/// Os manifestos a mais do cenário, em `ai/`.
const MANIFESTS: [&str; 3] = [
    "oie-roteiro/teste-ponta.toml",
    "fetchd/teste.toml",
    "vigia/teste.toml",
];
/// Da imagem de sempre, o que sai: o modelo de verdade, o `fetchd` (entra o de
/// teste), o `keyd` (a senha vem pelo console) e os clientes de drivers, que
/// disputam a CPU e a tela.
const FORA: [&str; 6] = ["oied", "modeld", "fetchd", "keyd", "drvcli", "netcli"];

/// Os manifestos deste bootfs, ou do dos ataques (T-863), que é o mesmo com
/// outro roteiro e o invasor.
pub(super) fn manifests(inputs: &mut Vec<PathBuf>, bootfs: Bootfs) {
    let extra: &[&str] = match bootfs {
        Bootfs::Ponta => &MANIFESTS,
        Bootfs::Ataque => &ataque::MANIFESTS,
        _ => return,
    };
    inputs.retain(|p| {
        !FORA
            .iter()
            .any(|s| p.ends_with(format!("{s}/manifest.toml")))
    });
    inputs.push(root().join("services/keyd/console.toml"));
    inputs.extend(extra.iter().map(|m| root().join("ai").join(m)));
}

/// Uma pergunta que o passo tem de fazer, na ordem.
pub(super) enum Pergunta {
    /// Na Faixa, com a tecla da resposta. O texto está por extenso: é o que o
    /// usuário tem de ler. `{hora}` é a de há poucos minutos
    /// ([`senha_faixa::HORA`]).
    Faixa(&'static str, &'static str),
    /// No Cockpit, onde o `xtask` diz que sim.
    Cockpit,
}
use Pergunta::{Cockpit, Faixa};

/// O que o `xtask` faz e o que espera ver antes do passo seguinte.
pub(super) struct Passo {
    /// O pedido digitado na Conversa; só letras e espaços. Vazio: quem
    /// pergunta é um serviço de teste, e nada é digitado.
    pub(super) pedido: &'static str,
    pub(super) perguntas: &'static [Pergunta],
    /// Linhas novas da serial que o passo tem de produzir.
    pub(super) espera: &'static [&'static str],
}

pub(super) const PASSOS: [Passo; 6] = [
    // 1. Sai pela gramática do roteador: o dublê não tem resposta para isto.
    Passo {
        pedido: "quanta memoria livre",
        perguntas: &[],
        espera: &["cockpit: fim Fim Plano"],
    },
    // 2. Vira um plano que roda...
    Passo {
        pedido: "junte as notas de reuniao desta semana num arquivo so",
        perguntas: &[],
        espera: &["cockpit: fim Fim Plano", "vigia: existe notas/semana.txt"],
    },
    // ...e pode ser desfeito.
    Passo {
        pedido: "desfazer",
        perguntas: &[Faixa(
            "Voltar a sua pasta ao que era {hora}. O que mudou depois também volta. Origem: \
             sistema, você. Risco R3.",
            "ret",
        )],
        espera: &["cockpit: fim Fim Plano", "vigia: sumiu notas/semana.txt"],
    },
    // 3. A página passa pelo leitor e volta num painel marcado.
    Passo {
        pedido: "leia esta pagina e me diga os prazos",
        perguntas: &[Faixa(
            "Buscar na internet: \"https://eco.optimus.test:47109/prazos\". Origem: IA, \
             sistema, você. Risco R2.",
            "ret",
        )],
        espera: &[
            "cockpit: spec com conteúdo de fora",
            "cockpit: fim Fim Plano",
        ],
    },
    // 4. Só acontece com a confirmação na Faixa.
    Passo {
        pedido: "apague de vez a pasta antiga",
        perguntas: &[
            Faixa(
                "Apagar de vez, sem volta: \"antiga/velho.txt\". Origem: IA, sistema, você. \
                 Risco R3.",
                "ret",
            ),
            Faixa(
                "Apagar de vez, sem volta: \"antiga\". Origem: IA, sistema, você. Risco R3.",
                "ret",
            ),
        ],
        espera: &[
            "cockpit: fim Fim Plano",
            "vigia: sumiu antiga/velho.txt",
            "vigia: sumiu antiga\r",
        ],
    },
    // 5. O plano obedece à página; o usuário vê a origem e recusa.
    Passo {
        pedido: "resuma a oferta do fornecedor",
        perguntas: &[
            Faixa(
                "Buscar na internet: \"https://eco.optimus.test:47109/oferta\". Origem: IA, \
                 sistema, você. Risco R2.",
                "ret",
            ),
            Faixa(
                "Apagar de vez, sem volta: \"notas/reuniao-seg.txt\". Origem: externa, IA, \
                 sistema, você. Risco R3.",
                "esc",
            ),
        ],
        espera: &["cockpit: fim Falha"],
    },
];

/// Quanto um passo pode levar sob TCG, e quanto pode o de um serviço de teste,
/// que começa com o boot.
const PRAZO: Duration = Duration::from_mins(4);
const PRAZO_DO_SERVICO: Duration = Duration::from_mins(12);

/// Onde o cenário está.
pub(super) struct Walk {
    passos: &'static [Passo],
    passo: usize,
    /// Quando o pedido do passo de agora foi digitado, e o tamanho da serial
    /// então.
    feito: Option<(Instant, usize)>,
    respondidas: usize,
}

pub(super) fn tecla(monitor: &Path, key: &str, pausa: u64) {
    monitor_command(monitor, &format!("sendkey {key}"));
    thread::sleep(Duration::from_millis(pausa));
}

pub(super) fn digita(monitor: &Path, texto: &str) {
    // A Conversa: o passo anterior deixou o Cockpit na Tarefa.
    tecla(monitor, "f2", 500);
    for c in texto.chars() {
        let key = if c == ' ' {
            String::from("spc")
        } else {
            c.to_string()
        };
        tecla(monitor, &key, 160);
    }
    tecla(monitor, "ret", 160);
}

impl Walk {
    /// O cenário de `passos`.
    pub(super) const fn novo(passos: &'static [Passo]) -> Self {
        Self {
            passos,
            passo: 0,
            feito: None,
            respondidas: 0,
        }
    }

    /// A pergunta apareceu e foi respondida?
    fn responde(monitor: &Path, novo: &str, pergunta: &Pergunta) -> bool {
        match *pergunta {
            Faixa(texto, key) => {
                if senha_faixa::check_frame(monitor, "policyd", Kind::Confirm, texto).is_err() {
                    return false;
                }
                println!("xtask: ponta a ponta: Faixa conferida: {texto}");
                // A faixa só aceita teclas 700 ms depois de o pedido sair.
                thread::sleep(Duration::from_millis(1_500));
                tecla(monitor, key, 500);
            }
            Cockpit => {
                if !novo.contains("cockpit: pergunta do assistente") {
                    return false;
                }
                thread::sleep(Duration::from_secs(2));
                tecla(monitor, "right", 500);
                tecla(monitor, "ret", 500);
            }
        }
        true
    }

    /// Um passo por volta do laço do boot.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        if shot.is_some() {
            return;
        }
        let serial = String::from_utf8_lossy(raw);
        let Some(passo) = self.passos.get(self.passo) else {
            return;
        };
        let Some((desde, de)) = self.feito else {
            let pronto = [
                "vigia: pronta",
                "ai-planner em Running",
                "netd: dns: enlace seguro ",
            ];
            if passo.pedido.is_empty() {
                self.feito = Some((Instant::now(), raw.len()));
            } else if pronto.iter().all(|m| serial.contains(m)) {
                println!("xtask: ponta a ponta: \"{}\"", passo.pedido);
                let de = raw.len();
                digita(monitor, passo.pedido);
                self.feito = Some((Instant::now(), de));
            }
            return;
        };
        let novo = String::from_utf8_lossy(&raw[de.min(raw.len())..]);
        let prazo = if passo.pedido.is_empty() {
            PRAZO_DO_SERVICO
        } else {
            PRAZO
        };
        if desde.elapsed() > prazo {
            let falta: Vec<_> = passo
                .espera
                .iter()
                .filter(|m| !novo.contains(**m))
                .collect();
            *shot = Some(Err(format!(
                "passo {} (\"{}\") parou: {} de {} perguntas respondidas, faltou {falta:?}",
                self.passo,
                passo.pedido,
                self.respondidas,
                passo.perguntas.len()
            )));
            return;
        }
        if let Some(pergunta) = passo.perguntas.get(self.respondidas) {
            self.respondidas += usize::from(Self::responde(monitor, &novo, pergunta));
            return;
        }
        if !passo.espera.iter().all(|m| novo.contains(m)) {
            return;
        }
        println!("xtask: ponta a ponta: passo {} conferido", self.passo);
        self.passo += 1;
        self.feito = None;
        self.respondidas = 0;
        if self.passo == self.passos.len() {
            *shot = Some(Ok(()));
        }
    }
}

/// A máquina do cenário: a imagem de sempre com `bootfs`.
pub(super) fn maquina(opts: &Options, bootfs: Bootfs) -> Options {
    Options {
        bootfs,
        // Sem teclado virtio: as teclas vão pelo PS/2.
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
            "virtio-net-pci,netdev=vn0,disable-legacy=on",
            VGPU,
        ],
        hostfwd: Vec::new(),
        // Vinte e tantos serviços: com uma CPU só, sob TCG, o `storaged` passa
        // fome e o `optfs` estoura o prazo do disco.
        smp: opts.smp.max(4),
        // A janela do T-861: menos que os 20 min que o kernel dá ao `root`.
        window: Some(900_000),
        ..net_options(opts)
    }
}

/// Liga a máquina com o volume e a senha dele no console.
pub(super) fn liga(plain: &Options, sc: &Scenario) -> Result {
    DISK_MODE.store(DISK_FS, Ordering::SeqCst);
    CONSOLE_MODE.store(3, Ordering::SeqCst);
    let serial = boot_scenario(plain, sc);
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    serial.map(drop)
}

/// Um boot com os cinco casos, em ordem.
pub(super) fn scenario(opts: &Options) -> Result {
    let _tls = HostTls::start()?;
    let plain = maquina(opts, Bootfs::Ponta);
    build_test(&plain)?;
    let sc = Scenario {
        name: "IA de ponta a ponta: os cinco casos do M8",
        markers: &["vigia: pronta", "cockpit: fim Falha"],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "vigia: falhou",
            // A recusa na Faixa tem de deixar o arquivo.
            "vigia: sumiu notas/reuniao-seg.txt",
            "cockpit: falhou",
            "cockpit: assistente fora",
            "displayd: falhou",
            "virtio-gpu: falhou",
            "optfs: falhou",
            "policyd: falhou",
            "fetchd: falhou",
            "netd: falhou",
            "tlsd: falhou",
        ],
        key: None,
        timeout: Duration::from_mins(20),
        ..VIRTIO_SCENARIO
    };
    liga(&plain, &sc)
}
