//! O arranjo Cabine (T-876; ADR 0091, item 4): com área lógica a partir de
//! 1280x720, o Repouso, a Conversa e a Tarefa mostram painéis em volta do
//! núcleo, em lugares fixos. Menor que isso, o Compacto continua como era.

// Coordenadas: `c`, `e`, `h`, `r`, `w`, `x`, `y`.
#![allow(clippy::many_single_char_names)]

use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Command, Paint, Rect, Target};
use holo::{Align, Dim, Direction, Kind, MAX_DIM, Style, Tree};
use ohud::Spec;

use crate::cartao::{self, Autor};
use crate::conversa::{Quem, campo};
use crate::estado::Estado;
use crate::fabrica::Painel;
use crate::modo::{Cockpit, Modo};
use crate::nucleo::Nucleo;
use crate::paineis;
use crate::repouso::Tela;

/// Menor área lógica da Cabine e da Cabine ampla, contada a Faixa (28 px),
/// que fica acima da superfície.
const CABINE: (i32, i32) = (1280, 692);
const AMPLA: (i32, i32) = (1920, 1052);
/// Do topo da superfície ao núcleo, e quanto sobra embaixo dele para a legenda
/// e o texto, em px lógicos.
const ACIMA: i32 = 60;
const ABAIXO: i32 = 200;
/// Letras por linha e linhas da conversa que cabem embaixo do núcleo, com o
/// campo e a dica.
const COLUNAS: usize = 96;
const FALAS: usize = 4;

/// Um lugar fixo: o retângulo do cartão, em px lógicos da superfície.
type Lugar = (Painel, Rect);

/// Os lugares de fábrica na área lógica de `w` por `h`: nenhum a menos de
/// 16 px da Faixa. Na ampla, o canto de cima à direita fica para os painéis
/// fixados pelo usuário (T-877).
fn lugares(w: i32, h: i32) -> Vec<Lugar> {
    let lugar = |x: i32, y: i32, l: i32, a: i32| Rect::new(x, y, x + l, y + a);
    let mut v = Vec::new();
    if w < CABINE.0 || h < CABINE.1 {
        return v;
    }
    if w >= AMPLA.0 && h >= AMPLA.1 {
        v.push((Painel::Sistema, lugar(60, 48, 400, 230)));
        v.push((Painel::Avisos, lugar(120, 302, 370, 170)));
        v.push((Painel::Uso, lugar(190, 492, 430, 250)));
        v.push((Painel::Desempenho, lugar(w - 570, 338, 420, 250)));
        v.push((Painel::Rede, lugar(w - 490, 612, 410, 200)));
    } else {
        v.push((Painel::Sistema, lugar(24, 24, 400, 230)));
        v.push((Painel::Avisos, lugar(40, 272, 370, 170)));
        v.push((Painel::Rede, lugar(w - 440, 24, 410, 200)));
        v.push((Painel::Desempenho, lugar(w - 452, 270, 420, 250)));
    }
    v
}

/// Onde a spec da Tarefa fica: no lugar de "Uso agora" na ampla e no de
/// "Avisos" na outra, até o fim da tela.
fn lugar_da_tarefa(w: i32, h: i32) -> Rect {
    let (x, y) = if w >= AMPLA.0 && h >= AMPLA.1 {
        (60, 492)
    } else {
        (24, 272)
    };
    // Na menor, a legenda começa perto do meio: o cartão é mais estreito.
    let largura = if w >= AMPLA.0 && h >= AMPLA.1 {
        480
    } else {
        372
    };
    Rect::new(x, y, x + largura, h - 16)
}

/// O painel que sai para dar lugar à spec da Tarefa.
fn cedido(w: i32, h: i32) -> Painel {
    if w >= AMPLA.0 && h >= AMPLA.1 {
        Painel::Uso
    } else {
        Painel::Avisos
    }
}

impl Tela {
    /// A área lógica: já contada a escala de acessibilidade.
    fn area_logica(&self) -> (i32, i32) {
        let escala = i32::from(self.escala.percent());
        (
            i32::from(self.largura) * 100 / escala,
            i32::from(self.altura) * 100 / escala,
        )
    }

    /// Se este quadro de `c` é da Cabine.
    #[must_use]
    pub fn e_cabine(&self, c: &Cockpit) -> bool {
        let (w, h) = self.area_logica();
        w >= CABINE.0
            && h >= CABINE.1
            && matches!(c.modo, Modo::Repouso | Modo::Conversa | Modo::Tarefa)
    }

    fn nucleo_da_cabine(&self) -> Nucleo {
        let (w, h) = self.area_logica();
        let raio = (h - ACIMA - ABAIXO) / 2;
        let lado = self.escala.px(raio * 208 / 100 + 1);
        let (x, y) = (self.escala.px(w / 2), self.escala.px(ACIMA + raio));
        Nucleo::na_area(Rect::new(
            x - lado / 2,
            y - lado / 2,
            x - lado / 2 + lado,
            y - lado / 2 + lado,
        ))
    }

    /// Núcleo, legenda e texto do modo, painéis de fábrica e, na Tarefa, a
    /// spec mais nova.
    pub(crate) fn cabine(&mut self, c: &Cockpit, e: &Estado) -> Option<()> {
        let (w, h) = self.area_logica();
        self.fundo_e_nucleo(self.nucleo_da_cabine(), e, c.movimento);
        self.abaixo_do_nucleo(c, e)?;
        let spec = c.specs.last().filter(|_| c.modo == Modo::Tarefa);
        let fora = spec.map(|_| cedido(w, h));
        for (painel, lugar) in lugares(w, h) {
            if Some(painel) == fora {
                continue;
            }
            let ficha = painel.spec(e, c.saude, &c.historico)?;
            let lugar = self.fisico(lugar);
            if painel == Painel::Desempenho {
                self.mapa.grafico = Some(lugar);
            }
            self.cartao_fixo(c, &ficha, lugar)?;
        }
        if let Some(spec) = spec {
            let lugar = self.fisico(lugar_da_tarefa(w, h));
            self.cartao_da_tarefa(c, spec, lugar)?;
        }
        Some(())
    }

    fn fisico(&self, r: Rect) -> Rect {
        let px = |v| self.escala.px(v);
        Rect::new(px(r.x0), px(r.y0), px(r.x1), px(r.y1))
    }

    /// Legenda dos anéis e, na Conversa e na Tarefa sem spec, o texto do modo.
    fn abaixo_do_nucleo(&mut self, c: &Cockpit, e: &Estado) -> Option<()> {
        let (w, h) = self.area_logica();
        let t = self.tema;
        let linhas: Vec<(String, i32, Color)> = match c.modo {
            Modo::Conversa => {
                let falas = c.conversa.linhas(COLUNAS, FALAS);
                let mut v: Vec<_> = falas
                    .into_iter()
                    .map(|(quem, linha)| match quem {
                        Quem::Voce => (linha, 14, t.text_dim),
                        Quem::Assistente => (linha, 14, t.text),
                    })
                    .collect();
                v.push((campo(&c.digitado, COLUNAS), 14, t.accent_2));
                v.push((String::from(c.conversa.dica()), 12, t.text_dim));
                v
            }
            Modo::Tarefa if c.specs.is_empty() => alloc::vec![
                (String::from("Nenhum plano em execução"), 14, t.text),
                (String::from("Nada a confirmar. Esc volta."), 12, t.text_dim),
            ],
            _ => Vec::new(),
        };
        // Com redução de movimento, a atividade é dita em texto.
        let mut linhas = linhas;
        if let Some(a) = c
            .movimento
            .atividade
            .texto()
            .filter(|_| c.movimento.reduzido)
        {
            linhas.push((String::from(a), 12, t.text_dim));
        }
        let coluna = Style {
            direction: Direction::Column,
            align: Align::Center,
            width: Dim::Px(w),
            gap: 4,
            ..Style::default()
        };
        let mut a = Tree::new(coluna);
        let raiz = a.root();
        let fila = Style {
            gap: 24,
            ..Style::default()
        };
        let fila = a.add(raiz, Kind::Box, fila).ok()?;
        let (itens, _) = self.legenda(e);
        for (text, color) in itens {
            let kind = Kind::Text {
                text,
                size: 13,
                color,
            };
            a.add(fila, kind, Style::default()).ok()?;
        }
        for (text, size, color) in linhas {
            let kind = Kind::Text { text, size, color };
            a.add(raiz, kind, Style::default()).ok()?;
        }
        let topo = self.escala.px(h - ABAIXO + 28);
        self.pintar(&a, (0, topo))
    }

    /// Dispõe `arvore` com o canto em `origem` e a pinta.
    fn pintar(&mut self, arvore: &Tree, origem: (i32, i32)) -> Option<()> {
        let mut arvore = arvore.scaled(self.escala);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        holo::layout(&mut arvore, &self.face, w, h);
        arvore.style_mut(arvore.root())?.offset = origem;
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        holo::paint(&arvore, &mut Canvas::new(&mut alvo), &mut self.face);
        Some(())
    }

    /// Um cartão de fábrica: sem rolagem nem clique, com a altura que pedir,
    /// até o fim do lugar.
    fn cartao_fixo(&mut self, c: &Cockpit, spec: &Spec, lugar: Rect) -> Option<()> {
        let escala = i32::from(self.escala.percent());
        let largura = (lugar.x1 - lugar.x0) * 100 / escala;
        let raiz = Style {
            direction: Direction::Column,
            align: Align::Stretch,
            width: Dim::Px(largura),
            ..Style::default()
        };
        let mut a = Tree::new(raiz);
        let no = a.root();
        let montado = paineis::montar(&mut a, no, &self.tema, spec, c, largura)?;
        let mut a = a.scaled(self.escala);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        holo::layout(&mut a, &self.face, lugar.x1 - lugar.x0, MAX_DIM);
        let (barra, corpo) = (a.rect(montado.barra)?, a.rect(montado.corpo)?);
        let fim = (lugar.y0 + corpo.y1).min(lugar.y1);
        let inteiro = Rect::new(lugar.x0, lugar.y0, lugar.x1, fim);
        let barra = Rect::new(
            inteiro.x0,
            inteiro.y0,
            inteiro.x1,
            inteiro.y0 + barra.y1 - barra.y0,
        );
        a.style_mut(a.root())?.offset = (lugar.x0, lugar.y0);
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        let mut canvas = Canvas::new(&mut alvo);
        cartao::corpo(&mut canvas, &self.tema, self.escala, inteiro, 0);
        canvas.run(&[Command::PushClip(inteiro)]);
        holo::paint(&a, &mut canvas, &mut self.face);
        canvas.run(&[Command::PopClip]);
        cartao::barra(
            &mut canvas,
            &mut self.face,
            &self.tema,
            self.escala,
            barra,
            &spec.title,
            Autor::Sistema,
        );
        Some(())
    }

    /// A spec da IA no lugar da Tarefa: rola, avança sob o ponteiro e aceita
    /// cliques, como o cartão de tela cheia.
    fn cartao_da_tarefa(&mut self, c: &Cockpit, spec: &Spec, lugar: Rect) -> Option<()> {
        let escala = i32::from(self.escala.percent());
        let folga = cartao::folga(&self.tema);
        let largura = (lugar.x1 - lugar.x0) * 100 / escala;
        let raiz = Style {
            direction: Direction::Column,
            align: Align::Stretch,
            width: Dim::Px(largura),
            ..Style::default()
        };
        let mut a = Tree::new(raiz);
        let no = a.root();
        let montado = paineis::montar(&mut a, no, &self.tema, spec, c, largura)?;
        let mut a = a.scaled(self.escala);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        holo::layout(&mut a, &self.face, lugar.x1 - lugar.x0, MAX_DIM);
        let vista = crate::modos::Vista {
            origem: (lugar.x0, lugar.y0),
            teto: lugar.y0,
            fundo: lugar.y1,
            baixo: self.escala.px(folga),
        };
        let q = self.rolar(&mut a, &montado, c, vista)?;
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        let mut canvas = Canvas::new(&mut alvo);
        let sobra = self.escala.px(folga);
        let avancado = q.avanco;
        let recorte = Rect::new(
            lugar.x0 - avancado,
            lugar.y0,
            lugar.x1 + sobra,
            lugar.y1 + sobra,
        );
        canvas.run(&[Command::PushClip(recorte)]);
        cartao::corpo(&mut canvas, &self.tema, self.escala, q.cartao, q.avanco);
        holo::paint(&a, &mut canvas, &mut self.face);
        cartao::barra(
            &mut canvas,
            &mut self.face,
            &self.tema,
            self.escala,
            q.barra,
            &spec.title,
            Autor::Ia,
        );
        let (rolagem, maximo) = (self.mapa.rolagem, self.mapa.maximo);
        if maximo > 0 {
            let visivel = i64::from(lugar.y1 - lugar.y0);
            let barra = (visivel * visivel / (visivel + i64::from(maximo))).max(8);
            let y = i64::from(rolagem) * (visivel - barra) / i64::from(maximo);
            let y = lugar.y0 + i32::try_from(y).ok()?;
            let r = Rect::new(
                lugar.x1 - 4,
                y,
                lugar.x1 - 1,
                y + i32::try_from(barra).ok()?,
            );
            canvas.fill_rect(r, &Paint::Solid(self.tema.text_dim));
        }
        canvas.run(&[Command::PopClip]);
        Some(())
    }
}

#[cfg(test)]
mod tests;
