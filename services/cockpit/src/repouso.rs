//! Modo Repouso (ADR 0041, item 4): a esfera central, os anéis de CPU, RAM,
//! rede e segurança, o relógio e o indicador de isolamento de DMA. O texto é
//! uma árvore do `holo`; a esfera e os anéis são desenhados com o `forge` no
//! espaço que o layout deixa no meio.

// Coordenadas: `x`, `y`, `w`, `h`, `r`.
#![allow(clippy::many_single_char_names)]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Face, Fx, Paint, Path, Point, Rect, Stop, Target, from_px};
use holo::{Align, Dim, Direction, Justify, Kind, NodeId, Scale, Style, Theme, Tree};
use ofont::Font;

use crate::estado::{Estado, Rede};
use crate::rolagem::Mapa;

const FONTE: &[u8] = include_bytes!("../../../data/fonts/Inter-Regular.ttf");
const TEMA: &str = include_str!("../../../data/themes/optimus.tema");
const CACHE: usize = 128 * 1024;

/// Seno do primeiro quadrante em 16 passos, em 16.16.
const SENO: [i64; 17] = [
    0, 6424, 12785, 19024, 25080, 30893, 36410, 41576, 46341, 50660, 54491, 57798, 60547, 62714,
    64277, 65220, 65536,
];
/// Passos de uma volta.
const VOLTA: u32 = 64;

/// Seno e cosseno de `passo`/64 de volta.
fn seno_cosseno(passo: u32) -> (i64, i64) {
    let seno = |p: u32| {
        let p = p % VOLTA;
        let q = (p % 16) as usize;
        match p / 16 {
            0 => SENO[q],
            1 => SENO[16 - q],
            2 => -SENO[q],
            _ => -SENO[16 - q],
        }
    };
    (seno(passo), seno(passo + 16))
}

/// Arco de `por_cento` de volta, do topo, no sentido do relógio.
fn arco(centro: Point, raio: Fx, por_cento: u8) -> Path {
    let passos = (u32::from(por_cento.min(100)) * VOLTA + 50) / 100;
    let mut p = Path::new();
    for i in 0..=passos {
        let (s, c) = seno_cosseno(i);
        let dx = Fx::try_from((i64::from(raio) * s) >> 16).unwrap_or(0);
        let dy = Fx::try_from((i64::from(raio) * c) >> 16).unwrap_or(0);
        let (x, y) = (centro.x + dx, centro.y - dy);
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    p
}

/// O que o cockpit precisa para desenhar o Repouso, numa área fixa.
pub struct Tela {
    pub(crate) face: Face<'static>,
    pub(crate) tema: Theme,
    pub(crate) escala: Scale,
    pub(crate) largura: u16,
    pub(crate) altura: u16,
    pub(crate) pixels: Vec<u32>,
    /// O que o último [`Tela::desenhar_modo`] pôs na tela.
    pub mapa: Mapa,
}

impl Tela {
    /// `None` se a fonte ou o tema embutidos forem recusados, ou se a área
    /// for vazia.
    #[must_use]
    pub fn new(largura: u16, altura: u16, escala: Scale) -> Option<Self> {
        let area = usize::from(largura) * usize::from(altura);
        if area == 0 {
            return None;
        }
        Some(Self {
            face: Face::new(Font::parse(FONTE).ok()?, CACHE),
            tema: Theme::parse(TEMA).ok()?,
            escala,
            largura,
            altura,
            pixels: alloc::vec![0; area],
            mapa: Mapa::default(),
        })
    }

    /// A árvore em px lógicos e o nó que reserva o lugar da esfera.
    fn arvore(&self, e: &Estado) -> Option<(Tree, NodeId)> {
        let t = self.tema;
        let coluna = Style {
            direction: Direction::Column,
            align: Align::Center,
            width: Dim::Px(i32::from(self.largura) * 100 / i32::from(self.escala.percent())),
            height: Dim::Px(i32::from(self.altura) * 100 / i32::from(self.escala.percent())),
            padding: holo::Edges::all(8),
            gap: 4,
            ..Style::default()
        };
        let mut a = Tree::new(coluna);
        let raiz = a.root();
        let texto = |a: &mut Tree, pai: NodeId, text: String, size: i32, color: Color| {
            a.add(pai, Kind::Text { text, size, color }, Style::default())
                .ok()
        };
        let hora = e.minuto.map_or_else(
            || String::from("--:--"),
            |m| format!("{:02}:{:02}", m / 60, m % 60),
        );
        texto(&mut a, raiz, hora, 40, t.text)?;
        texto(&mut a, raiz, String::from("UTC"), 12, t.text_dim)?;
        let meio = Style {
            grow: 1,
            align_self: Some(Align::Stretch),
            ..Style::default()
        };
        let esfera = a.add(raiz, Kind::Box, meio).ok()?;
        let linha = Style {
            justify: Justify::Center,
            gap: 18,
            ..Style::default()
        };
        let legenda = a.add(raiz, Kind::Box, linha).ok()?;
        let cpus = if e.cpus == 1 { "CPU" } else { "CPUs" };
        let seguranca = if e.dma_isolado {
            ("Segurança em ordem", t.ok)
        } else {
            ("Segurança: atenção", t.alert)
        };
        let rede = match e.rede {
            Rede::Segura => t.text,
            Rede::Desconectada => t.text_dim,
            Rede::SemDns | Rede::EmClaro => t.alert,
        };
        for (s, cor) in [
            (format!("{} {cpus}", e.cpus), t.accent),
            (format!("RAM {}%", e.ram), t.accent_2),
            (String::from(e.rede.texto()), rede),
            (String::from(seguranca.0), seguranca.1),
        ] {
            texto(&mut a, legenda, s, 13, cor)?;
        }
        // A linha existe sempre, para a esfera não mudar de lugar.
        let aviso = if e.dma_isolado {
            " "
        } else {
            "Isolamento de DMA ausente"
        };
        texto(&mut a, raiz, String::from(aviso), 13, t.alert)?;
        Some((a, esfera))
    }

    /// Desenha o Repouso e devolve os pixels `ARGB8888`, linha a linha.
    pub fn desenhar(&mut self, e: &Estado) -> Option<&[u32]> {
        let (logica, esfera) = self.arvore(e)?;
        let mut arvore = logica.scaled(self.escala);
        holo::layout(
            &mut arvore,
            &self.face,
            i32::from(self.largura),
            i32::from(self.altura),
        );
        let area = arvore.rect(esfera)?;
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        let mut c = Canvas::new(&mut alvo);
        c.clear(self.tema.background);
        aneis(&mut c, &self.tema, self.escala, area, e);
        holo::paint(&arvore, &mut c, &mut self.face);
        Some(&self.pixels)
    }
}

/// A esfera de raio `r`: a representação da IA.
pub(crate) fn esfera(c: &mut Canvas<'_, '_>, t: &Theme, centro: Point, r: Fx) {
    let luz = Paint::Radial {
        center: Point::new(centro.x - r / 3, centro.y - r / 3),
        radius: r + r / 2,
        stops: alloc::vec![
            Stop {
                pos: 0,
                color: t.accent,
            },
            Stop {
                pos: 65536,
                color: t.surface,
            },
        ],
    };
    let bola = Path::ellipse(centro.x - r, centro.y - r, 2 * r, 2 * r);
    c.fill_path(&bola, forge::FillRule::NonZero, &luz);
}

/// A esfera e, em volta, um anel por leitura: a trilha inteira e o arco.
fn aneis(c: &mut Canvas<'_, '_>, t: &Theme, escala: Scale, area: Rect, e: &Estado) {
    let raio = (area.x1 - area.x0).min(area.y1 - area.y0) / 2 - escala.px(4);
    if raio <= 0 {
        return;
    }
    let centro = Point::new(
        from_px(i32::midpoint(area.x0, area.x1)),
        from_px(i32::midpoint(area.y0, area.y1)),
    );
    esfera(c, t, centro, from_px(raio) / 2);
    let rede = match e.rede {
        Rede::Segura => (100, t.ok),
        Rede::Desconectada => (0, t.text_dim),
        Rede::SemDns | Rede::EmClaro => (100, t.alert),
    };
    let seguranca = if e.dma_isolado {
        (100, t.ok)
    } else {
        (50, t.alert)
    };
    let largura = from_px(escala.px(6));
    // De dentro para fora, na ordem da legenda.
    let anel = [(100, t.accent), (e.ram, t.accent_2), rede, seguranca];
    for (i, (parte, cor)) in (0..).zip(anel) {
        let raio = from_px(raio) * (64 + 12 * i) / 100;
        let trilha = arco(centro, raio, 100);
        c.stroke_path(&trilha, largura, &Paint::Solid(t.surface));
        if parte > 0 {
            c.stroke_path(&arco(centro, raio, parte), largura, &Paint::Solid(cor));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Estado = Estado {
        cpus: 1,
        ram: 25,
        rede: Rede::Segura,
        dma_isolado: true,
        minuto: Some(12 * 60 + 34),
    };

    fn quadro(e: &Estado) -> Vec<u32> {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        t.desenhar(e).unwrap().to_vec()
    }

    #[test]
    fn cada_leitura_muda_o_quadro() {
        let base = quadro(&BASE);
        assert_eq!(base, quadro(&BASE), "determinístico");
        for outro in [
            Estado { cpus: 2, ..BASE },
            Estado { ram: 90, ..BASE },
            Estado {
                rede: Rede::EmClaro,
                ..BASE
            },
            Estado {
                dma_isolado: false,
                ..BASE
            },
            Estado {
                minuto: None,
                ..BASE
            },
        ] {
            assert_ne!(base, quadro(&outro), "{outro:?}");
        }
    }

    #[test]
    fn tudo_opaco_e_cabe_nas_escalas() {
        for escala in [100, 200, 300] {
            let mut t = Tela::new(640, 452, Scale::new(escala)).unwrap();
            let q = t.desenhar(&BASE).unwrap();
            assert!(q.iter().all(|p| p >> 24 == 0xff), "{escala}");
        }
        assert!(Tela::new(0, 452, Scale::default()).is_none());
    }

    #[test]
    fn arco_fecha_a_volta() {
        assert_eq!(seno_cosseno(0), (0, 65536));
        assert_eq!(seno_cosseno(16), (65536, 0));
        assert_eq!(seno_cosseno(32), (0, -65536));
        assert_eq!(seno_cosseno(48), (-65536, 0));
    }
}
