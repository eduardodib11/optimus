//! T-919: o `cockpit` morre com um painel fixado e a redução de movimento
//! ligada, e volta com os dois; o "desfazer" do pedido em curso na queda ainda
//! vale. A imagem é a do caos do AI Core: o `vigia-caos` avisa o `svcmgr`
//! quando o plano cria o primeiro arquivo, e o plano fica parado na Faixa.

use std::time::Instant;

use displayd::faixa::Kind;

use super::ponta::{digita, liga, maquina, tecla};
use super::*;

/// Quanto uma etapa pode levar sob TCG.
const PRAZO: Duration = Duration::from_mins(4);

/// Onde o cenário está.
#[derive(Default)]
pub(super) struct Walk {
    etapa: usize,
    /// Quando as teclas da etapa saíram, e o tamanho da serial então.
    feito: Option<(Instant, usize)>,
    /// O sim ao passo que ficou na Faixa já foi dado.
    confirmado: bool,
}

/// A Faixa de `texto` está na tela? Então responde que sim.
fn confirma(monitor: &Path, texto: &str) -> bool {
    if senha_faixa::check_frame(monitor, "policyd", Kind::Confirm, texto).is_err() {
        return false;
    }
    println!("xtask: cockpit guardado: Faixa conferida: {texto}");
    // A faixa só aceita teclas 700 ms depois de o pedido sair.
    thread::sleep(Duration::from_millis(1_500));
    tecla(monitor, "ret", 500);
    true
}

/// O que a etapa digita.
fn teclas(monitor: &Path, etapa: usize) {
    match etapa {
        0 => digita(monitor, "quanta memoria livre"),
        // A Tarefa e o F8 fixam o cartão do pedido.
        1 => {
            tecla(monitor, "f3", 1_000);
            tecla(monitor, "f8", 500);
        }
        2 => digita(monitor, "reduzir movimento"),
        3 => digita(monitor, "limpe o lote um"),
        5 => digita(monitor, "desfazer"),
        _ => {}
    }
}

impl Walk {
    /// Uma etapa por volta do laço do boot.
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        if shot.is_some() {
            return;
        }
        let serial = String::from_utf8_lossy(raw);
        let Some((desde, de)) = self.feito else {
            let pronto = [
                "vigia: pronta",
                "ai-planner em Running",
                "netd: dns: enlace seguro ",
            ];
            if pronto.iter().all(|m| serial.contains(m)) {
                let de = raw.len();
                teclas(monitor, self.etapa);
                self.feito = Some((Instant::now(), de));
            }
            return;
        };
        let novo = String::from_utf8_lossy(&raw[de.min(raw.len())..]);
        if desde.elapsed() > PRAZO {
            let e = format!("cockpit guardado: a etapa {} não terminou", self.etapa);
            println!("xtask: {e}");
            *shot = Some(Err(e));
            return;
        }
        let pronto = match self.etapa {
            1 => novo.contains("cockpit: gravado: 1 fixados 0 atalhos movimento normal"),
            2 => novo.contains("cockpit: gravado: 1 fixados 0 atalhos movimento reduzido"),
            // O `cockpit` novo lê o que o velho gravou.
            3 => {
                novo.contains("svcmgr: mata: cockpit voltou")
                    && novo.contains("cockpit: lido: 1 fixados 0 atalhos movimento reduzido")
            }
            // O plano parado na queda segue com o sim.
            4 => {
                if !self.confirmado {
                    self.confirmado = confirma(
                        monitor,
                        "Mover para a lixeira: \"alvo/um.txt\". Origem: externa, IA, \
                         sistema, você. Risco R2.",
                    );
                }
                self.confirmado && serial.contains("vigia: seguiu um")
            }
            5 => confirma(
                monitor,
                "Voltar a sua pasta ao que era {hora}. O que mudou depois também volta. \
                 Origem: externa, sistema, você. Risco R3.",
            ),
            // A primeira e a última esperam o plano terminar.
            _ => novo.contains("cockpit: fim Fim Plano"),
        };
        if !pronto {
            return;
        }
        println!("xtask: cockpit guardado: etapa {} conferida", self.etapa);
        // A última etapa espera o fim do "desfazer", na serial desde o pedido.
        if self.etapa == 6 {
            *shot = Some(Ok(()));
            return;
        }
        self.etapa += 1;
        if self.etapa == 6 {
            self.feito = Some((Instant::now(), de));
        } else {
            self.feito = None;
        }
    }
}

/// Um boot com uma queda do `cockpit`.
pub(super) fn scenario(opts: &Options) -> Result {
    let _tls = HostTls::start()?;
    let plain = Options {
        kill: Some("cockpit 3000 escrita".into()),
        window: Some(300_000),
        ..maquina(opts, Bootfs::Guardado)
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "cockpit: o guardado volta depois da queda",
        markers: &["svcmgr: mata: cockpit voltou", "cockpit: lido: "],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "vigia: falhou",
            "svcmgr: mata: sem aviso de escrita",
            "svcmgr: mata: cockpit não voltou",
            "cockpit: falhou",
            "displayd: falhou",
            "optfs: falhou",
        ],
        key: None,
        timeout: Duration::from_mins(20),
        ..VIRTIO_SCENARIO
    };
    liga(&plain, &sc)
}
