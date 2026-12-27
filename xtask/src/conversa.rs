//! T-846: a Conversa e o modo Tarefa do `cockpit` ligados ao assistente, na
//! imagem de sempre com o `ai-router` e o `ai-exec` de verdade; o planejador é
//! o de verdade, sobre o dublê do `oie` (`ai/oie-roteiro/roteiro-exec.txt`).
//! O `cockpit` do host recebe o mesmo que o do convidado, e cada captura
//! confere com o quadro dele.

use std::time::Instant;

use cockpit::modo::{Cockpit, Modo};
use oai::anel::{Confianca, Fim, Forma, Motivo};

use super::*;

/// Os manifestos a mais do cenário, em `ai/`.
pub(super) const MANIFESTS: [&str; 2] = ["planner/manifest.toml", "oie-roteiro/teste-exec.toml"];

const RESPOSTA: &str = "Está tudo bem.";
/// O que o `ai-exec` responde quando o `oie` não tem modelo.
pub(super) const SEM_MODELO: &str = "Não concluí: o modelo não está disponível (os \
    comandos do sistema continuam funcionando).";
const PERGUNTA: &str = "Posso seguir?";

/// Códigos do conjunto 1 que o roteiro usa.
const DIREITA: u16 = 0x14d;
const ENTER: u16 = 0x1c;

/// Onde a conversa de teste está.
#[derive(Default)]
pub(super) struct Walk {
    step: usize,
    model: Cockpit,
    /// Quando o passo de agora fez as teclas dele.
    feito: Option<Instant>,
}

/// Digita `texto` e Enter; o modelo guarda o mesmo pedido.
fn pede(monitor: &Path, model: &mut Cockpit, texto: &str) {
    for c in texto.chars() {
        let key = if c == ' ' {
            String::from("spc")
        } else {
            c.to_string()
        };
        monitor_command(monitor, &format!("sendkey {key}"));
        thread::sleep(Duration::from_millis(80));
    }
    monitor_command(monitor, "sendkey ret");
    model.modo = Modo::Conversa;
    model.conversa.dizer(texto.into());
    model.conversa.tirar_envio();
}

/// O que o anel trouxe para o `cockpit`: a resposta e o `FIM`.
pub(super) fn responde(model: &mut Cockpit, texto: &str, motivo: Motivo, forma: Forma) {
    model.conversa.texto(texto.as_bytes());
    model.conversa.fim(Fim {
        motivo,
        forma,
        confianca: Confianca::Alta,
        etiquetas: 0,
        tokens: 0,
    });
}

impl Walk {
    /// Um passo por volta: faz as teclas uma vez e espera a captura conferir
    /// (ou a linha da serial).
    pub(super) fn step(&mut self, monitor: &Path, raw: &[u8], shot: &mut Option<Result>) {
        if shot.is_some() {
            return;
        }
        let serial = String::from_utf8_lossy(raw);
        let Some((nome, state)) = last_frame(raw) else {
            return;
        };
        // O planejador é o último a subir.
        if !serial.contains("ai-planner em Running") {
            return;
        }
        let first = self.feito.is_none();
        if first {
            self.act(monitor);
            self.feito = Some(Instant::now());
            return;
        }
        let pronto = match self.step {
            // Só a serial: os números do `statd` mudam a cada volta.
            4 => serial.matches("cockpit: fim Fim Plano").count() == 2,
            _ => {
                nome == self.model.modo.nome()
                    && match check_cockpit_frame(monitor, (640, 480), &self.model, &state, None) {
                        Ok(()) => true,
                        Err(e) => {
                            println!("xtask: conversa: {e}");
                            false
                        }
                    }
            }
        };
        if !pronto {
            return;
        }
        println!("xtask: conversa: passo {} conferido", self.step);
        self.step += 1;
        self.feito = None;
        if self.step == 5 {
            *shot = Some(Ok(()));
        }
    }

    fn act(&mut self, monitor: &Path) {
        let model = &mut self.model;
        match self.step {
            // A resposta chega em fluxo.
            0 => {
                pede(monitor, model, "me diga se esta tudo bem");
                responde(model, RESPOSTA, Motivo::Fim, Forma::Texto);
            }
            // O dublê fica calado; a tela diz como parar.
            1 => {
                pede(monitor, model, "quero uma nota demorada");
                model.conversa.enviado(2);
            }
            2 => {
                monitor_command(monitor, "sendkey esc");
                responde(model, "Cancelado.", Motivo::Cancelado, Forma::Texto);
            }
            // A pergunta do plano chega como formulário na Tarefa.
            3 => {
                pede(monitor, model, "quero uma pergunta simples");
                let spec = ::ai_exec::painel::pergunta("pergunta-3-1", PERGUNTA, false);
                match ohud::validate(spec.as_bytes()) {
                    Ok(spec) => model.mostrar(spec),
                    Err(e) => println!("xtask: conversa: pergunta inválida: {e:?}"),
                }
            }
            // Sim e Enter; o plano termina. Depois, um comando do roteador.
            4 => {
                for (key, code) in [("right", DIREITA), ("ret", ENTER)] {
                    monitor_command(monitor, &format!("sendkey {key}"));
                    model.tecla(code, true);
                    thread::sleep(Duration::from_millis(500));
                }
                model.pedido = None;
                responde(model, "Concluído: perguntar.", Motivo::Fim, Forma::Plano);
                thread::sleep(Duration::from_secs(5));
                monitor_command(monitor, "sendkey f2");
                model.tecla(0x3c, true);
                thread::sleep(Duration::from_millis(500));
                pede(monitor, model, "quanta memoria livre");
            }
            _ => {}
        }
    }
}

/// O cenário de `cargo xtask test display`.
pub(super) fn scenario(opts: &Options) -> Result {
    let plain = Options {
        devices: vec![VGPU],
        bootfs: Bootfs::Conversa,
        window: Some(180_000),
        ..opts.clone()
    };
    build_test(&plain)?;
    let sc = Scenario {
        name: "cockpit: conversa com o assistente",
        markers: &[
            "cockpit: fim Fim Texto",
            "cockpit: fim Cancelado Texto",
            "cockpit: resposta entregue",
            "cockpit: fim Fim Plano",
        ],
        forbidden: &[
            "okernel: FALTA",
            "PÂNICO",
            "cockpit: falhou",
            "cockpit: assistente fora",
            "cockpit: resposta recusada",
            "ai-exec: não partiu",
            "ai-router: não partiu",
            "displayd: falhou",
            "virtio-gpu: falhou",
        ],
        key: None,
        ..VIRTIO_SCENARIO
    };
    boot_scenario(&plain, &sc).map(drop)
}
