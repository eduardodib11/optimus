//! Os modos do Cockpit (ADR 0041, item 3; SDD 11.3) e o que troca de um para
//! o outro. A troca de modos é local: teclas do usuário e o estado lido da
//! máquina. A Conversa fala com o `ai-router` (`conversa`, T-846).
//!
//! - digitar no Repouso abre a Conversa; F1 ou Esc voltam ao Repouso;
//! - com um pedido em curso, Esc na Conversa ou na Tarefa o cancela;
//! - F2 Conversa, F3 Tarefa, F4 Foco (de novo, recolhe o mini-HUD),
//!   F5 Alerta, F6 Resgate;
//! - F7 liga e desliga a redução de movimento, que também se pede digitando
//!   "reduzir movimento" (vale até o `cockpit` reiniciar);
//! - o Alerta também abre sozinho quando a segurança piora;
//! - na Tarefa, o teclado edita os formulários da spec (`formulario`), e a
//!   spec rola e aceita cliques (`rolagem`).

use crate::conversa::Conversa;
use crate::fontes::Fonte;
use crate::formulario::{Efeito, Formularios, Pedido};
use crate::movimento::{self, Atividade, Movimento};
use crate::paineis;
use alloc::string::String;
use alloc::vec::Vec;
use ohud::Spec;

use crate::estado::{Estado, Rede};
use crate::fabrica::{Historico, Saude};
use crate::rolagem::{Aperto, Gesto, Mapa, gesto};
use crate::teclas;

/// F1; F2 a F6 vêm em seguida.
const F1: u16 = 0x3b;
const F7: u16 = 0x41;
const PAGE_UP: u16 = 0x149;
const PAGE_DOWN: u16 = 0x151;
/// Quanto Page Up e Page Down rolam, em pixels.
const PAGINA: i32 = 200;
/// Quadros da animação do Boot.
pub const PASSOS_BOOT: u8 = 3;
/// Caracteres de um pedido digitado.
pub const MAX_DIGITADO: usize = 240;
/// Specs vivas (ADR 0077, item 9).
pub const MAX_SPECS: usize = 8;

/// O modo na tela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Modo {
    /// Inicialização.
    #[default]
    Boot,
    /// Sem tarefa ativa.
    Repouso,
    /// O usuário fala ou digita.
    Conversa,
    /// Plano em execução.
    Tarefa,
    /// App em tela cheia, com o mini-HUD.
    Foco,
    /// Evento de segurança.
    Alerta,
    /// Terminal textual, só leitura.
    Resgate,
}

impl Modo {
    /// Na ordem das teclas F1 a F6 (o Boot não tem tecla).
    const TECLAS: [Self; 6] = [
        Self::Repouso,
        Self::Conversa,
        Self::Tarefa,
        Self::Foco,
        Self::Alerta,
        Self::Resgate,
    ];

    /// O nome no registro.
    #[must_use]
    pub const fn nome(self) -> &'static str {
        match self {
            Self::Boot => "boot",
            Self::Repouso => "repouso",
            Self::Conversa => "conversa",
            Self::Tarefa => "tarefa",
            Self::Foco => "foco",
            Self::Alerta => "alerta",
            Self::Resgate => "resgate",
        }
    }
}

/// O modo de agora e o que ele precisa lembrar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cockpit {
    /// O modo na tela.
    pub modo: Modo,
    /// As falas com o assistente e o pedido em curso.
    pub conversa: Conversa,
    /// A linha sendo digitada.
    pub digitado: String,
    /// O mini-HUD do Foco está recolhido.
    pub recolhido: bool,
    /// Passo da animação do Boot (0 a [`PASSOS_BOOT`]).
    pub passo: u8,
    /// As specs vivas, da mais antiga para a mais nova.
    pub specs: Vec<Spec>,
    /// Os tokens de leitura das specs vivas (ADR 0077, item 6).
    pub fontes: Vec<Fonte>,
    /// O que se digita nos formulários das specs vivas.
    pub formularios: Formularios,
    /// O último formulário enviado, até quem o consome o tirar daqui.
    pub pedido: Option<Pedido>,
    /// Quanto a spec da tela está rolada, em pixels.
    pub rolagem: i32,
    /// O próximo quadro rola até o foco aparecer.
    pub seguir_foco: bool,
    /// Para os painéis de fábrica (T-876).
    pub historico: Historico,
    /// O que o `statd` conta além do retrato, para os avisos.
    pub saude: Saude,
    /// O que se mexe na tela e por quê (T-878).
    pub movimento: Movimento,
    aperto: Option<Aperto>,
    /// Onde o ponteiro está, se já se mexeu.
    cursor: Option<(i32, i32)>,
    shift: [bool; 2],
    visto: Option<Estado>,
}

impl Cockpit {
    /// Põe no movimento o que a IA faz agora (T-878): pensa enquanto o
    /// pedido não vira tarefa, e executa depois. `true` se mudou.
    pub fn atualizar_atividade(&mut self) -> bool {
        let atividade = match (self.conversa.ocupada(), self.modo) {
            (false, _) => Atividade::Nenhuma,
            (true, Modo::Tarefa) => Atividade::Executando,
            (true, _) => Atividade::Pensando,
        };
        let mudou = atividade != self.movimento.atividade;
        self.movimento.atividade = atividade;
        mudou
    }

    /// Uma spec nova: substitui a de mesmo `id` (ou a mais antiga, se já há
    /// [`MAX_SPECS`]). No Boot ou no Repouso, abre o modo Tarefa.
    pub fn mostrar(&mut self, mut spec: Spec) {
        paineis::aparar(&mut spec);
        let na_tela = self.specs.last().is_some_and(|s| s.id == spec.id);
        self.specs.retain(|s| s.id != spec.id);
        if self.specs.len() == MAX_SPECS {
            self.specs.remove(0);
        }
        self.fontes.retain(|f| f.spec != spec.id);
        // A mesma spec atualizada não perde o lugar.
        if !na_tela {
            self.rolagem = 0;
        }
        // O `ai-exec` caiu no meio do pedido: o aviso dele é o único sinal.
        if spec.id == "ai-exec" {
            self.conversa.falhou("O assistente parou e voltou.");
        }
        // O cartão do pedido em curso chama a Tarefa.
        let do_pedido = self.conversa.ocupada()
            && self.modo == Modo::Conversa
            && (spec.id.starts_with("tarefa-") || spec.id.starts_with("pergunta-"));
        self.specs.push(spec);
        self.esquecer();
        if do_pedido || matches!(self.modo, Modo::Boot | Modo::Repouso) {
            self.modo = Modo::Tarefa;
        }
    }

    /// Remove a spec `id`; sem nenhuma, a Tarefa volta ao Repouso. `false`
    /// se não havia essa.
    pub fn fechar(&mut self, id: &str) -> bool {
        let antes = self.specs.len();
        if self.specs.last().is_some_and(|s| s.id == id) {
            self.rolagem = 0;
        }
        self.specs.retain(|s| s.id != id);
        self.esquecer();
        if self.specs.is_empty() && self.modo == Modo::Tarefa {
            self.modo = Modo::Repouso;
        }
        antes != self.specs.len()
    }

    /// Larga os tokens e o digitado das specs que saíram.
    fn esquecer(&mut self) {
        self.formularios.seguir(&self.specs);
        let specs = &self.specs;
        self.fontes.retain(|f| specs.iter().any(|s| s.id == f.spec));
    }

    /// Um estado novo da máquina: encerra o Boot e abre o Alerta se a
    /// segurança piorou desde o anterior.
    pub fn estado(&mut self, e: &Estado) {
        if self.modo == Modo::Boot {
            self.modo = Modo::Repouso;
        }
        self.historico.amostra(e);
        if let Some(antes) = self.visto.replace(*e) {
            let dma = antes.dma_isolado && !e.dma_isolado;
            let dns = antes.rede != Rede::EmClaro && e.rede == Rede::EmClaro;
            if dma || dns {
                self.modo = Modo::Alerta;
            }
        }
    }

    /// Uma tecla (código do conjunto 1). `true` se a tela pode ter mudado.
    pub fn tecla(&mut self, codigo: u16, aperto: bool) -> bool {
        if let Some(i) = teclas::SHIFTS.iter().position(|&s| s == codigo) {
            self.shift[i] = aperto;
            return false;
        }
        if !aperto || self.modo == Modo::Boot {
            return false;
        }
        let f = codigo
            .checked_sub(F1)
            .and_then(|i| Modo::TECLAS.get(usize::from(i)));
        if let Some(&modo) = f {
            self.recolhido = modo == Modo::Foco && self.modo == modo && !self.recolhido;
            self.modo = modo;
            return true;
        }
        if codigo == F7 {
            self.movimento.reduzido = !self.movimento.reduzido;
            return true;
        }
        if codigo == teclas::ESC {
            if self.conversa.ocupada() && matches!(self.modo, Modo::Conversa | Modo::Tarefa) {
                self.conversa.parar();
                return true;
            }
            self.modo = Modo::Repouso;
            self.digitado.clear();
            return true;
        }
        if self.modo == Modo::Tarefa {
            if matches!(codigo, PAGE_UP | PAGE_DOWN) {
                let d = if codigo == PAGE_UP { -PAGINA } else { PAGINA };
                self.rolagem = self.rolagem.saturating_add(d).max(0);
                return !self.specs.is_empty();
            }
            let shift = self.shift.contains(&true);
            let efeito = self.formularios.tecla(codigo, shift);
            return self.formulario(efeito);
        }
        if !matches!(self.modo, Modo::Repouso | Modo::Conversa) {
            return false;
        }
        if teclas::ENTERS.contains(&codigo) {
            // Com um pedido em curso, o digitado espera.
            if self.digitado.trim().is_empty() || self.conversa.ocupada() {
                return false;
            }
            let texto = core::mem::take(&mut self.digitado);
            if let Some(reduzido) = movimento::comando(&texto) {
                self.movimento.reduzido = reduzido;
                let resposta = if reduzido {
                    "Redução de movimento ligada (F7 desliga)."
                } else {
                    "Redução de movimento desligada (F7 liga)."
                };
                self.conversa.local(texto, resposta);
            } else {
                self.conversa.dizer(texto);
            }
        } else if codigo == teclas::BACKSPACE {
            return self.digitado.pop().is_some();
        } else {
            let shift = self.shift.contains(&true);
            let Some(c) = teclas::ascii(codigo, shift) else {
                return false;
            };
            if self.digitado.len() >= MAX_DIGITADO {
                return false;
            }
            self.digitado.push(char::from(c));
        }
        self.modo = Modo::Conversa;
        true
    }

    fn formulario(&mut self, efeito: Efeito) -> bool {
        match efeito {
            Efeito::Nada => return false,
            Efeito::Mudou => {}
            Efeito::Enviou(p) => self.pedido = Some(p),
        }
        self.seguir_foco = true;
        true
    }

    /// O ponteiro em (`x`, `y`) da superfície, sobre o quadro de `mapa`.
    /// `true` se a tela pode ter mudado.
    pub fn ponteiro(&mut self, x: u16, y: u16, botoes: u8, mapa: &Mapa) -> bool {
        let sobre = |s: &Self| mapa.cartao.is_some_and(|r| s.sobre(r));
        let antes = sobre(self);
        self.cursor = Some((x.into(), y.into()));
        if self.modo != Modo::Tarefa {
            self.aperto = None;
            return false;
        }
        let mudou = antes != sobre(self);
        mudou
            | match gesto(&mut self.aperto, x.into(), y.into(), botoes & 1 != 0) {
                Gesto::Nenhum => false,
                Gesto::Rolar(d) => {
                    let antes = self.rolagem;
                    self.rolagem = antes.saturating_add(d).clamp(0, mapa.maximo);
                    antes != self.rolagem
                }
                Gesto::Clique(x, y) => mapa.item(x, y).is_some_and(|i| {
                    let efeito = self.formularios.clicar(i);
                    self.formulario(efeito)
                }),
            }
    }

    /// `true` se o ponteiro está em `r`.
    pub(crate) fn sobre(&self, r: forge::Rect) -> bool {
        self.cursor
            .is_some_and(|(x, y)| (r.x0..r.x1).contains(&x) && (r.y0..r.y1).contains(&y))
    }

    /// Guarda a rolagem que o quadro de `mapa` usou, já dentro dos limites.
    pub fn assentar(&mut self, mapa: &Mapa) {
        self.rolagem = mapa.rolagem;
        self.seguir_foco = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: Estado = Estado {
        cpus: 1,
        cpu: 10,
        ram: 25,
        rede: Rede::Segura,
        dma_isolado: true,
        minuto: None,
    };

    fn ligado() -> Cockpit {
        let mut c = Cockpit::default();
        c.estado(&E);
        c
    }

    #[test]
    fn boot_vira_repouso_e_ignora_teclas() {
        let mut c = Cockpit::default();
        assert!(!c.tecla(F1 + 5, true));
        assert_eq!(c.modo, Modo::Boot);
        c.estado(&E);
        assert_eq!(c.modo, Modo::Repouso);
    }

    #[test]
    fn teclas_de_funcao_trocam_o_modo() {
        let mut c = ligado();
        for (i, modo) in (0..).zip(Modo::TECLAS) {
            assert!(c.tecla(F1 + i, true));
            assert_eq!(c.modo, modo);
        }
        c.tecla(teclas::ESC, true);
        assert_eq!(c.modo, Modo::Repouso);
        c.tecla(F1 + 3, true);
        assert!(!c.recolhido);
        c.tecla(F1 + 3, true);
        assert!(c.recolhido);
        c.tecla(F1, true);
        assert!(!c.recolhido);
    }

    #[test]
    fn reducao_de_movimento_por_tecla_e_por_comando() {
        let mut c = ligado();
        assert!(c.tecla(F7, true));
        assert!(c.movimento.reduzido);
        c.tecla(F7, true);
        assert!(!c.movimento.reduzido);
        c.digitado = "reduzir movimento".into();
        c.modo = Modo::Conversa;
        c.tecla(0x1c, true);
        assert!(c.movimento.reduzido);
        assert!(!c.conversa.ocupada(), "não vai ao assistente");
        assert_eq!(c.conversa.falas.len(), 2);
    }

    #[test]
    fn digitar_abre_a_conversa() {
        let mut c = ligado();
        // Shift+o, i, apagar, i, Enter.
        for (codigo, aperto) in [(0x2a, true), (0x18, true), (0x2a, false), (0x17, true)] {
            c.tecla(codigo, aperto);
        }
        assert_eq!((c.modo, c.digitado.as_str()), (Modo::Conversa, "Oi"));
        c.tecla(teclas::BACKSPACE, true);
        c.tecla(0x17, true);
        c.tecla(0x1c, true);
        assert_eq!(c.conversa.falas[0].texto, "Oi");
        assert!(c.digitado.is_empty());
        assert!(!c.tecla(0x1c, true), "linha vazia não entra");
    }

    #[test]
    fn digitado_tem_limite_e_resgate_nao_digita() {
        let mut c = ligado();
        for _ in 0..MAX_DIGITADO + 5 {
            c.tecla(0x1e, true);
        }
        assert_eq!(c.digitado.len(), MAX_DIGITADO);
        c.tecla(F1 + 5, true);
        assert!(!c.tecla(0x1e, true));
        assert_eq!(c.modo, Modo::Resgate);
    }

    #[test]
    fn esc_cancela_o_pedido_e_o_cartao_chama_a_tarefa() {
        let spec = |id: &str| {
            let json = alloc::format!(
                r#"{{"hud":1,"id":"{id}","titulo":"t","layout":"coluna","paineis":[{{"tipo":"text","texto":"a"}}]}}"#
            );
            ohud::validate(json.as_bytes()).unwrap()
        };
        let mut c = ligado();
        c.tecla(0x1e, true);
        c.tecla(0x1c, true);
        assert_eq!(c.conversa.tirar_envio().as_deref(), Some("a"));
        // Outro pedido espera no campo.
        c.tecla(0x1e, true);
        assert!(!c.tecla(0x1c, true));
        assert_eq!(c.digitado, "a");
        c.mostrar(spec("tarefa-1"));
        assert_eq!(c.modo, Modo::Tarefa);
        c.conversa.enviado(1);
        c.tecla(teclas::ESC, true);
        assert_eq!(c.modo, Modo::Tarefa, "Esc cancela sem sair");
        assert_eq!(c.conversa.tirar_cancelamento(), Some(1));
        c.mostrar(spec("ai-exec"));
        assert!(!c.conversa.ocupada());
        c.tecla(teclas::ESC, true);
        assert_eq!(c.modo, Modo::Repouso);
    }

    #[test]
    fn spec_abre_a_tarefa_e_fechar_volta() {
        let spec = |id: &str| {
            let json = alloc::format!(
                r#"{{"hud":1,"id":"{id}","titulo":"t","layout":"coluna","paineis":[{{"tipo":"text","texto":"a"}}]}}"#
            );
            ohud::validate(json.as_bytes()).unwrap()
        };
        let mut c = ligado();
        for i in 0..=MAX_SPECS {
            c.mostrar(spec(&alloc::format!("s{i}")));
        }
        c.mostrar(spec("s1"));
        assert_eq!((c.modo, c.specs.len()), (Modo::Tarefa, MAX_SPECS));
        assert_eq!(c.specs.last().unwrap().id, "s1");
        assert!(!c.fechar("s0"), "a mais antiga saiu");
        for i in 1..=MAX_SPECS {
            assert!(c.fechar(&alloc::format!("s{i}")));
        }
        assert_eq!(c.modo, Modo::Repouso);
    }

    #[test]
    fn seguranca_piorando_abre_o_alerta() {
        let mut c = ligado();
        c.estado(&Estado {
            rede: Rede::EmClaro,
            ..E
        });
        assert_eq!(c.modo, Modo::Alerta);
        c.tecla(teclas::ESC, true);
        c.estado(&Estado {
            rede: Rede::EmClaro,
            ..E
        });
        assert_eq!(c.modo, Modo::Repouso, "o mesmo estado não reabre");
    }

    #[test]
    fn a_atividade_segue_o_pedido_em_curso() {
        let mut c = ligado();
        assert!(!c.atualizar_atividade());
        c.modo = Modo::Conversa;
        c.conversa.dizer(String::from("oi"));
        assert!(c.atualizar_atividade());
        assert_eq!(c.movimento.atividade, Atividade::Pensando);
        c.modo = Modo::Tarefa;
        assert!(c.atualizar_atividade());
        assert_eq!(c.movimento.atividade, Atividade::Executando);
        c.conversa.falhou("caiu");
        assert!(c.atualizar_atividade());
        assert_eq!(c.movimento.atividade, Atividade::Nenhuma);
    }
}
