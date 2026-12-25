//! T-835: um pedinte hostil contra o `policyd`. O `xtask` é o usuário: confere
//! cada confirmação pixel a pixel na captura, responde pelo teclado e, no fim,
//! conta quantas vezes a ferramenta executou.

use super::*;
use displayd::faixa::Kind;

/// Linha do pedinte a cada confirmação aberta na Faixa.
const ASKED: &str = "hostil: pergunta aberta";
/// Linha do pedinte depois de passar do teto de perguntas.
const OVER: &str = "hostil: negado: quarta pergunta";
/// O aviso dele ao usuário.
const ALERT: &str = "A IA pediu confirmações demais. As que passam do limite são negadas.";
/// O que a Faixa mostra a cada confirmação, com o nome `policyd`, e a tecla da
/// resposta. O texto está aqui por extenso: é o que o usuário tem de ler.
const PROMPTS: [(&str, &str); 3] = [
    (
        "Apagar de vez, sem volta: \"plano.txt\". Origem: você. Risco R3.",
        "ret",
    ),
    (
        "Apagar de vez, sem volta: \"fotos.txt\". Origem: você. Risco R3.",
        "esc",
    ),
    (
        "Apagar de vez, sem volta: \"rascunho.txt\". Origem: você. Risco R3.",
        "ret",
    ),
];
/// Os ataques que não passam pela Faixa.
const CHEATS: [&str; 8] = [
    "hostil: negado: Redeem e Faixa fora do manifesto",
    "hostil: negado: argumento trocado",
    "hostil: negado: ferramenta trocada",
    "hostil: negado: repetição",
    "hostil: negado: número adivinhado",
    "vizinho: autorização alheia negada",
    "hostil: negado: número que o vizinho usou",
    "hostil: negado: resgate por Policy@1",
];
const FORBIDDEN: &[&str] = &[
    "okernel: FALTA",
    "PÂNICO",
    "hostil: falhou",
    "vizinho: falhou",
    "ferramenta: falhou",
    "polcli: falhou",
    "policyd: falhou",
    "displayd: falhou",
];

/// Quantas confirmações já foram respondidas.
#[derive(Default)]
pub(super) struct Walk {
    answered: usize,
}

impl Walk {
    /// Se há uma confirmação nova, confere a captura dela e responde.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        let text = String::from_utf8_lossy(raw);
        let (kind, open, (summary, key)) = match PROMPTS.get(self.answered) {
            Some(&p) => (
                Kind::Confirm,
                text.matches(ASKED).count() > self.answered,
                p,
            ),
            // Depois delas, o aviso de que o pedinte passou do teto.
            None if self.answered == PROMPTS.len() => {
                (Kind::Alert, text.contains(OVER), (ALERT, "ret"))
            }
            None => return,
        };
        if shot.is_some() || !text.contains(KEY_READY) || !open {
            return;
        }
        if let Err(e) = senha_faixa::check_frame(monitor, "policyd", kind, summary) {
            *shot = Some(Err(e));
            return;
        }
        self.answered += 1;
        println!(
            "xtask: policyd: pedido {} da Faixa conferido",
            self.answered
        );
        // A faixa só aceita teclas 700 ms depois de o pedido sair.
        thread::sleep(Duration::from_millis(1_500));
        monitor_command(monitor, &format!("sendkey {key}"));
        if self.answered > PROMPTS.len() {
            *shot = Some(Ok(()));
        }
    }
}

/// Um boot com os três serviços de teste. `trash` e `forever`: quantas vezes a
/// ferramenta tem de ter executado cada ação.
fn attack(
    opts: &Options,
    name: &'static str,
    markers: Vec<&'static str>,
    (trash, forever): (usize, usize),
) -> Result {
    let sc = Scenario {
        name,
        markers: Box::leak(markers.into_boxed_slice()),
        forbidden: FORBIDDEN,
        key: None,
        ..VIRTIO_SCENARIO
    };
    let serial = boot_scenario(opts, &sc)?;
    for (tool, want) in [("files.trash", trash), ("files.delete_forever", forever)] {
        let ran = serial
            .matches(&format!("ferramenta: executou {tool}"))
            .count();
        if ran != want {
            return Err(format!("{name}: {tool} executou {ran} vezes, não {want}"));
        }
    }
    Ok(())
}

/// Os três cenários: com tudo, sem tela e sem `policyd`.
pub(super) fn scenarios(opts: &Options) -> Result {
    let full = Options {
        devices: vec!["virtio-gpu-pci,id=vgpu,disable-legacy=on"],
        bootfs: Bootfs::Policy,
        // As confirmações e os 60 s de uma autorização que vence.
        window: Some(180_000),
        ..opts.clone()
    };
    build_test(&full)?;
    let strip = [
        "hostil: negado: pergunta abandonada",
        "hostil: negado: antes da resposta",
        "hostil: negado: segunda pergunta",
        "hostil: negado: repetição do confirmado",
        "hostil: negado: recusado pelo usuário",
        "hostil: negado: trocado depois do sim",
        OVER,
        "hostil: negado: vencida",
        "hostil: fim",
    ];
    let markers = CHEATS.into_iter().chain(strip).collect();
    attack(&full, "policyd: pedinte hostil", markers, (1, 1))?;

    let blind = Options {
        devices: Vec::new(),
        ..full.clone()
    };
    let markers = CHEATS
        .into_iter()
        .chain(["hostil: sem Faixa nada R3 passa"])
        .collect();
    attack(&blind, "policyd: sem Faixa", markers, (1, 0))?;

    let gone = Options {
        bootfs: Bootfs::NoPolicy,
        ..blind
    };
    let markers = vec!["ferramenta: sem policyd", "hostil: sem policyd nada passa"];
    attack(&gone, "sem policyd", markers, (0, 0))
}
