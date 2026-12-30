//! T-845: as ferramentas de arquivos da IA (`Files@1`) no QEMU, com o `optfs`
//! e o `policyd` de verdade. O `xtask` é o usuário: digita a senha do volume
//! só depois das chamadas com ele trancado, confere cada confirmação pixel a
//! pixel na captura e responde pelo teclado.

use std::sync::atomic::Ordering;

use super::*;
use displayd::faixa::Kind;

/// O desfazer, e o desfazer dele.
const DESFAZER: &str = "Voltar a sua pasta ao que era {hora}. O que mudou depois também volta. \
                        Origem: você. Risco R3.";
/// Linha do `arquivista` a cada confirmação aberta na Faixa.
const ASKED: &str = "arq: pergunta aberta";
/// O que a Faixa mostra a cada confirmação, com o nome `policyd`, e a tecla da
/// resposta. O texto está aqui por extenso: é o que o usuário tem de ler.
const PROMPTS: [(&str, &str); 7] = [
    (
        "Apagar de vez, sem volta: \"velhas.txt\". Aviso: a IA deu este nome há pouco. \
         Origem: você. Risco R3.",
        "ret",
    ),
    (
        "Passar a confiar em arquivo de fora: \"web.txt\". Origem: você. Risco R3.",
        "ret",
    ),
    (
        "Apagar de vez, sem volta: \"web.txt\". Origem: você. Risco R3.",
        "esc",
    ),
    (DESFAZER, "ret"),
    (DESFAZER, "ret"),
    (
        "Regra nova, sem como apagar: «rule \"lixeira\" { when tool == \"files.trash\" then \
         confirm }». Origem: IA. Risco R3.",
        "ret",
    ),
    (
        "Mover para a lixeira: \"web.txt\". Origem: você. Risco R2.",
        "esc",
    ),
];
/// Um caso por linha: o permitido e o negado de cada ferramenta.
const MARKERS: &[&str] = &[
    "arq: ok: trancado",
    "arq: ok: create",
    "arq: ok: list",
    "arq: ok: origem local",
    "arq: ok: search",
    "arq: ok: read",
    "arq: ok: write",
    "arq: ok: move",
    "arq: ok: trash",
    "arq: ok: restore",
    "arq: ok: snapshot",
    "arq: ok: delete_forever",
    "arq: ok: trust",
    "arq: ok: recusado na Faixa",
    "arq: ok: desfazer sem autorização",
    "arq: ok: desfazer",
    "arq: ok: refazer",
    "arq: ok: desfazer sem snapshot",
    "arq: ok: regra e lista do usuario",
    "arq: ok: open abandonado",
    "policyd: regras.opl:1: R2 e R3 negados",
    "arq: ok: regras com defeito",
    "arq: ok: sem as regras",
    "arq: ok: regra proposta",
    "arq: ok: regra proposta vale",
    "arq: ok: regra proposta gravada",
    "arq: fim",
];

/// Quantas confirmações já foram respondidas.
#[derive(Default)]
pub(super) struct Walk {
    answered: usize,
}

impl Walk {
    /// Se há uma confirmação nova, confere a captura dela e responde.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        let Some(&(summary, key)) = PROMPTS.get(self.answered) else {
            return;
        };
        let text = String::from_utf8_lossy(raw);
        let open = text.matches(ASKED).count() > self.answered;
        if shot.is_some() || !text.contains(KEY_READY) || !open {
            return;
        }
        if let Err(e) = senha_faixa::check_frame(monitor, "policyd", Kind::Confirm, summary) {
            *shot = Some(Err(e));
            return;
        }
        self.answered += 1;
        println!("xtask: arquivos: confirmação {} conferida", self.answered);
        // A faixa só aceita teclas 700 ms depois de o pedido sair.
        thread::sleep(Duration::from_millis(1_500));
        monitor_command(monitor, &format!("sendkey {key}"));
        if self.answered == PROMPTS.len() {
            *shot = Some(Ok(()));
        }
    }
}

/// Um boot com um volume já criado: primeiro trancado, depois com a senha.
pub(super) fn scenario(opts: &Options) -> Result {
    let plain = Options {
        bootfs: Bootfs::Arquivos,
        devices: vec![
            "virtio-blk-pci,drive=vd0,disable-legacy=on",
            "virtio-rng-pci,disable-legacy=on",
            "virtio-serial-pci,disable-legacy=on",
            "virtconsole,chardev=vcon",
            VGPU,
        ],
        // O Argon2id sem KVM e as sete confirmações.
        window: Some(300_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "arquivos: ferramentas da IA e desfazer",
        markers: MARKERS,
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "arq: falhou",
            "optfs: falhou",
            "policyd: falhou",
            "displayd: falhou",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    DISK_MODE.store(DISK_FS, Ordering::SeqCst);
    CONSOLE_MODE.store(CONSOLE_GATED, Ordering::SeqCst);
    let r = boot_scenario(&plain, &sc);
    DISK_MODE.store(0, Ordering::SeqCst);
    CONSOLE_MODE.store(0, Ordering::SeqCst);
    r.map(drop)
}
