//! O desenho dos modos além do Repouso (T-719): quase só texto, numa coluna
//! do `holo`, com a esfera onde o SDD a pede. Na Tarefa, a spec é um cartão
//! (T-875).

// Coordenadas: `w`, `h`, `r`, `y`.
#![allow(clippy::many_single_char_names)]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Paint, Point, Rect, Target, from_px};
use holo::{Align, Dim, Direction, Kind, MAX_DIM, Style, Tree};
use ohud::Spec;

use crate::atalhos::{Acao, MAX_FIXADOS};
use crate::cartao::{self, Autor, BARRA};
use crate::conversa::{Quem, campo};
use crate::estado::{Estado, Rede};
use crate::modo::{Cockpit, Modo};
use crate::movimento::Movimento;
use crate::nucleo::esfera;
use crate::paineis;
use crate::repouso::{Movel, Tela};
use crate::rolagem::Mapa;

/// Largura da barra de rolagem, em px.
const ROLAGEM: i32 = 3;

/// Distância mínima de um painel à Faixa de Confiança, que fica logo acima da
/// superfície, em px lógicos (ADR 0091, item 6).
const DA_FAIXA: i32 = 16;

/// Largura, altura e largura recolhida do mini-HUD do Foco.
pub const MINI: (u16, u16, u16) = (240, 32, 72);

/// Uma linha de texto: conteúdo, tamanho em px lógicos e cor.
type Linha = (String, i32, Color);

/// Onde desenhar o cartão da spec, em px da superfície.
pub(crate) struct Quadro {
    pub cartao: Rect,
    pub barra: Rect,
    pub avanco: i32,
}

/// A parte da superfície em que um cartão rola.
#[derive(Clone, Copy)]
pub(crate) struct Vista {
    /// Onde fica o canto da árvore, disposta na origem.
    pub origem: (i32, i32),
    /// Acima daqui nada do cartão aparece: a barra de título para aqui.
    pub teto: i32,
    /// Onde a vista acaba, e a sobra depois do cartão.
    pub fundo: i32,
    pub baixo: i32,
}

/// O botão da barra da spec `id` da IA: o rótulo e o que ele faz, se faz.
pub(crate) fn botao_da_spec(c: &Cockpit, id: &str) -> Option<(&'static str, Option<Acao>)> {
    let dono = String::from(id);
    if c.fixado(id) {
        Some(("Soltar", Some(Acao::Soltar(dono))))
    } else if !Cockpit::pode_fixar(id) {
        None
    } else if c.fixados.len() < MAX_FIXADOS {
        Some(("Fixar", Some(Acao::Fixar(dono))))
    } else {
        Some(("6 fixados", None))
    }
}

fn hora(e: &Estado) -> String {
    e.minuto.map_or_else(
        || String::from("--:--"),
        |m| format!("{:02}:{:02}", m / 60, m % 60),
    )
}

impl Tela {
    /// Caracteres por linha e linhas da conversa que cabem na tela.
    fn medidas_da_conversa(&self) -> (usize, usize) {
        let logico = |px: u16| usize::from(px) * 100 / usize::from(self.escala.percent());
        let colunas = (logico(self.largura).saturating_sub(32) / 9).clamp(20, 96);
        // O título, o campo, a dica e a esfera embaixo.
        let linhas = (logico(self.altura).saturating_sub(200) / 20).clamp(3, 14);
        (colunas, linhas)
    }

    /// As linhas do modo.
    fn linhas(&self, c: &Cockpit, e: &Estado) -> Vec<Linha> {
        let t = self.tema;
        let mut l = Vec::new();
        let mut por = |s: &str, tamanho: i32, cor: Color| l.push((String::from(s), tamanho, cor));
        match c.modo {
            Modo::Boot => {
                por("Optimus", 40, t.text);
                por("Iniciando", 13, t.text_dim);
            }
            // O Repouso tem desenho próprio.
            Modo::Repouso => {}
            Modo::Conversa => {
                por("Conversa", 24, t.accent);
                let (colunas, maximo) = self.medidas_da_conversa();
                for (quem, linha) in c.conversa.linhas(colunas, maximo) {
                    let cor = match quem {
                        Quem::Voce => t.text_dim,
                        Quem::Assistente => t.text,
                    };
                    por(&linha, 14, cor);
                }
                por(&campo(&c.digitado, colunas), 14, t.accent_2);
                if let Some(a) = c
                    .movimento
                    .atividade
                    .texto()
                    .filter(|_| c.movimento.reduzido)
                {
                    por(a, 12, t.text_dim);
                }
                por(c.dica(), 12, t.text_dim);
            }
            Modo::Tarefa => {
                por("Tarefa", 24, t.accent);
                por("Nenhum plano em execução", 14, t.text);
                por("Nada a confirmar. Esc volta.", 12, t.text_dim);
            }
            Modo::Foco => {
                por("Foco", 24, t.text_dim);
                por("F4 recolhe o mini-HUD. Esc volta.", 12, t.text_dim);
            }
            Modo::Alerta => {
                por("Alerta de segurança", 24, t.alert);
                if !e.dma_isolado {
                    por("Isolamento de DMA ausente", 14, t.text);
                    por("Ação: ative a IOMMU no firmware", 14, t.accent_2);
                }
                if e.rede == Rede::EmClaro {
                    por("Nomes consultados em claro", 14, t.text);
                    por("Ação: configure um servidor DoT", 14, t.accent_2);
                }
                if e.dma_isolado && e.rede != Rede::EmClaro {
                    por("Nenhum evento ativo", 14, t.text);
                }
                por("Esc volta.", 12, t.text_dim);
            }
            Modo::Resgate => {
                por("optimus resgate (somente leitura)", 14, t.ok);
                por(&format!("> hora: {} UTC", hora(e)), 13, t.text);
                por(&format!("> cpus: {}", e.cpus), 13, t.text);
                por(&format!("> memória em uso: {}%", e.ram), 13, t.text);
                por(&format!("> {}", e.rede.texto()), 13, t.text);
                let dma = if e.dma_isolado { "sim" } else { "não" };
                por(&format!("> DMA isolado: {dma}"), 13, t.text);
                por("> Esc sai", 13, t.text_dim);
            }
        }
        l
    }

    /// Desenha o modo de `c` e devolve os pixels `ARGB8888`, linha a linha.
    pub fn desenhar_modo(&mut self, c: &Cockpit, e: &Estado) -> Option<&[u32]> {
        self.mapa = Mapa::default();
        self.movel = None;
        if self.e_cabine(c) {
            self.cabine(c, e)?;
            return Some(&self.pixels);
        }
        if c.modo == Modo::Repouso {
            return self.repouso(e, c.movimento);
        }
        // O Resgate é um terminal: alinhado à esquerda, sem esfera.
        let terminal = c.modo == Modo::Resgate;
        let align = if terminal {
            Align::Start
        } else {
            Align::Center
        };
        // Na Tarefa, a spec mais nova toma a tela.
        if let (Modo::Tarefa, Some(spec)) = (c.modo, c.specs.last()) {
            self.coluna(Vec::new(), Align::Stretch, 8, Some((spec, c)))?;
            return Some(&self.pixels);
        }
        let linhas = self.linhas(c, e);
        self.coluna(linhas, align, 16, None)?;
        // A esfera fica embaixo; na Conversa, cresce com o que se digita.
        let raio = match c.modo {
            Modo::Boot => Some(16 + 12 * i32::from(c.passo)),
            Modo::Conversa => Some(24 + i32::try_from(c.digitado.len().min(32)).unwrap_or(0) / 2),
            _ => None,
        };
        if let Some(raio) = raio {
            let (w, h) = (i32::from(self.largura), i32::from(self.altura));
            let raio = self.escala.px(raio);
            let centro = Point::new(from_px(w / 2), from_px(h - raio - self.escala.px(12)));
            // A esfera do Boot tem o seu passo, e não gira.
            if c.modo == Modo::Boot {
                let mut alvo = Target {
                    pixels: &mut self.pixels,
                    width: w,
                    height: h,
                    stride: usize::from(self.largura),
                };
                let mut canvas = Canvas::new(&mut alvo);
                let parada = Movimento::default();
                esfera(&mut canvas, &self.tema, centro, from_px(raio), parada);
            } else {
                self.desenhar_movel(Movel::Esfera(centro, from_px(raio)), c.movimento);
            }
        }
        Some(&self.pixels)
    }

    /// O mini-HUD do Foco (a `Tela` tem o tamanho de [`MINI`]).
    pub fn mini(&mut self, e: &Estado, recolhido: bool) -> Option<&[u32]> {
        let cor = if e.dma_isolado && e.rede != Rede::EmClaro {
            self.tema.text
        } else {
            self.tema.alert
        };
        let texto = if recolhido {
            hora(e)
        } else {
            format!("{} UTC  RAM {}%  Esc volta", hora(e), e.ram)
        };
        let linhas = alloc::vec![(texto, 13, cor)];
        self.coluna(linhas, Align::Center, 6, None)?;
        Some(&self.pixels)
    }

    /// Fundo e uma coluna de textos ou o cartão de `spec`.
    fn coluna(
        &mut self,
        linhas: Vec<Linha>,
        align: Align,
        margem: i32,
        spec: Option<(&Spec, &Cockpit)>,
    ) -> Option<()> {
        let cockpit = spec;
        let logico = |px: u16| i32::from(px) * 100 / i32::from(self.escala.percent());
        // O cartão deixa lugar para os degraus, a barra dele cola nos painéis
        // e, mesmo avançado, ele não se aproxima da Faixa.
        let (folga, gap, cima) = match spec {
            Some(_) => (cartao::folga(&self.tema), 0, DA_FAIXA + cartao::AVANCO),
            None => (0, 6, margem),
        };
        let estilo = Style {
            direction: Direction::Column,
            align,
            width: Dim::Px(logico(self.largura)),
            height: Dim::Px(logico(self.altura)),
            padding: holo::Edges {
                l: margem,
                t: cima,
                r: margem + folga,
                b: margem + folga,
            },
            gap,
            ..Style::default()
        };
        let mut arvore = Tree::new(estilo);
        let raiz = arvore.root();
        for (text, size, color) in linhas {
            let texto = Kind::Text { text, size, color };
            arvore.add(raiz, texto, Style::default()).ok()?;
        }
        let mut montado = None;
        if let Some((spec, c)) = spec {
            let largura = logico(self.largura) - 2 * margem - folga;
            montado = Some(paineis::montar(
                &mut arvore,
                raiz,
                &self.tema,
                spec,
                c,
                largura,
            )?);
        }
        let mut arvore = arvore.scaled(self.escala);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        // Uma spec é disposta na altura que pedir, e o quadro mostra um
        // trecho dela.
        let alta = if spec.is_some() { MAX_DIM } else { h };
        holo::layout(&mut arvore, &self.face, w, alta);
        let quadro = match (spec, montado) {
            (Some((spec, c)), Some(m)) => {
                let vista = Vista {
                    origem: (0, 0),
                    teto: self.escala.px(DA_FAIXA),
                    fundo: h,
                    baixo: self.escala.px(margem + folga),
                };
                Some((spec, self.rolar(&mut arvore, &m, c, vista)?))
            }
            _ => None,
        };
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        let mut c = Canvas::new(&mut alvo);
        c.clear(self.tema.background);
        if let Some((_, q)) = &quadro {
            cartao::corpo(&mut c, &self.tema, self.escala, q.cartao, q.avanco);
        }
        holo::paint(&arvore, &mut c, &mut self.face);
        let mut botoes = Vec::new();
        if let (Some((spec, q)), Some((_, cockpit))) = (&quadro, cockpit) {
            // O que rolou para cima da barra some: entre ela e a Faixa fica só
            // o fundo.
            let fundo = Paint::Solid(self.tema.background);
            c.fill_rect(Rect::new(0, 0, w, q.barra.y0), &fundo);
            let botao = botao_da_spec(cockpit, &spec.id);
            let desenhado = cartao::barra(
                &mut c,
                &mut self.face,
                &self.tema,
                self.escala,
                q.barra,
                &cartao::Cabecalho {
                    titulo: &spec.title,
                    // Tudo o que está em `Cockpit::specs` veio por `Hud@1`.
                    autor: Autor::Ia,
                    botao: botao.as_ref().map(|b| (b.0, false)),
                },
            );
            botoes.extend(desenhado.zip(botao.and_then(|b| b.1)));
        }
        // A barra diz que há mais spec e onde se está nela.
        let Mapa {
            rolagem, maximo, ..
        } = self.mapa;
        if maximo > 0 {
            let barra = (i64::from(h) * i64::from(h) / i64::from(h + maximo)).max(8);
            let y = i64::from(rolagem) * (i64::from(h) - barra) / i64::from(maximo);
            let (y, barra) = (i32::try_from(y).ok()?, i32::try_from(barra).ok()?);
            let r = Rect::new(w - ROLAGEM - 1, y, w - 1, y + barra);
            c.fill_rect(r, &Paint::Solid(self.tema.text_dim));
        }
        self.mapa.botoes.extend(botoes);
        Some(())
    }

    /// Escolhe quanto rolar a árvore já disposta, desloca-a, anota no mapa
    /// onde ficaram o cartão e as linhas clicáveis e diz onde o desenhar.
    /// A barra de título para no topo da `vista`.
    pub(crate) fn rolar(
        &mut self,
        arvore: &mut Tree,
        m: &paineis::Montado,
        c: &Cockpit,
        vista: Vista,
    ) -> Option<Quadro> {
        let (ox, oy) = vista.origem;
        let na_tela = |r: Rect| Rect::new(r.x0 + ox, r.y0 + oy, r.x1 + ox, r.y1 + oy);
        let barra = na_tela(arvore.rect(m.barra)?);
        let corpo = na_tela(arvore.rect(m.corpo)?);
        let (h, baixo) = (vista.fundo, vista.baixo);
        let maximo = (corpo.y1 + baixo - h).max(0);
        let mut rolagem = c.rolagem.clamp(0, maximo);
        if c.seguir_foco {
            let trecho = || m.alvos.iter().filter(|a| a.segue);
            let rects = |a: &paineis::Alvo| arvore.rect(a.no).map(na_tela);
            if let Some(y1) = trecho().filter_map(rects).map(|r| r.y1).max() {
                rolagem = rolagem.max(y1 + baixo - h);
            }
            if let Some(y0) = trecho().filter_map(rects).map(|r| r.y0).min() {
                rolagem = rolagem.min(y0 - vista.teto - self.escala.px(BARRA + 4));
            }
            rolagem = rolagem.clamp(0, maximo);
        }
        let teto = vista.teto;
        // O que se vê do cartão, sem o avanço.
        let y0 = (barra.y0 - rolagem).max(teto);
        let inteiro = Rect::new(barra.x0, y0, barra.x1, corpo.y1 - rolagem);
        let avanco = if c.sobre(inteiro) {
            cartao::avanco(&self.tema, self.escala)
        } else {
            0
        };
        let mover =
            |r: Rect, dy: i32| Rect::new(r.x0 - avanco, r.y0 + dy, r.x1 - avanco, r.y1 + dy);
        let topo = (barra.y0 - rolagem - avanco).max(teto);
        let barra = mover(barra, topo - barra.y0);
        self.mapa = Mapa {
            alvos: m
                .alvos
                .iter()
                .filter_map(|a| {
                    let mut r = mover(na_tela(arvore.rect(a.no)?), -rolagem - avanco);
                    // O que a barra cobre não se clica.
                    r.y0 = r.y0.max(barra.y1);
                    (!r.is_empty()).then_some((r, a.item?))
                })
                .collect(),
            rolagem,
            maximo,
            cartao: Some(inteiro),
            grafico: self.mapa.grafico,
            movel: self.mapa.movel,
            botoes: core::mem::take(&mut self.mapa.botoes),
        };
        if let Some(estilo) = arvore.style_mut(arvore.root()) {
            estilo.offset = (ox - avanco, oy - rolagem - avanco);
        }
        Some(Quadro {
            cartao: Rect::new(
                barra.x0,
                corpo.y0 - rolagem - avanco - self.escala.px(BARRA),
                barra.x1,
                corpo.y1 - rolagem - avanco,
            ),
            barra,
            avanco,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use holo::Scale;

    const E: Estado = Estado {
        cpus: 1,
        cpu: 10,
        ram: 25,
        rede: Rede::Segura,
        dma_isolado: true,
        minuto: Some(754),
    };

    fn quadro(c: &Cockpit) -> Vec<u32> {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        t.desenhar_modo(c, &E).unwrap().to_vec()
    }

    #[test]
    fn cada_modo_tem_o_seu_quadro() {
        let modos = [
            Modo::Boot,
            Modo::Repouso,
            Modo::Conversa,
            Modo::Tarefa,
            Modo::Foco,
            Modo::Alerta,
            Modo::Resgate,
        ];
        let quadros: Vec<_> = modos
            .iter()
            .map(|&modo| {
                let mut c = Cockpit::default();
                c.modo = modo;
                quadro(&c)
            })
            .collect();
        for (i, a) in quadros.iter().enumerate() {
            assert!(a.iter().all(|p| p >> 24 == 0xff), "{:?}", modos[i]);
            for b in &quadros[i + 1..] {
                assert_ne!(a, b, "{:?}", modos[i]);
            }
        }
    }

    /// Uma spec mais alta que a tela, com o formulário no fim.
    fn alta() -> Cockpit {
        let lista = r#"{"tipo":"list","itens":["a","b","c","d","e","f"]}"#;
        let form = r#"{"tipo":"form","id":"f","enviar":"Enviar","campos":[
            {"nome":"n","rotulo":"N","tipo":"texto","max":9},
            {"nome":"m","rotulo":"M","tipo":"marca"}]}"#;
        let json = format!(
            r#"{{"hud":1,"id":"a","titulo":"t","layout":"coluna","paineis":[{}{form}]}}"#,
            format!("{lista},").repeat(5)
        );
        let mut c = Cockpit::default();
        c.estado(&E);
        c.mostrar(ohud::validate(json.as_bytes()).unwrap());
        c
    }

    /// Desenha e assenta, como o serviço faz a cada quadro.
    fn assentado(t: &mut Tela, c: &mut Cockpit) -> Vec<u32> {
        let p = t.desenhar_modo(c, &E).unwrap().to_vec();
        c.assentar(&t.mapa);
        p
    }

    /// Aperta e solta o botão esquerdo no meio da linha do item `item`.
    fn clicar(t: &Tela, c: &mut Cockpit, item: usize) -> bool {
        let (r, _) = t.mapa.alvos.iter().find(|a| a.1 == item).unwrap();
        let x = u16::try_from(i32::midpoint(r.x0, r.x1)).unwrap();
        let y = u16::try_from(i32::midpoint(r.y0, r.y1)).unwrap();
        c.ponteiro(x, y, 1, &t.mapa);
        c.ponteiro(x, y, 0, &t.mapa)
    }

    #[test]
    fn spec_alta_rola_com_teclas_arrasto_e_foco() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        let mut c = alta();
        let topo = assentado(&mut t, &mut c);
        let maximo = t.mapa.maximo;
        assert!(maximo > 0, "a spec não passa da tela");
        assert_eq!(c.rolagem, 0, "a spec nova mostra o começo");
        // Page Down até o fim e de volta.
        for _ in 0..10 {
            c.tecla(0x151, true);
            assentado(&mut t, &mut c);
        }
        assert_eq!(c.rolagem, maximo);
        for _ in 0..10 {
            c.tecla(0x149, true);
        }
        assert_eq!(assentado(&mut t, &mut c), topo);
        // Arrastar para cima desce na spec, e não clica em nada.
        c.ponteiro(300, 300, 1, &t.mapa);
        assert!(c.ponteiro(300, 250, 1, &t.mapa));
        assert!(!c.ponteiro(300, 250, 0, &t.mapa));
        assert_eq!(c.rolagem, 50.min(maximo));
        assert_ne!(assentado(&mut t, &mut c), topo);
        // Digitar leva ao campo com o foco, lá embaixo.
        for _ in 0..10 {
            c.tecla(0x149, true);
        }
        assentado(&mut t, &mut c);
        c.tecla(0x1e, true);
        assentado(&mut t, &mut c);
        let (campo, _) = t.mapa.alvos[0];
        assert!(campo.y0 >= 0 && campo.y1 <= 452, "{campo:?}");
    }

    #[test]
    fn clique_foca_o_campo_e_o_botao_envia() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        let mut c = alta();
        assentado(&mut t, &mut c);
        for _ in 0..10 {
            c.tecla(0x151, true);
            assentado(&mut t, &mut c);
        }
        assert!(clicar(&t, &mut c, 1));
        assentado(&mut t, &mut c);
        // O espaço marca a caixa, que ganhou o foco com o clique.
        c.tecla(0x39, true);
        assentado(&mut t, &mut c);
        assert!(clicar(&t, &mut c, 2));
        let pedido = c.pedido.take().unwrap();
        assert_eq!(
            pedido.valores[0].1,
            crate::formulario::Resposta::Marca(true)
        );
        // Fora das linhas, e fora da Tarefa, o clique não faz nada.
        c.ponteiro(5, 5, 1, &t.mapa);
        assert!(!c.ponteiro(5, 5, 0, &t.mapa));
        c.tecla(0x01, true);
        assert!(!clicar(&t, &mut c, 1));
    }

    fn usize_de(v: i32) -> usize {
        usize::try_from(v).unwrap()
    }

    /// Só a barra de título do cartão de `q`, desenhada à parte.
    fn barra_de(t: &mut Tela, titulo: &str, autor: Autor, r: Rect) -> Vec<u32> {
        let mut pixels = vec![0; 640 * 452];
        let mut alvo = Target {
            pixels: &mut pixels,
            width: 640,
            height: 452,
            stride: 640,
        };
        let mut c = Canvas::new(&mut alvo);
        c.clear(t.tema.background);
        let cabecalho = cartao::Cabecalho {
            titulo,
            autor,
            botao: (autor == Autor::Ia).then_some(("Fixar", false)),
        };
        cartao::barra(&mut c, &mut t.face, &t.tema, t.escala, r, &cabecalho);
        pixels
    }

    /// Os pixels de `r`, sem os cantos arredondados.
    fn miolo(q: &[u32], r: Rect) -> Vec<u32> {
        (usize_de(r.y0)..usize_de(r.y1))
            .flat_map(|y| q[y * 640 + usize_de(r.x0 + 8)..y * 640 + usize_de(r.x1 - 8)].to_vec())
            .collect()
    }

    fn barra_no_quadro(t: &Tela) -> Rect {
        let r = t.mapa.cartao.unwrap();
        Rect::new(r.x0, r.y0, r.x1, r.y0 + BARRA)
    }

    #[test]
    fn spec_chamada_sistema_sai_como_da_ia() {
        let json = r#"{"hud":1,"id":"a","titulo":"Sistema","layout":"coluna","paineis":[
            {"tipo":"list","titulo":"Sistema","itens":["a"]}]}"#;
        let mut c = Cockpit::default();
        c.estado(&E);
        c.mostrar(ohud::validate(json.as_bytes()).unwrap());
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        let q = assentado(&mut t, &mut c);
        let r = barra_no_quadro(&t);
        let da_ia = barra_de(&mut t, "Sistema", Autor::Ia, r);
        let de_fabrica = barra_de(&mut t, "Sistema", Autor::Sistema, r);
        assert_eq!(miolo(&q, r), miolo(&da_ia, r));
        assert_ne!(miolo(&q, r), miolo(&de_fabrica, r));
    }

    /// Nada do cartão nos 16 px junto da Faixa.
    fn faixa_livre(t: &Tela, q: &[u32]) {
        let fundo = t.tema.background.premul();
        let livre = &q[..640 * usize_de(DA_FAIXA)];
        // Sem a barra de rolagem, na borda direita.
        let sujo = livre
            .chunks(640)
            .any(|l| l[..636].iter().any(|&p| p != fundo));
        assert!(!sujo, "o cartão chegou à Faixa");
    }

    #[test]
    fn a_barra_fica_no_topo_quando_a_spec_rola() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        let mut c = alta();
        let antes = assentado(&mut t, &mut c);
        let de_cima = miolo(&antes, barra_no_quadro(&t));
        faixa_livre(&t, &antes);
        for ponteiro in [false, true, true] {
            if ponteiro {
                c.ponteiro(100, 100, 0, &t.mapa);
            }
            c.tecla(0x151, true);
            let depois = assentado(&mut t, &mut c);
            faixa_livre(&t, &depois);
            assert_eq!(t.mapa.cartao.unwrap().y0, DA_FAIXA);
            if !ponteiro {
                assert_eq!(miolo(&depois, barra_no_quadro(&t)), de_cima);
            }
            let teto = DA_FAIXA + BARRA;
            assert!(t.mapa.alvos.iter().all(|(r, _)| r.y0 >= teto));
        }
    }

    #[test]
    fn o_cartao_sob_o_ponteiro_avanca() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        let mut c = alta();
        let parado = assentado(&mut t, &mut c);
        // Entrar no cartão muda o quadro; mexer dentro dele, não.
        assert!(c.ponteiro(100, 100, 0, &t.mapa));
        let avancado = assentado(&mut t, &mut c);
        assert_ne!(parado, avancado);
        assert!(!c.ponteiro(110, 100, 0, &t.mapa));
        assert!(c.ponteiro(2, 2, 0, &t.mapa));
        assert_eq!(assentado(&mut t, &mut c), parado);
    }

    #[test]
    fn alto_contraste_sem_degraus() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        t.tema = holo::Theme::parse(include_str!("../../../data/themes/contraste.tema")).unwrap();
        let mut c = alta();
        let q = assentado(&mut t, &mut c);
        let r = t.mapa.cartao.unwrap();
        let fundo = t.tema.background.premul();
        for y in 40..440 {
            assert_eq!(q[y * 640 + usize_de(r.x1)], fundo, "{y}");
        }
        // O ponteiro sobre o cartão não o move.
        c.ponteiro(100, 100, 0, &t.mapa);
        assert_eq!(assentado(&mut t, &mut c), q);
    }

    #[test]
    fn mini_hud_recolhe() {
        let (w, h, curto) = MINI;
        for (largura, recolhido) in [(w, false), (curto, true)] {
            let mut t = Tela::new(largura, h, Scale::default()).unwrap();
            assert!(t.mini(&E, recolhido).is_some());
        }
    }
}

#[cfg(test)]
mod tests_movimento {
    use super::*;
    use crate::movimento::Atividade;
    use holo::Scale;

    const E: Estado = Estado {
        cpus: 2,
        cpu: 10,
        ram: 25,
        rede: Rede::Segura,
        dma_isolado: true,
        minuto: Some(754),
    };

    fn em(modo: Modo, atividade: Atividade) -> Cockpit {
        let mut c = Cockpit::default();
        c.estado(&E);
        c.modo = modo;
        c.movimento.atividade = atividade;
        c
    }

    /// O quadro de animação é o quadro inteiro do mesmo instante, e nada muda
    /// fora da área que se mexe: nem texto nem cartão passa por cima dela.
    #[test]
    fn quadro_animado_e_igual_ao_inteiro() {
        for (w, h) in [(640, 452), (1280, 692), (1920, 1052)] {
            for escala in [100, 150] {
                for modo in [Modo::Repouso, Modo::Conversa, Modo::Tarefa] {
                    for atividade in [Atividade::Nenhuma, Atividade::Pensando] {
                        let onde = format!("{w}x{h} {escala}% {modo:?} {atividade:?}");
                        let mut c = em(modo, atividade);
                        c.conversa.dizer(String::from("ola"));
                        let mut t = Tela::new(w, h, Scale::new(escala)).unwrap();
                        let parado = t.desenhar_modo(&c, &E).unwrap().to_vec();
                        let Some(area) = t.mapa.movel else {
                            assert!(!t.tem_movel(), "{onde}");
                            continue;
                        };
                        for _ in 0..7 {
                            c.movimento.andar(100_000_000);
                        }
                        let (r, animado) = t.animar(c.movimento).unwrap();
                        let animado = animado.to_vec();
                        assert_eq!(r, area, "{onde}");
                        assert_ne!(parado, animado, "{onde}: nada se mexeu");
                        let w = usize::from(w);
                        for (i, (a, b)) in parado.iter().zip(&animado).enumerate() {
                            let x = i32::try_from(i % w).unwrap();
                            let y = i32::try_from(i / w).unwrap();
                            let dentro =
                                (area.x0..area.x1).contains(&x) && (area.y0..area.y1).contains(&y);
                            assert!(dentro || a == b, "{onde}: ({x}, {y}) fora da área");
                        }
                        let mut novo = Tela::new(t.largura, t.altura, Scale::new(escala)).unwrap();
                        let inteiro = novo.desenhar_modo(&c, &E).unwrap();
                        assert!(animado == inteiro, "{onde}: diverge do quadro inteiro");
                    }
                }
            }
        }
    }

    #[test]
    fn so_os_modos_com_nucleo_se_mexem() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        for (modo, mexe) in [
            (Modo::Boot, false),
            (Modo::Repouso, true),
            (Modo::Conversa, true),
            (Modo::Tarefa, false),
            (Modo::Foco, false),
            (Modo::Alerta, false),
            (Modo::Resgate, false),
        ] {
            t.desenhar_modo(&em(modo, Atividade::Nenhuma), &E).unwrap();
            assert_eq!(t.tem_movel(), mexe, "{modo:?}");
        }
    }

    #[test]
    fn reducao_de_movimento_diz_a_atividade_em_texto() {
        for (w, h) in [(640, 452), (1280, 692)] {
            for modo in [Modo::Repouso, Modo::Conversa] {
                let mut t = Tela::new(w, h, Scale::default()).unwrap();
                let mut c = em(modo, Atividade::Nenhuma);
                c.movimento.reduzido = true;
                let sem = t.desenhar_modo(&c, &E).unwrap().to_vec();
                c.movimento.atividade = Atividade::Executando;
                let com = t.desenhar_modo(&c, &E).unwrap().to_vec();
                assert_ne!(sem, com, "{w}x{h} {modo:?}");
            }
        }
    }
}
