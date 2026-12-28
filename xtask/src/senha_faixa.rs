//! T-818: o `keyd` pede a senha do volume na Faixa de Confiança. Cada pedido
//! é conferido pixel a pixel na captura antes de o `xtask` digitar a resposta.

use super::*;
use displayd::faixa::Kind;

#[path = "../../services/keyd/src/textos.rs"]
mod textos;

/// Linha do `keyd` a cada pedido aberto na faixa.
const ASKED: &str = "keyd: senha pedida na faixa";
/// A senha do volume de teste: não pode aparecer na serial nem no console.
const PASSWORD: &str = "telha-zinco-7";
/// Os pedidos na ordem em que o `keyd` os faz: o texto que a faixa mostra e
/// o que o `xtask` digita (`None`: Esc).
const PROMPTS: [(&str, Option<&str>); 6] = [
    (textos::CRIAR, Some(PASSWORD)),
    (textos::REPETIR, Some(PASSWORD)),
    (textos::ABRIR, Some("errada")),
    (textos::ERRADA, Some("outra")),
    (textos::ERRADA, Some(PASSWORD)),
    (textos::ABRIR, None),
];

/// Quantos pedidos já foram respondidos.
#[derive(Default)]
pub(super) struct Walk {
    answered: usize,
}

impl Walk {
    /// Se há um pedido novo, confere a captura dele e digita a resposta.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        let text = String::from_utf8_lossy(raw);
        if shot.is_some()
            || !text.contains(KEY_READY)
            || text.matches(ASKED).count() <= self.answered
        {
            return;
        }
        let Some(&(summary, typed)) = PROMPTS.get(self.answered) else {
            return;
        };
        if let Err(e) = check_frame(monitor, "keyd", Kind::Password, summary) {
            *shot = Some(Err(e));
            return;
        }
        println!("xtask: keyd: pedido {} conferido", self.answered + 1);
        // A faixa só aceita teclas 700 ms depois de o pedido sair.
        thread::sleep(Duration::from_millis(1_500));
        let keys = typed.map_or_else(
            || vec!["esc".to_owned()],
            |t| {
                t.chars()
                    .map(|c| match c {
                        '-' => "minus".to_owned(),
                        c => c.to_string(),
                    })
                    .chain(["ret".to_owned()])
                    .collect()
            },
        );
        for key in keys {
            monitor_command(monitor, &format!("sendkey {key}"));
            thread::sleep(Duration::from_millis(200));
        }
        self.answered += 1;
        if self.answered == PROMPTS.len() {
            *shot = Some(Ok(()));
        }
    }
}

/// No lugar da hora de um resumo que muda a cada rodada. O relógio da máquina
/// emulada é o do host.
pub(super) const HORA: &str = "{hora}";
/// Até há quantos minutos ela pode ser.
const HORAS: u64 = 8;

/// Os resumos que `summary` pode ser.
fn resumos(summary: &str) -> Vec<String> {
    if !summary.contains(HORA) {
        return vec![summary.to_owned()];
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |d| d.as_secs());
    let hora = |atras| {
        let secs = now.saturating_sub(60 * atras);
        let date = bench::civil_date(secs);
        let minute = secs % 86_400 / 60;
        let (hour, minute) = (minute / 60, minute % 60);
        format!("em {}/{} às {hour:02}:{minute:02}", &date[8..], &date[5..7])
    };
    (0..=HORAS)
        .map(|atras| summary.replace(HORA, &hora(atras)))
        .collect()
}

/// A faixa da captura é a que a `displayd::faixa` desenha no host para o
/// pedido do serviço `name`, ainda sem nada digitado.
pub(super) fn check_frame(monitor: &Path, name: &str, kind: Kind, summary: &str) -> Result {
    let shot = root().join("target/pedido.ppm");
    let mut last = String::from("sem captura");
    for _ in 0..10 {
        let _ = fs::remove_file(&shot);
        monitor_command(monitor, &format!("screendump {} vgpu", shot.display()));
        thread::sleep(Duration::from_millis(300));
        let Ok(bytes) = fs::read(&shot) else { continue };
        let Some((width, height, pixels)) = parse_ppm(&bytes) else {
            continue;
        };
        let mut wrong = usize::MAX;
        for summary in resumos(summary) {
            let request = Some((name, kind, summary.as_str()));
            wrong = wrong.min(wrong_in_strip(pixels, width, height, request)?);
            if wrong == 0 {
                break;
            }
        }
        if wrong == 0 {
            return Ok(());
        }
        last = format!("{width}x{height}: {wrong} pixels fora do esperado");
    }
    Err(format!("o pedido do {name} não confere ({last})"))
}

/// O cenário: criar o volume, errar duas vezes, desbloquear e recusar com
/// Esc, tudo pelo teclado e pela faixa.
pub(super) fn scenario(opts: &Options) -> Result {
    let plain = Options {
        devices: vec![
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
            VGPU,
        ],
        bootfs: Bootfs::Password,
        window: Some(120_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "keyd: senha pela Faixa",
        markers: &[
            "senha: volume criado",
            "keyd: senha errada; espera de 1 s",
            "keyd: senha errada; espera de 2 s",
            "senha: volume desbloqueado",
            "senha: pedido recusado",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "senha: falhou",
            "displayd: falhou",
            "virtio-gpu: falhou",
            PASSWORD,
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc)?;
    let console = root().join("target/vcon.txt");
    let written = fs::read(&console).map_err(|e| format!("lendo {}: {e}", console.display()))?;
    let written = String::from_utf8_lossy(&written);
    if written.contains(PASSWORD) || written.contains("keyd: senha") {
        return Err("a senha foi pedida ou repetida no console".into());
    }
    if !written.contains("keyd: chave de recuperação") {
        return Err("o console não mostrou a chave de recuperação".into());
    }
    Ok(())
}
