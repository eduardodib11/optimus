//! O núcleo do Repouso (ADR 0091, itens 2 e 10): a esfera de meridianos, a
//! moldura de cobre e aço e, entre as duas, os anéis. Cada anel mostra um
//! dado; só a moldura é enfeite. As medidas são as da maquete, em que o raio
//! de fora vale 400. O movimento ([`crate::movimento`]) é só da atividade e da
//! esfera, desenhadas por [`Nucleo::movel`].

// Coordenadas: `c`, `r`, `t`, `x`, `y`, `w`.
#![allow(clippy::many_single_char_names)]

use alloc::vec;

use forge::{Canvas, Color, FillRule, Paint, Path, Point, Rect, Stop, TURN, from_px, sin_cos};
use holo::{Scale, Theme};

use crate::estado::{Estado, Rede};
use crate::movimento::Movimento;

/// Preto e branco, para sombrear e clarear as cores do tema.
const PRETO: Color = Color::rgb(0, 0, 0);
const BRANCO: Color = Color::rgb(255, 255, 255);
/// Partes de cada anel de estado e marcas da régua.
const PARTES: u32 = 60;
/// Menor raio, em px, em que o núcleo ainda é desenhado.
const MINIMO: i32 = 16;

/// `a` misturada com `b`: `q` de 0 (só `a`) a 255 (só `b`).
pub(crate) fn mistura(a: Color, b: Color, q: u8) -> Color {
    let q = u32::from(q);
    let canal = |x: u8, y: u8| {
        u8::try_from((u32::from(x) * (255 - q) + u32::from(y) * q) / 255).unwrap_or(u8::MAX)
    };
    Color::rgb(canal(a.r, b.r), canal(a.g, b.g), canal(a.b, b.b))
}

pub(crate) fn com_alfa(c: Color, a: u8) -> Color {
    Color::rgba(c.r, c.g, c.b, a)
}

/// `c` com alfa `a`; opaca no tema chapado, que não tem translucidez.
fn translucida(t: &Theme, c: Color, a: u8) -> Color {
    com_alfa(c, if t.is_flat() { 255 } else { a })
}

/// Uma parada de gradiente, com a posição em %.
pub(crate) fn parada(por_cento: u32, color: Color) -> Stop {
    Stop {
        pos: por_cento * 65536 / 100,
        color,
    }
}

/// O ângulo de `graus` (de 0 a 360), nas unidades do `forge`.
fn graus(g: u32) -> u32 {
    g * TURN / 360
}

/// Quantas das [`PARTES`] de cada anel acendem, e a cor, de fora para dentro:
/// segurança, rede, memória e processador. A quantidade se lê sem depender da
/// cor.
pub(crate) fn aneis(t: &Theme, e: &Estado) -> [(u32, Color); 4] {
    let seguranca = if e.dma_isolado {
        (PARTES, t.ok)
    } else {
        (PARTES / 2, t.alert)
    };
    let rede = match e.rede {
        Rede::Segura => (PARTES, t.ok),
        Rede::Desconectada => (0, t.text_dim),
        Rede::SemDns | Rede::EmClaro => (PARTES / 2, t.alert),
    };
    let partes = |por_cento: u8| (u32::from(por_cento.min(100)) * PARTES + 50) / 100;
    [
        seguranca,
        rede,
        (partes(e.ram), t.accent_2),
        (partes(e.cpu), t.accent),
    ]
}

/// Onde o núcleo fica, em px da superfície.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Nucleo {
    x: i32,
    y: i32,
    raio: i32,
}

impl Nucleo {
    /// O maior núcleo que cabe em `area`, com folga para os degraus.
    pub(crate) fn na_area(area: Rect) -> Self {
        let lado = (area.x1 - area.x0).min(area.y1 - area.y0).max(0);
        Self {
            x: i32::midpoint(area.x0, area.x1),
            y: i32::midpoint(area.y0, area.y1),
            raio: lado * 100 / 208,
        }
    }

    /// Raio de fora, em px.
    pub(crate) fn raio_px(self) -> i32 {
        self.raio
    }

    /// O quadrado que a moldura ocupa.
    #[cfg(test)]
    pub(crate) fn area(self) -> Rect {
        let Self { x, y, raio } = self;
        Rect::new(x - raio, y - raio, x + raio, y + raio)
    }

    fn centro(self) -> Point {
        Point::new(from_px(self.x), from_px(self.y))
    }

    /// `v` unidades da maquete, em [`forge::Fx`].
    fn u(self, v: i32) -> i32 {
        from_px(self.raio) * v / 400
    }

    fn disco(self, v: i32) -> Path {
        let (c, r) = (self.centro(), self.u(v));
        Path::ellipse(c.x - r, c.y - r, 2 * r, 2 * r)
    }

    /// Setores iguais do anel entre `dentro` e `fora`, um por `(início, arco)`.
    fn setores(
        self,
        dentro: i32,
        fora: i32,
        trechos: impl IntoIterator<Item = (u32, u32)>,
    ) -> Path {
        let mut p = Path::new();
        for (inicio, arco) in trechos {
            p.ring_sector(self.centro(), self.u(dentro), self.u(fora), inicio, arco);
        }
        p
    }

    /// Um gradiente em diagonal, de cima à esquerda para baixo à direita.
    fn diagonal(self, v: i32, stops: vec::Vec<Stop>) -> Paint {
        let (c, d) = (self.centro(), self.u(v));
        Paint::Linear {
            from: Point::new(c.x - d, c.y - d),
            to: Point::new(c.x + d, c.y + d),
            stops,
        }
    }

    /// O que não muda de um quadro para o outro: fundo, halo, degraus, disco,
    /// moldura, trilhas e a régua apagada.
    pub(crate) fn fixo(self, c: &mut Canvas<'_, '_>, t: &Theme, escala: Scale, tela: Rect) {
        let chapado = t.is_flat();
        c.clear(t.background);
        if self.raio < MINIMO {
            return;
        }
        let nz = FillRule::NonZero;
        if !chapado {
            let claro = u32::from(t.background.r) + u32::from(t.background.g) > 256;
            let fora = mistura(t.background, PRETO, if claro { 16 } else { 110 });
            let fundo = Paint::Radial {
                center: self.centro(),
                radius: from_px(tela.x1 - tela.x0) * 62 / 100,
                stops: vec![
                    parada(0, mistura(t.background, t.accent, 24)),
                    parada(55, t.background),
                    parada(100, fora),
                ],
            };
            c.fill_rect(tela, &fundo);
            let halo = Paint::Radial {
                center: self.centro(),
                radius: self.u(520),
                stops: vec![
                    parada(0, com_alfa(t.accent, 46)),
                    parada(55, com_alfa(t.accent, 26)),
                    parada(100, com_alfa(t.accent, 0)),
                ],
            };
            c.fill_path(&self.disco(520), nz, &halo);
        }
        // Três degraus sólidos dão a profundidade, do mais fundo ao de cima.
        if t.depth > 0 {
            let teto = (self.raio / 50).max(1);
            for (k, sombra) in [(3, 150), (2, 100), (1, 50)] {
                let d = from_px(escala.px(t.depth * k).min(teto * k));
                let (centro, r) = (self.centro(), self.u(400));
                let degrau = Path::ellipse(centro.x - r, centro.y - r + d, 2 * r, 2 * r);
                let cor = mistura(t.background, PRETO, sombra);
                c.fill_path(&degrau, nz, &Paint::Solid(cor));
            }
        }
        c.fill_path(
            &self.disco(400),
            nz,
            &Paint::Solid(mistura(t.background, t.surface, 96)),
        );
        let (cobre, aco) = if chapado {
            (Paint::Solid(t.copper), Paint::Solid(t.steel))
        } else {
            (
                self.diagonal(
                    300,
                    vec![
                        parada(0, t.copper_light),
                        parada(35, t.copper_dark),
                        parada(65, t.copper),
                        parada(100, t.copper_dark),
                    ],
                ),
                self.diagonal(
                    260,
                    vec![
                        parada(0, t.steel_light),
                        parada(50, t.steel_dark),
                        parada(100, t.steel),
                    ],
                ),
            )
        };
        // Moldura de cobre em quatro segmentos, e o aro de aço.
        let quartos = (0..4).map(|i| (graus(8 + 90 * i), graus(74)));
        c.fill_path(&self.setores(374, 396, quartos.clone()), nz, &cobre);
        if !chapado {
            let luz = Paint::Solid(com_alfa(BRANCO, 110));
            c.fill_path(&self.setores(394, 396, quartos), nz, &luz);
        }
        c.fill_path(&self.setores(362, 368, [(0, TURN)]), nz, &aco);
        let trilhas = (0..4).map(|i| 344 - 20 * i);
        for r in trilhas {
            let trilha = self.setores(r - 6, r + 6, [(0, TURN)]);
            c.fill_path(&trilha, nz, &Paint::Solid(t.surface));
        }
        let aro = self.setores(266, 268, [(0, TURN)]);
        c.fill_path(&aro, nz, &Paint::Solid(translucida(t, t.steel, 150)));
        // Sem translucidez, a marca apagada se confundiria com a acesa.
        if !chapado {
            self.regua(c, 0..PARTES, com_alfa(t.steel, 90));
        }
    }

    /// As marcas `quais` da régua de 60; as de 5 em 5 são maiores.
    fn regua(self, c: &mut Canvas<'_, '_>, quais: core::ops::Range<u32>, cor: Color) {
        let mut p = Path::new();
        for i in quais {
            // Meia largura de 0,8° nas grandes e 0,45° nas outras.
            let (comprimento, meia) = if i % 5 == 0 { (14, 146) } else { (8, 82) };
            let inicio = (i * TURN / PARTES + TURN - meia) % TURN;
            let centro = self.centro();
            p.ring_sector(
                centro,
                self.u(260 - comprimento),
                self.u(260),
                inicio,
                2 * meia,
            );
        }
        c.fill_path(&p, FillRule::NonZero, &Paint::Solid(cor));
    }

    /// O quadrado em que a atividade e a esfera se mexem, em px.
    pub(crate) fn miolo(self) -> Rect {
        let r = self.raio * 236 / 400 + 2;
        Rect::new(self.x - r, self.y - r, self.x + r, self.y + r)
    }

    /// O que vem das leituras: os anéis de estado e os minutos da hora na
    /// régua.
    pub(crate) fn vivo(self, c: &mut Canvas<'_, '_>, t: &Theme, e: &Estado) {
        if self.raio < MINIMO {
            return;
        }
        for ((acesas, cor), i) in aneis(t, e).into_iter().zip(0..) {
            let r = 344 - 20 * i;
            // Segmentos de 6 graus, com uma fresta de cada lado.
            let trechos = (0..acesas).map(|k| (k * TURN / PARTES + graus(1) / 2, graus(5)));
            let anel = self.setores(r - 6, r + 6, trechos);
            c.fill_path(&anel, FillRule::NonZero, &Paint::Solid(cor));
        }
        if let Some(m) = e.minuto {
            self.regua(c, 0..u32::from(m % 60) + 1, t.copper_light);
        }
    }

    /// O quadrado que a esfera ocupa: sem tarefa, só ela se mexe.
    pub(crate) fn area_da_esfera(self) -> Rect {
        let r = self.raio * 180 / 400 + 3;
        Rect::new(self.x - r, self.y - r, self.x + r, self.y + r)
    }

    /// O anel de atividade da IA e a esfera, no instante de `m`.
    #[cfg(test)]
    pub(crate) fn movel(self, c: &mut Canvas<'_, '_>, t: &Theme, m: Movimento) {
        self.arcos_e_face(c, t, m);
        self.linhas(c, t, m);
    }

    /// O anel de atividade e a face da esfera: sem tarefa não mudam, e o
    /// quadro de animação não os refaz.
    pub(crate) fn arcos_e_face(self, c: &mut Canvas<'_, '_>, t: &Theme, m: Movimento) {
        if self.raio < MINIMO {
            return;
        }
        let arcos = (0..3).map(|i| ((graus(120 * i) + m.arcos()) % TURN, graus(40)));
        let atividade = self.setores(224, 233, arcos);
        c.fill_path(
            &atividade,
            FillRule::NonZero,
            &Paint::Solid(com_alfa(t.accent, 170)),
        );
        face(c, t, self.centro(), self.u(178), m);
    }

    /// Os meridianos, os paralelos e a borda da esfera.
    pub(crate) fn linhas(self, c: &mut Canvas<'_, '_>, t: &Theme, m: Movimento) {
        if self.raio >= MINIMO {
            linhas(c, t, self.centro(), self.u(178), m);
        }
    }
}

/// A esfera de raio `r`, a representação da IA: meridianos e paralelos dão o
/// volume em 2D. Os meridianos giram e ela pulsa conforme `m`.
pub(crate) fn esfera(c: &mut Canvas<'_, '_>, t: &Theme, centro: Point, r: i32, m: Movimento) {
    face(c, t, centro, r, m);
    linhas(c, t, centro, r, m);
}

/// O raio da esfera no instante de `m`: o pulso o encolhe até 1/24.
fn pulsado(r: i32, m: Movimento) -> i32 {
    r - r * m.pulso() / (24 * 256)
}

/// A face da esfera, sem as linhas.
pub(crate) fn face(c: &mut Canvas<'_, '_>, t: &Theme, centro: Point, r: i32, m: Movimento) {
    let r = pulsado(r, m);
    let (x, y) = (centro.x, centro.y);
    let tinta = if t.is_flat() {
        Paint::Solid(t.surface)
    } else {
        Paint::Radial {
            center: Point::new(x - r * 8 / 25, y - r * 9 / 25),
            radius: r + r * 9 / 20,
            stops: vec![
                parada(0, mistura(t.accent, BRANCO, 180)),
                parada(22, t.accent),
                parada(60, mistura(t.accent, PRETO, 130)),
                parada(100, mistura(t.accent, PRETO, 215)),
            ],
        }
    };
    let disco = Path::ellipse(x - r, y - r, 2 * r, 2 * r);
    c.fill_path(&disco, FillRule::NonZero, &tinta);
}

/// Os meridianos, os paralelos e a borda da esfera.
pub(crate) fn linhas(c: &mut Canvas<'_, '_>, t: &Theme, centro: Point, r: i32, m: Movimento) {
    let r = pulsado(r, m);
    let (x, y) = (centro.x, centro.y);
    let chapado = t.is_flat();
    let linha = if chapado {
        t.accent
    } else {
        mistura(t.accent, BRANCO, 150)
    };
    let traco = (r / 130).max(200);
    // Seis meridianos, de 30 em 30 graus: elipses cada vez mais estreitas.
    for i in 0..6 {
        let (_, cos) = sin_cos((graus(10 + 30 * i) + m.meridianos()) % TURN);
        let w = i32::try_from((i64::from(r) * cos.abs()) >> 30).unwrap_or(0);
        if w > from_px(2) {
            let meridiano = Path::ellipse(x - w, y - r, 2 * w, 2 * r);
            let alfa = if cos > 0 { 120 } else { 55 };
            c.stroke_path(
                &meridiano,
                traco,
                &Paint::Solid(translucida(t, linha, alfa)),
            );
        }
    }
    // Paralelos em 0, 0,3 e 0,6 do raio, com a meia corda de cada um (em %).
    let mut paralelos = Path::new();
    for (altura, meia) in [(-60, 80), (-30, 95), (0, 100), (30, 95), (60, 80)] {
        let (w, dy) = (r * meia / 100, r * altura / 100);
        paralelos.move_to(x - w, y + dy);
        paralelos.line_to(x + w, y + dy);
    }
    c.stroke_path(
        &paralelos,
        traco * 4 / 5,
        &Paint::Solid(com_alfa(linha, 70)),
    );
    let mut borda = Path::new();
    borda.ring_sector(centro, r - r / 60, r + r / 180, 0, TURN);
    let cor = if chapado { t.accent } else { linha };
    c.fill_path(&borda, FillRule::NonZero, &Paint::Solid(cor));
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use forge::Target;

    const E: Estado = Estado {
        cpus: 1,
        cpu: 10,
        ram: 25,
        rede: Rede::Segura,
        dma_isolado: true,
        minuto: Some(754),
    };

    fn tema() -> Theme {
        Theme::parse(include_str!("../../../data/themes/optimus.tema")).unwrap()
    }

    /// Só o núcleo, sem o texto.
    fn nucleo(e: &Estado) -> Vec<u32> {
        let mut pixels = vec![0; 320 * 320];
        let mut alvo = Target {
            pixels: &mut pixels,
            width: 320,
            height: 320,
            stride: 320,
        };
        let mut c = Canvas::new(&mut alvo);
        let tela = Rect::new(0, 0, 320, 320);
        let n = Nucleo::na_area(tela);
        n.fixo(&mut c, &tema(), Scale::default(), tela);
        n.vivo(&mut c, &tema(), e);
        n.movel(&mut c, &tema(), Movimento::default());
        pixels
    }

    #[test]
    fn cada_leitura_muda_o_nucleo() {
        let base = nucleo(&E);
        for outro in [
            Estado { cpu: 90, ..E },
            Estado { ram: 90, ..E },
            Estado {
                rede: Rede::SemDns,
                ..E
            },
            Estado {
                rede: Rede::Desconectada,
                ..E
            },
            Estado {
                dma_isolado: false,
                ..E
            },
            Estado {
                minuto: Some(755),
                ..E
            },
            Estado { minuto: None, ..E },
        ] {
            assert_ne!(base, nucleo(&outro), "{outro:?}");
        }
    }

    #[test]
    fn quantidade_de_cada_anel() {
        let partes = |e: Estado| aneis(&tema(), &e).map(|a| a.0);
        assert_eq!(partes(E), [60, 60, 15, 6]);
        let ruim = Estado {
            cpus: 200,
            cpu: 100,
            ram: 100,
            rede: Rede::EmClaro,
            dma_isolado: false,
            minuto: None,
        };
        assert_eq!(partes(ruim), [30, 30, 60, 60]);
    }
}
