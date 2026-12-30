//! Os modos do Cockpit (ADR 0041, item 3; SDD 11.3) e o que troca de um para
//! o outro. A troca de modos é local: teclas do usuário e o estado lido da
//! máquina. A Conversa fala com o `ai-router` (`conversa`, T-846).
//!
//! - digitar no Repouso abre a Conversa; F1 ou Esc voltam ao Repouso;
//! - com um pedido em curso, Esc na Conversa ou na Tarefa o cancela;
//! - F2 Conversa, F3 Tarefa, F4 Foco (de novo, recolhe o mini-HUD),
//!   F5 Alerta, F6 Resgate;
//! - F7 liga e desliga a redução de movimento, que também se pede digitando
//!   "reduzir movimento"; a escolha é guardada com os atalhos e os painéis
//!   fixados (`guardado`, T-919);
//! - o Alerta também abre sozinho quando a segurança piora;
//! - na Tarefa, o teclado edita os formulários da spec (`formulario`), e a
//!   spec rola e aceita cliques (`rolagem`);
//! - F8 fixa ou solta a spec na Tarefa; no Repouso e na Conversa, fixa o
//!   pedido do campo (ou o último) como atalho, ou larga o que está com o
//!   foco; Tab leva o foco aos atalhos e botões (T-877, `atalhos`).

use crate::atalhos::{self, Acao, MAX_ATALHOS, MAX_FIXADOS, MAX_SUGESTOES};
use crate::conversa::{Conversa, Quem};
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
const F8: u16 = 0x42;
const TAB: u16 = 0x0f;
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
    /// Os `id` das specs fixadas, na ordem em que foram (T-877).
    pub fixados: Vec<String>,
    /// Os pedidos que o usuário fixou como atalho.
    pub atalhos: Vec<String>,
    /// As sugestões da IA, que só preenchem o campo.
    pub sugestoes: Vec<String>,
    /// O botão com o foco do teclado.
    pub foco: Option<Acao>,
    /// A sugestão da IA que foi para o campo, enquanto ele não é enviado nem
    /// esvaziado.
    pub sugerido: Option<String>,
    /// Os botões do quadro na tela.
    botoes: Vec<Acao>,
    /// O Enter que acionou um botão ainda não foi solto: sua repetição não
    /// envia nada.
    enter_preso: bool,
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
        self.fontes.retain(|f| f.spec != spec.id);
        // Um painel fixado muda onde está, sem puxar a tela para a Tarefa.
        if self.fixado(&spec.id)
            && let Some(velha) = self.specs.iter_mut().find(|s| s.id == spec.id)
        {
            *velha = spec;
            self.esquecer();
            return;
        }
        let na_tela = self.specs.last().is_some_and(|s| s.id == spec.id);
        self.specs.retain(|s| s.id != spec.id);
        if self.specs.len() == MAX_SPECS {
            // Fixada só sai quando o usuário solta.
            if let Some(i) = self.specs.iter().position(|s| !self.fixado(&s.id)) {
                self.specs.remove(i);
            }
        }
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
        // Só o usuário tira o que fixou; quem pede para fechar não é avisado.
        if self.fixado(id) {
            return true;
        }
        let antes = self.specs.len();
        let era_a_da_tela = self.specs.last().is_some_and(|s| s.id == id);
        if era_a_da_tela {
            self.rolagem = 0;
        }
        self.specs.retain(|s| s.id != id);
        self.esquecer();
        let so_fixadas = self.specs.iter().all(|s| self.fixado(&s.id));
        let acabou = self.specs.is_empty() || era_a_da_tela && so_fixadas;
        if acabou && self.modo == Modo::Tarefa {
            self.modo = Modo::Repouso;
        }
        antes != self.specs.len()
    }

    /// Se a spec `id` está fixada.
    #[must_use]
    pub fn fixado(&self, id: &str) -> bool {
        self.fixados.iter().any(|f| f == id)
    }

    /// Se a spec `id` pode ser fixada: não as perguntas nem o aviso de queda,
    /// que o `ai-exec` tira da tela.
    #[must_use]
    pub fn pode_fixar(id: &str) -> bool {
        id != "ai-exec" && !crate::formulario::pergunta_do_assistente(id)
    }

    fn fixar(&mut self, id: &str) -> bool {
        let existe = self.specs.iter().any(|s| s.id == id);
        let cabe = self.fixados.len() < MAX_FIXADOS;
        if !existe || !cabe || self.fixado(id) || !Self::pode_fixar(id) {
            return false;
        }
        self.fixados.push(String::from(id));
        true
    }

    /// A linha embaixo do campo da Conversa: avisa quando o que está nele
    /// veio da IA.
    #[must_use]
    pub fn dica(&self) -> &'static str {
        if self.sugerido.is_some() {
            "Sugestão da IA: leia e aperte Enter para enviar."
        } else {
            self.conversa.dica()
        }
    }

    /// Uma sugestão da IA para a barra; vazia, larga as que há. `false` se o
    /// texto não pode ir ao campo.
    pub fn sugerir(&mut self, texto: &str) -> bool {
        if texto.is_empty() {
            self.sugestoes.clear();
            return true;
        }
        let Some(texto) = atalhos::sugestao(texto) else {
            return false;
        };
        self.sugestoes.retain(|s| *s != texto);
        if self.sugestoes.len() == MAX_SUGESTOES {
            self.sugestoes.remove(0);
        }
        self.sugestoes.push(texto);
        true
    }

    /// Envia `texto` como um pedido do usuário, ou o atende aqui.
    fn enviar_texto(&mut self, texto: String) {
        if let Some(reduzido) = movimento::comando(&texto) {
            self.movimento.reduzido = reduzido;
            self.movimento.escolhido = true;
            let resposta = if reduzido {
                "Redução de movimento ligada (F7 desliga)."
            } else {
                "Redução de movimento desligada (F7 liga)."
            };
            self.conversa.local(texto, resposta);
        } else {
            self.conversa.dizer(texto);
        }
        // As sugestões eram para o que veio antes deste pedido.
        self.sugestoes.clear();
        self.modo = Modo::Conversa;
    }

    /// O clique ou o Enter num botão. `true` se a tela mudou.
    pub fn acionar(&mut self, acao: Acao) -> bool {
        match acao {
            Acao::Enviar(texto) => {
                if self.conversa.ocupada() {
                    return false;
                }
                self.foco = None;
                self.enviar_texto(texto);
                true
            }
            Acao::Preencher(texto) => {
                self.foco = None;
                self.digitado.clone_from(&texto);
                self.sugerido = Some(texto);
                self.modo = Modo::Conversa;
                true
            }
            Acao::SoltarAtalho(texto) => {
                let antes = self.atalhos.len();
                self.atalhos.retain(|a| *a != texto);
                self.foco = None;
                antes != self.atalhos.len()
            }
            Acao::Fixar(id) => self.fixar(&id),
            Acao::Soltar(id) => {
                let antes = self.fixados.len();
                self.fixados.retain(|f| *f != id);
                self.foco = None;
                antes != self.fixados.len()
            }
        }
    }

    /// F8.
    fn tecla_de_fixar(&mut self) -> bool {
        if self.modo == Modo::Tarefa {
            let Some(id) = self.specs.last().map(|s| s.id.clone()) else {
                return false;
            };
            let acao = if self.fixado(&id) {
                Acao::Soltar(id)
            } else {
                Acao::Fixar(id)
            };
            return self.acionar(acao);
        }
        // Sem a barra na tela não há o que fixar nem largar.
        if !matches!(self.modo, Modo::Repouso | Modo::Conversa)
            || !self.botoes.iter().any(|b| matches!(b, Acao::Enviar(_)))
        {
            return false;
        }
        match self.foco.clone() {
            Some(Acao::Enviar(t)) if self.atalhos.contains(&t) => {
                return self.acionar(Acao::SoltarAtalho(t));
            }
            Some(a @ (Acao::SoltarAtalho(_) | Acao::Soltar(_))) => return self.acionar(a),
            Some(_) => return false,
            None => {}
        }
        // Uma sugestão ainda não enviada não vira atalho de um clique.
        if self.sugerido.is_some() {
            return false;
        }
        let ultimo = || {
            let voce = self
                .conversa
                .falas
                .iter()
                .rev()
                .find(|f| f.quem == Quem::Voce);
            voce.map(|f| f.texto.clone())
        };
        let digitado = Some(self.digitado.trim()).filter(|d| !d.is_empty());
        let Some(texto) = digitado.map(String::from).or_else(ultimo) else {
            return false;
        };
        if self.atalhos.len() == MAX_ATALHOS || self.atalhos.contains(&texto) {
            return false;
        }
        self.atalhos.push(texto);
        true
    }

    /// Tab e Shift+Tab entre os botões do quadro.
    fn mover_foco(&mut self, atras: bool) -> bool {
        let n = self.botoes.len();
        if n == 0 {
            return false;
        }
        let atual = self.foco.as_ref();
        let i = atual.and_then(|f| self.botoes.iter().position(|b| b == f));
        let i = match (i, atras) {
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.foco = Some(self.botoes[i].clone());
        true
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
        if !aperto && teclas::ENTERS.contains(&codigo) {
            self.enter_preso = false;
        }
        if !aperto || self.modo == Modo::Boot {
            return false;
        }
        let f = codigo
            .checked_sub(F1)
            .and_then(|i| Modo::TECLAS.get(usize::from(i)));
        if let Some(&modo) = f {
            self.foco = None;
            self.recolhido = modo == Modo::Foco && self.modo == modo && !self.recolhido;
            self.modo = modo;
            return true;
        }
        if codigo == F7 {
            self.movimento.reduzido = !self.movimento.reduzido;
            self.movimento.escolhido = true;
            return true;
        }
        if codigo == F8 {
            return self.tecla_de_fixar();
        }
        if codigo == teclas::ESC {
            self.foco = None;
            if self.conversa.ocupada() && matches!(self.modo, Modo::Conversa | Modo::Tarefa) {
                self.conversa.parar();
                return true;
            }
            self.modo = Modo::Repouso;
            self.digitado.clear();
            self.sugerido = None;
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
        if codigo == TAB {
            return self.mover_foco(self.shift.contains(&true));
        }
        if teclas::ENTERS.contains(&codigo) {
            if self.enter_preso {
                return false;
            }
            // Só o botão que está na tela, com o destaque.
            if let Some(acao) = self.foco.clone().filter(|f| self.botoes.contains(f)) {
                self.enter_preso = true;
                return self.acionar(acao);
            }
            // Com um pedido em curso, o digitado espera.
            if self.digitado.trim().is_empty() || self.conversa.ocupada() {
                return false;
            }
            let texto = core::mem::take(&mut self.digitado);
            self.sugerido = None;
            self.enviar_texto(texto);
        } else if codigo == teclas::BACKSPACE {
            self.foco = None;
            let apagou = self.digitado.pop().is_some();
            if self.digitado.is_empty() {
                self.sugerido = None;
            }
            return apagou;
        } else {
            let shift = self.shift.contains(&true);
            let Some(c) = teclas::ascii(codigo, shift) else {
                return false;
            };
            self.foco = None;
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
        let tarefa = self.modo == Modo::Tarefa;
        // Fora da Tarefa só os botões da Cabine se clicam.
        if !tarefa && mapa.botoes.is_empty() {
            self.aperto = None;
            return false;
        }
        let mudou = tarefa && antes != sobre(self);
        mudou
            | match gesto(&mut self.aperto, x.into(), y.into(), botoes & 1 != 0) {
                Gesto::Nenhum => false,
                Gesto::Clique(x, y) if mapa.botao(x, y).is_some() => {
                    mapa.botao(x, y).cloned().is_some_and(|a| self.acionar(a))
                }
                _ if !tarefa => false,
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

    /// Guarda a rolagem que o quadro de `mapa` usou, já dentro dos limites, e
    /// os botões dele.
    pub fn assentar(&mut self, mapa: &Mapa) {
        self.botoes = mapa.botoes.iter().map(|b| b.1.clone()).collect();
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
