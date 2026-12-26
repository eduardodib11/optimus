//! Modo Repouso (ADR 0041, item 4; ADR 0091): o núcleo, o relógio, a legenda
//! dos anéis e o indicador de isolamento de DMA. O texto é uma árvore do
//! `holo`; o [`Nucleo`](crate::nucleo) é desenhado no espaço que o layout
//! deixa.

// Coordenadas: `x`, `y`, `w`, `h`, `r`.
#![allow(clippy::many_single_char_names)]

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use forge::{Canvas, Color, Face, Layer, Point, Rect, Target, from_px};
use holo::{Align, Dim, Direction, Justify, Kind, NodeId, Scale, Style, Theme, Tree};
use ofont::Font;

use crate::estado::{Estado, Rede};
use crate::modo::{Cockpit, Modo};
use crate::movimento::{Atividade, Movimento};
use crate::nucleo::{Nucleo, face, linhas};
use crate::rolagem::Mapa;

const FONTE: &[u8] = include_bytes!("../../../data/fonts/Inter-Regular.ttf");
const TEMA: &str = include_str!("../../../data/themes/optimus.tema");
const CACHE: usize = 128 * 1024;

/// Menor raio do núcleo, em relação à altura, com o texto em cima e embaixo;
/// abaixo disso o texto vai para o lado.
const RAIO_EMPILHADO: i32 = 4;

/// Como o texto se arruma em volta do núcleo.
#[derive(Clone, Copy)]
enum Disposicao {
    /// Hora em cima, legenda embaixo em tantas colunas.
    Empilhada(usize),
    /// Núcleo à esquerda; hora e legenda numa coluna à direita.
    Lado,
}

/// O Repouso já disposto: a árvore de texto, o núcleo no espaço que sobrou e
/// onde cada frase caiu (texto, tamanho em px lógicos, retângulo).
struct Quadro {
    arvore: Tree,
    nucleo: Nucleo,
    #[cfg_attr(not(test), allow(dead_code))]
    textos: Vec<(String, i32, Rect)>,
}

/// A hora do relógio, ou traços sem hora válida.
fn relogio(e: &Estado) -> String {
    e.minuto.map_or_else(
        || String::from("--:--"),
        |m| format!("{:02}:{:02}", m / 60, m % 60),
    )
}

/// O que se mexe no quadro na tela.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Movel {
    /// A atividade e a esfera do núcleo.
    Nucleo(Nucleo),
    /// A esfera solta da Conversa: centro e raio.
    Esfera(Point, i32),
}

impl Movel {
    /// A área que muda de um quadro para o outro: `parada` é sem tarefa, em
    /// que só as linhas da esfera se mexem.
    fn area(self, parada: bool) -> Rect {
        match self {
            Self::Nucleo(n) if parada => n.area_da_esfera(),
            Self::Nucleo(n) => n.miolo(),
            Self::Esfera(c, r) => {
                let (x, y, r) = (c.x >> 8, c.y >> 8, (r >> 8) + 3);
                Rect::new(x - r, y - r, x + r, y + r)
            }
        }
    }
}

/// O que o cockpit precisa para desenhar o Repouso, numa área fixa.
pub struct Tela {
    pub(crate) face: Face<'static>,
    pub(crate) tema: Theme,
    pub(crate) escala: Scale,
    pub(crate) largura: u16,
    pub(crate) altura: u16,
    pub(crate) pixels: Vec<u32>,
    /// A parte fixa do núcleo, e de qual núcleo ela é.
    fundo: Layer,
    fundo_de: Option<Nucleo>,
    /// O que se mexe no último quadro, e o que há debaixo disso.
    pub(crate) movel: Option<Movel>,
    base: Vec<u32>,
    /// A `base` já tem a face da esfera e os arcos: o quadro é sem tarefa.
    base_parada: bool,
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
            fundo: Layer::default(),
            fundo_de: None,
            movel: None,
            base: Vec::new(),
            base_parada: true,
            mapa: Mapa::default(),
        })
    }

    /// Largura, em px lógicos, de `texto` no tamanho `tamanho`.
    fn largura_logica(&self, texto: &str, tamanho: i32) -> i32 {
        let estilo = forge::Style::new(from_px(self.escala.px(tamanho)));
        let fisica = i64::from(self.face.measure(texto, estilo) >> 8) + 1;
        let escala = i64::from(self.escala.percent());
        i32::try_from((fisica * 100 + escala - 1) / escala).unwrap_or(i32::MAX)
    }

    /// A legenda dos anéis, de dentro para fora, e o aviso de isolamento.
    pub(crate) fn legenda(&self, e: &Estado) -> ([(String, Color); 4], Color) {
        let t = self.tema;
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
        let itens = [
            (format!("CPU {}%", e.cpu), t.accent),
            (format!("RAM {}%", e.ram), t.accent_2),
            (String::from(e.rede.texto()), rede),
            (String::from(seguranca.0), seguranca.1),
        ];
        (itens, t.alert)
    }

    /// A largura de cada item da legenda na maior frase que ele pode ter: a
    /// disposição não depende das leituras, e o núcleo não muda de lugar.
    fn larguras_maximas(&self) -> [i32; 4] {
        let maior = |frases: &[&str]| {
            let larguras = frases.iter().map(|s| self.largura_logica(s, 13));
            larguras.max().unwrap_or(0)
        };
        [
            maior(&["CPU 100%"]),
            maior(&["RAM 100%"]),
            maior(&Rede::TODAS.map(Rede::texto)),
            maior(&["Segurança em ordem", "Segurança: atenção"]),
        ]
    }

    /// Largura da coluna de texto ao lado do núcleo.
    fn largura_lateral(&self) -> i32 {
        let legenda = self.larguras_maximas().into_iter().max().unwrap_or(0);
        legenda.max(self.largura_logica("00:00 UTC", 20))
    }

    /// Dispõe o texto como `d` pede.
    fn montar(&self, e: &Estado, d: Disposicao, ativo: Option<&str>) -> Option<Quadro> {
        let t = self.tema;
        let logico = |px: u16| i32::from(px) * 100 / i32::from(self.escala.percent());
        let lado = matches!(d, Disposicao::Lado);
        let (margem, vao) = if lado { (4, 2) } else { (8, 4) };
        let coluna = |align| Style {
            direction: Direction::Column,
            align,
            gap: vao,
            ..Style::default()
        };
        let tela = Style {
            width: Dim::Px(logico(self.largura)),
            height: Dim::Px(logico(self.altura)),
            padding: holo::Edges::all(margem),
            direction: if lado {
                Direction::Row
            } else {
                Direction::Column
            },
            ..coluna(Align::Center)
        };
        let meio = Style {
            grow: 1,
            align_self: Some(Align::Stretch),
            ..Style::default()
        };
        let mut a = Tree::new(tela);
        let raiz = a.root();
        let mut nos = Vec::new();
        let mut texto = |a: &mut Tree, pai: NodeId, text: String, size: i32, color: Color| {
            let kind = Kind::Text {
                text: text.clone(),
                size,
                color,
            };
            let no = a.add(pai, kind, Style::default()).ok()?;
            nos.push((no, text, size));
            Some(())
        };
        let hora = relogio(e);
        let (itens, alerta) = self.legenda(e);
        // A linha do aviso existe sempre, para o núcleo não mudar de lugar.
        let aviso = |falta: &'static str| String::from(if e.dma_isolado { " " } else { falta });
        let esfera;
        match d {
            Disposicao::Empilhada(colunas) => {
                texto(&mut a, raiz, hora, 40, t.text)?;
                // Com redução de movimento, a atividade é dita aqui.
                let utc = ativo.map_or_else(|| String::from("UTC"), |a| format!("UTC · {a}"));
                texto(&mut a, raiz, utc, 12, t.text_dim)?;
                esfera = a.add(raiz, Kind::Box, meio).ok()?;
                for grupo in itens.chunks(colunas) {
                    let linha = Style {
                        justify: Justify::Center,
                        gap: 18,
                        ..Style::default()
                    };
                    let linha = a.add(raiz, Kind::Box, linha).ok()?;
                    for (s, cor) in grupo {
                        texto(&mut a, linha, s.clone(), 13, *cor)?;
                    }
                }
                let s = aviso("Isolamento de DMA ausente");
                texto(&mut a, raiz, s, 13, alerta)?;
            }
            Disposicao::Lado => {
                esfera = a.add(raiz, Kind::Box, meio).ok()?;
                let direita = Style {
                    justify: Justify::Center,
                    width: Dim::Px(self.largura_lateral()),
                    ..coluna(Align::Start)
                };
                let direita = a.add(raiz, Kind::Box, direita).ok()?;
                texto(&mut a, direita, format!("{hora} UTC"), 20, t.text)?;
                for (s, cor) in itens {
                    texto(&mut a, direita, s, 13, cor)?;
                }
                // Em duas linhas, para não apertar o núcleo.
                match ativo.filter(|_| e.dma_isolado) {
                    Some(dito) => texto(&mut a, direita, String::from(dito), 13, t.text_dim)?,
                    None => texto(&mut a, direita, aviso("Isolamento de"), 13, alerta)?,
                }
                texto(&mut a, direita, aviso("DMA ausente"), 13, alerta)?;
            }
        }
        let mut arvore = a.scaled(self.escala);
        holo::layout(
            &mut arvore,
            &self.face,
            i32::from(self.largura),
            i32::from(self.altura),
        );
        let nucleo = Nucleo::na_area(arvore.rect(esfera)?);
        let textos = nos
            .into_iter()
            .map(|(no, s, tam)| Some((s, tam, arvore.rect(no)?)))
            .collect::<Option<_>>()?;
        Some(Quadro {
            arvore,
            nucleo,
            textos,
        })
    }

    /// Escolhe a disposição pela área lógica: a legenda em quantas colunas
    /// couberem e, se o núcleo ficar pequeno, o texto ao lado.
    #[cfg(test)]
    fn dispor(&self, e: &Estado) -> Option<Quadro> {
        self.dispor_com(e, None)
    }

    fn dispor_com(&self, e: &Estado, ativo: Option<&str>) -> Option<Quadro> {
        let cabe = i32::from(self.largura) * 100 / i32::from(self.escala.percent()) - 16;
        let larguras = self.larguras_maximas();
        let colunas = [4, 2, 1].into_iter().find(|&n| {
            larguras.chunks(n).all(|g| {
                g.iter().sum::<i32>() + 18 * (i32::try_from(g.len()).unwrap_or(1) - 1) <= cabe
            })
        });
        let empilhada = self.montar(e, Disposicao::Empilhada(colunas.unwrap_or(1)), ativo)?;
        if empilhada.nucleo.raio_px() >= i32::from(self.altura) / RAIO_EMPILHADO {
            return Some(empilhada);
        }
        self.montar(e, Disposicao::Lado, ativo)
    }

    /// Desenha o Repouso e devolve os pixels `ARGB8888`, linha a linha.
    pub fn desenhar(&mut self, e: &Estado) -> Option<&[u32]> {
        self.movel = None;
        self.repouso(e, Movimento::default())
    }

    pub(crate) fn repouso(&mut self, e: &Estado, m: Movimento) -> Option<&[u32]> {
        let ativo = m.atividade.texto().filter(|_| m.reduzido);
        let Quadro { arvore, nucleo, .. } = self.dispor_com(e, ativo)?;
        self.fundo_e_nucleo(nucleo, e, m);
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        holo::paint(&arvore, &mut Canvas::new(&mut alvo), &mut self.face);
        Some(&self.pixels)
    }

    /// A parte fixa do núcleo, guardada de um quadro para o outro, e as
    /// leituras de agora por cima.
    pub(crate) fn fundo_e_nucleo(&mut self, nucleo: Nucleo, e: &Estado, m: Movimento) {
        let (w, h) = (i32::from(self.largura), i32::from(self.altura));
        let toda = Rect::new(0, 0, w, h);
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: w,
            height: h,
            stride: usize::from(self.largura),
        };
        if self.fundo_de != Some(nucleo) || !self.fundo.restore(&mut alvo, toda) {
            nucleo.fixo(&mut Canvas::new(&mut alvo), &self.tema, self.escala, toda);
            self.fundo.save(&alvo);
            self.fundo_de = Some(nucleo);
        }
        nucleo.vivo(&mut Canvas::new(&mut alvo), &self.tema, e);
        self.desenhar_movel(Movel::Nucleo(nucleo), m);
    }

    /// Desenha `movel`, guardando o que os quadros de animação não refazem.
    pub(crate) fn desenhar_movel(&mut self, movel: Movel, m: Movimento) {
        self.movel = Some(movel);
        self.base_parada = m.atividade == Atividade::Nenhuma;
        if self.base_parada {
            self.na_tela(|c, t| match movel {
                Movel::Nucleo(n) => n.arcos_e_face(c, t, m),
                Movel::Esfera(centro, r) => face(c, t, centro, r, m),
            });
        }
        let area = self.area_do_movel(movel);
        let w = usize::from(self.largura);
        self.base.clear();
        self.base.reserve_exact(area_px(area));
        for y in area.y0..area.y1 {
            let inicio =
                usize::try_from(y).unwrap_or(0) * w + usize::try_from(area.x0).unwrap_or(0);
            let linha = usize::try_from(area.x1 - area.x0).unwrap_or(0);
            self.base
                .extend_from_slice(&self.pixels[inicio..inicio + linha]);
        }
        self.mapa.movel = Some(area);
        self.pintar_movel(m);
    }

    fn area_do_movel(&self, movel: Movel) -> Rect {
        let tela = Rect::new(0, 0, i32::from(self.largura), i32::from(self.altura));
        movel.area(self.base_parada).intersect(tela)
    }

    fn na_tela(&mut self, desenho: impl FnOnce(&mut Canvas<'_, '_>, &Theme)) {
        let mut alvo = Target {
            pixels: &mut self.pixels,
            width: i32::from(self.largura),
            height: i32::from(self.altura),
            stride: usize::from(self.largura),
        };
        desenho(&mut Canvas::new(&mut alvo), &self.tema);
    }

    /// O que vai sobre a `base`.
    fn pintar_movel(&mut self, m: Movimento) {
        let Some(movel) = self.movel else { return };
        let parada = self.base_parada;
        self.na_tela(|c, t| match movel {
            Movel::Nucleo(n) => {
                if !parada {
                    n.arcos_e_face(c, t, m);
                }
                n.linhas(c, t, m);
            }
            Movel::Esfera(centro, r) => {
                if !parada {
                    face(c, t, centro, r, m);
                }
                linhas(c, t, centro, r, m);
            }
        });
    }

    /// Desenha e guarda a parte fixa do núcleo do Repouso antes de ele ir à
    /// tela. Quem chama desenha o quadro de verdade depois.
    pub fn preparar(&mut self, c: &Cockpit, e: &Estado) -> Option<()> {
        let mut repouso = c.clone();
        repouso.modo = Modo::Repouso;
        self.desenhar_modo(&repouso, e)?;
        Some(())
    }

    /// A largura da área, em px.
    #[must_use]
    pub fn largura_px(&self) -> u16 {
        self.largura
    }

    /// Se o último quadro tem algo que se mexe.
    #[must_use]
    pub fn tem_movel(&self) -> bool {
        self.movel.is_some()
    }

    /// O quadro de animação: refaz só a área que se mexe no último quadro e a
    /// devolve com os pixels da tela inteira. `None` sem o que mexer, ou se a
    /// IA começou ou parou uma tarefa: aí o quadro inteiro vem antes.
    pub fn animar(&mut self, m: Movimento) -> Option<(Rect, &[u32])> {
        if self.base_parada != (m.atividade == Atividade::Nenhuma) {
            return None;
        }
        let area = self.area_do_movel(self.movel?);
        let w = usize::from(self.largura);
        let linha = usize::try_from(area.x1 - area.x0).ok()?;
        let x0 = usize::try_from(area.x0).ok()?;
        for (y, origem) in (area.y0..area.y1).zip(self.base.chunks_exact(linha)) {
            let inicio = usize::try_from(y).ok()? * w + x0;
            self.pixels[inicio..inicio + linha].copy_from_slice(origem);
        }
        self.pintar_movel(m);
        Some((area, &self.pixels))
    }
}

/// Pixels de `r`.
fn area_px(r: Rect) -> usize {
    usize::try_from((r.x1 - r.x0).max(0) * (r.y1 - r.y0).max(0)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Estado = Estado {
        cpus: 1,
        cpu: 10,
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
            Estado { cpu: 90, ..BASE },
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

    /// O pior caso de texto: tudo com as frases mais longas.
    const LONGO: Estado = Estado {
        cpus: 64,
        cpu: 100,
        ram: 100,
        rede: Rede::EmClaro,
        dma_isolado: false,
        minuto: Some(23 * 60 + 59),
    };

    #[test]
    fn legivel_nas_escalas_de_100_a_300() {
        for escala in (100..=300).step_by(25) {
            let t = Tela::new(640, 452, Scale::new(escala)).unwrap();
            let q = t.dispor(&LONGO).unwrap();
            let r = q.nucleo.raio_px();
            assert!(r >= 72, "{escala}: núcleo de {r} px");
            for (i, (texto, tam, a)) in q.textos.iter().enumerate() {
                let estilo = forge::Style::new(from_px(t.escala.px(*tam)));
                let largura = t.face.measure(texto, estilo) >> 8;
                assert!(a.x1 - a.x0 >= largura, "{escala}: {texto} cortado em {a:?}");
                assert!(
                    a.x0 >= 0 && a.y0 >= 0 && a.x1 <= 640 && a.y1 <= 452,
                    "{escala}: {texto} fora em {a:?}"
                );
                assert!(
                    q.nucleo.area().intersect(*a).is_empty(),
                    "{escala}: {texto}"
                );
                for (outro, _, b) in &q.textos[i + 1..] {
                    assert!(a.intersect(*b).is_empty(), "{escala}: {texto} e {outro}");
                }
            }
        }
    }

    #[test]
    fn o_estado_nao_move_o_nucleo() {
        let curto = Estado {
            cpu: 0,
            ram: 0,
            ..BASE
        };
        for escala in (100..=300).step_by(5) {
            let t = Tela::new(640, 452, Scale::new(escala)).unwrap();
            let nucleo = |e| t.dispor(e).unwrap().nucleo;
            assert_eq!(nucleo(&curto), nucleo(&LONGO), "{escala}");
        }
    }

    #[test]
    fn quadro_com_parte_guardada_e_igual_ao_novo() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        t.desenhar(&BASE).unwrap();
        for e in [
            LONGO,
            Estado {
                minuto: None,
                ..BASE
            },
            BASE,
        ] {
            let guardado = t.desenhar(&e).unwrap().to_vec();
            assert_eq!(guardado, quadro(&e), "{e:?}");
        }
    }

    #[test]
    fn alto_contraste_sem_gradiente() {
        let mut t = Tela::new(640, 452, Scale::default()).unwrap();
        t.tema = Theme::parse(include_str!("../../../data/themes/contraste.tema")).unwrap();
        let fundo = t.tema.background.premul();
        let q = t.desenhar(&BASE).unwrap();
        // Cantos e a borda do meio, onde o tema padrão tem gradiente e halo.
        for (x, y) in [
            (0, 0),
            (639, 0),
            (0, 451),
            (639, 451),
            (100, 226),
            (540, 226),
        ] {
            assert_eq!(q[y * 640 + x], fundo, "({x}, {y})");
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
}
