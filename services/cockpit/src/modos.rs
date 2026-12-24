//! O desenho dos modos além do Repouso (T-719): quase só texto, numa coluna
//! do `holo`, com a esfera onde o SDD a pede.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Point, Target, from_px};
use holo::{Align, Dim, Direction, Kind, Style, Tree};
use ohud::Spec;

use crate::estado::{Estado, Rede};
use crate::fontes::Fonte;
use crate::modo::{Cockpit, Modo};
use crate::paineis;
use crate::repouso::{Tela, esfera};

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
            self.coluna(Vec::new(), Align::Stretch, 8, Some((spec, &c.fontes)))?;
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
        spec: Option<(&Spec, &[Fonte])>,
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
        if let Some((spec, fontes)) = spec {
            let largura = logico(self.largura) - 2 * margem;
            paineis::montar(&mut arvore, raiz, &self.tema, spec, fontes, largura)?;
        }
        let mut arvore = arvore.scaled(self.escala);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        holo::layout(&mut arvore, &self.face, w, h);
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        let mut c = Canvas::new(&mut alvo);
        c.clear(self.tema.background);
        holo::paint(&arvore, &mut c, &mut self.face);
        Some(())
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

    #[test]
    fn mini_hud_recolhe() {
        let (w, h, curto) = MINI;
        for (largura, recolhido) in [(w, false), (curto, true)] {
            let mut t = Tela::new(largura, h, Scale::default()).unwrap();
            assert!(t.mini(&E, recolhido).is_some());
        }
    }
}
