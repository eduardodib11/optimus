//! O desenho dos modos além do Repouso (T-719): quase só texto, numa coluna
//! do `holo`, com a esfera onde o SDD a pede.

// Coordenadas: `w`, `h`, `r`, `y`.
#![allow(clippy::many_single_char_names)]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Paint, Point, Rect, Target, from_px};
use holo::{Align, Dim, Direction, Kind, MAX_DIM, NodeId, Style, Tree};
use ohud::Spec;

use crate::estado::{Estado, Rede};
use crate::modo::{Cockpit, Modo};
use crate::nucleo::esfera;
use crate::paineis;
use crate::repouso::Tela;
use crate::rolagem::Mapa;

/// Largura da barra de rolagem, em px.
const BARRA: i32 = 3;

/// Largura, altura e largura recolhida do mini-HUD do Foco.
pub const MINI: (u16, u16, u16) = (240, 32, 72);

/// Uma linha de texto: conteúdo, tamanho em px lógicos e cor.
type Linha = (String, i32, Color);

fn hora(e: &Estado) -> String {
    e.minuto.map_or_else(
        || String::from("--:--"),
        |m| format!("{:02}:{:02}", m / 60, m % 60),
    )
}

impl Tela {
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
                for linha in &c.linhas {
                    por(&format!("Você: {linha}"), 14, t.text);
                }
                por(&format!("> {}_", c.digitado), 14, t.accent_2);
                por("Sem IA ligada. Esc volta.", 12, t.text_dim);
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
        if c.modo == Modo::Repouso {
            return self.desenhar(e);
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
            Modo::Conversa => Some(24 + i32::try_from(c.digitado.len()).unwrap_or(0) / 2),
            _ => None,
        };
        if let Some(raio) = raio {
            let (w, h) = (i32::from(self.largura), i32::from(self.altura));
            let raio = self.escala.px(raio);
            let mut alvo = Target {
                pixels: &mut self.pixels,
                width: w,
                height: h,
                stride: usize::from(self.largura),
            };
            let mut canvas = Canvas::new(&mut alvo);
            let centro = Point::new(from_px(w / 2), from_px(h - raio - self.escala.px(12)));
            esfera(&mut canvas, &self.tema, centro, from_px(raio));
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

    /// Fundo e uma coluna de textos ou os cartões de `spec`.
    fn coluna(
        &mut self,
        linhas: Vec<Linha>,
        align: Align,
        margem: i32,
        spec: Option<(&Spec, &Cockpit)>,
    ) -> Option<()> {
        let logico = |px: u16| i32::from(px) * 100 / i32::from(self.escala.percent());
        let estilo = Style {
            direction: Direction::Column,
            align,
            width: Dim::Px(logico(self.largura)),
            height: Dim::Px(logico(self.altura)),
            padding: holo::Edges::all(margem),
            gap: 6,
            ..Style::default()
        };
        let mut arvore = Tree::new(estilo);
        let raiz = arvore.root();
        for (text, size, color) in linhas {
            let texto = Kind::Text { text, size, color };
            arvore.add(raiz, texto, Style::default()).ok()?;
        }
        let mut alvos = Vec::new();
        if let Some((spec, c)) = spec {
            let largura = logico(self.largura) - 2 * margem;
            alvos = paineis::montar(&mut arvore, raiz, &self.tema, spec, c, largura)?;
        }
        let mut arvore = arvore.scaled(self.escala);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        // Uma spec é disposta na altura que pedir, e o quadro mostra um
        // trecho dela.
        let alta = if spec.is_some() { MAX_DIM } else { h };
        holo::layout(&mut arvore, &self.face, w, alta);
        if let Some((_, c)) = spec {
            self.rolar(&mut arvore, &alvos, c, self.escala.px(margem));
        }
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        let mut c = Canvas::new(&mut alvo);
        c.clear(self.tema.background);
        holo::paint(&arvore, &mut c, &mut self.face);
        // A barra diz que há mais spec e onde se está nela.
        let Mapa {
            rolagem, maximo, ..
        } = self.mapa;
        if maximo > 0 {
            let barra = (i64::from(h) * i64::from(h) / i64::from(h + maximo)).max(8);
            let y = i64::from(rolagem) * (i64::from(h) - barra) / i64::from(maximo);
            let (y, barra) = (i32::try_from(y).ok()?, i32::try_from(barra).ok()?);
            let r = Rect::new(w - BARRA - 1, y, w - 1, y + barra);
            c.fill_rect(r, &Paint::Solid(self.tema.text_dim));
        }
        Some(())
    }

    /// Escolhe quanto rolar a árvore já disposta, desloca-a e anota no mapa
    /// onde ficaram as linhas clicáveis.
    fn rolar(&mut self, arvore: &mut Tree, alvos: &[paineis::Alvo], c: &Cockpit, margem: i32) {
        let raiz = arvore.root();
        let fim = |id: &NodeId| arvore.rect(*id).map(|r| r.y1);
        let conteudo = arvore.children(raiz).iter().filter_map(fim).max();
        let h = i32::from(self.altura);
        let maximo = (conteudo.unwrap_or(0) + margem - h).max(0);
        let mut rolagem = c.rolagem.clamp(0, maximo);
        if c.seguir_foco {
            let trecho = || alvos.iter().filter(|a| a.segue);
            let rects = |a: &paineis::Alvo| arvore.rect(a.no);
            if let Some(y1) = trecho().filter_map(rects).map(|r| r.y1).max() {
                rolagem = rolagem.max(y1 + margem - h);
            }
            if let Some(y0) = trecho().filter_map(rects).map(|r| r.y0).min() {
                rolagem = rolagem.min(y0 - margem);
            }
            rolagem = rolagem.clamp(0, maximo);
        }
        self.mapa = Mapa {
            alvos: alvos
                .iter()
                .filter_map(|a| {
                    let r = arvore.rect(a.no)?;
                    let r = Rect::new(r.x0, r.y0 - rolagem, r.x1, r.y1 - rolagem);
                    Some((r, a.item?))
                })
                .collect(),
            rolagem,
            maximo,
        };
        if let Some(estilo) = arvore.style_mut(raiz) {
            estilo.offset = (0, -rolagem);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use holo::Scale;

    const E: Estado = Estado {
        cpus: 1,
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

    #[test]
    fn mini_hud_recolhe() {
        let (w, h, curto) = MINI;
        for (largura, recolhido) in [(w, false), (curto, true)] {
            let mut t = Tela::new(largura, h, Scale::default()).unwrap();
            assert!(t.mini(&E, recolhido).is_some());
        }
    }
}
