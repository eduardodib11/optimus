//! O cartão de uma HUD Spec (T-875; ADR 0091, itens 6 a 8): três degraus
//! sólidos, face translúcida e a barra de título, com um fio de luz no topo,
//! o título da spec e, onde ela não alcança, quem fez o painel.

// Coordenadas: `c`, `e`, `r`, `t`, `x`, `y`, `w`.
#![allow(clippy::many_single_char_names)]

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use forge::{Canvas, Color, Command, Face, FillRule, Fx, Paint, Path, Point, Rect, from_px};
use holo::{Scale, Theme};

use crate::nucleo::{com_alfa, mistura, parada};

/// Altura da barra de título, em px lógicos.
pub(crate) const BARRA: i32 = 28;
/// Respiro nas pontas da barra e entre o título e a marca, em px lógicos.
const RESPIRO: i32 = 10;
const TITULO: i32 = 14;
const MARCA: i32 = 11;
/// Quanto o cartão sob o ponteiro avança, em px lógicos.
pub(crate) const AVANCO: i32 = 2;
/// Quanto de cobre a barra leva sobre a face, da esquerda para a direita, de 0
/// a 255: acima disso o texto perde o contraste mínimo.
pub(crate) const COBRE: [u8; 2] = [48, 12];

/// Quem fez o painel. Vem de por onde a spec entrou no `cockpit`, nunca do
/// conteúdo dela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Autor {
    /// De fábrica: a spec vem na imagem.
    Sistema,
    /// Entregue por `Hud@1`.
    Ia,
}

impl Autor {
    /// O que se escreve na barra de título.
    #[must_use]
    pub const fn marca(self) -> &'static str {
        match self {
            Self::Sistema => "Sistema",
            Self::Ia => "Feito pela IA",
        }
    }
}

/// O que vai na barra de título.
pub(crate) struct Cabecalho<'a> {
    pub titulo: &'a str,
    pub autor: Autor,
    /// O botão de fixar ou soltar e se o foco está nele (T-877).
    pub botao: Option<(&'static str, bool)>,
}

/// Fundo claro pede sombra fraca e o cobre escuro no texto.
fn claro(t: &Theme) -> bool {
    u32::from(t.background.r) + u32::from(t.background.g) > 256
}

/// A cor do título: o cobre que se lê sobre a barra deste tema.
pub(crate) fn cor_do_titulo(t: &Theme) -> Color {
    if claro(t) { t.copper } else { t.copper_light }
}

/// A face do cartão: o painel com a opacidade do vidro.
pub(crate) fn face(t: &Theme) -> Color {
    let vidro = u8::try_from(t.glass.clamp(0, 100) * 255 / 100).unwrap_or(u8::MAX);
    com_alfa(t.surface, vidro)
}

/// Quanto os degraus ocupam à direita e embaixo do cartão, em px lógicos.
pub(crate) const fn folga(t: &Theme) -> i32 {
    3 * t.depth
}

/// Quanto o cartão sob o ponteiro se desloca para cima e para a esquerda, em
/// px. Sem profundidade no tema, ele não se mexe.
pub(crate) fn avanco(t: &Theme, e: Scale) -> i32 {
    if t.depth > 0 { e.px(AVANCO) } else { 0 }
}

/// O caminho de `r` com cantos de `raio` px, encolhido de `meia` ([`Fx`]).
fn arredondado(r: Rect, meia: Fx, raio: i32) -> Path {
    Path::rounded_rect(
        from_px(r.x0) + meia,
        from_px(r.y0) + meia,
        from_px(r.x1 - r.x0) - 2 * meia,
        from_px(r.y1 - r.y0) - 2 * meia,
        from_px(raio),
    )
}

/// Os quadrados dos quatro cantos de `r`, com `lado` px.
fn cantos(r: Rect, lado: i32) -> [Rect; 4] {
    let (x, y) = (r.x1 - lado, r.y1 - lado);
    [
        Rect::new(r.x0, r.y0, r.x0 + lado, r.y0 + lado),
        Rect::new(x, r.y0, r.x1, r.y0 + lado),
        Rect::new(r.x0, y, r.x0 + lado, r.y1),
        Rect::new(x, y, r.x1, r.y1),
    ]
}

/// As linhas de um canto em que o que está atrás do cartão aparece: de cada
/// uma, só o trecho de fora do arco, para o degrau não tingir a face.
fn frestas(r: Rect, raio: i32, direita: bool, embaixo: bool) -> impl Iterator<Item = Rect> {
    (0..raio).map(move |j| {
        // Em meios pixels, da linha ao centro do arco.
        let d = i64::from(2 * (raio - j) - 1);
        let meia = forge::isqrt(u64::try_from(i64::from(4 * raio * raio) - d * d).unwrap_or(0));
        let fora = raio - i32::try_from(meia / 2).unwrap_or(raio);
        let y = if embaixo { r.y1 - 1 - j } else { r.y0 + j };
        let (x0, x1) = if direita {
            (r.x1 - fora, r.x1)
        } else {
            (r.x0, r.x0 + fora)
        };
        Rect::new(x0, y, x1, y + 1)
    })
}

/// Preenche `r` com cantos redondos. Só os cantos passam pelo rasterizador: a
/// cobertura do cartão inteiro, de uma vez, não cabe na cota do `cockpit`.
fn preencher(c: &mut Canvas<'_, '_>, r: Rect, raio: i32, tinta: &Paint) {
    let raio = raio.min((r.x1 - r.x0) / 2).min((r.y1 - r.y0) / 2).max(0);
    let (x0, x1) = (r.x0 + raio, r.x1 - raio);
    let (y0, y1) = (r.y0 + raio, r.y1 - raio);
    c.fill_rect(Rect::new(x0, r.y0, x1, y0), tinta);
    c.fill_rect(Rect::new(r.x0, y0, r.x1, y1), tinta);
    c.fill_rect(Rect::new(x0, y1, x1, r.y1), tinta);
    if raio == 0 {
        return;
    }
    let caminho = arredondado(r, 0, raio);
    for canto in cantos(r, raio) {
        c.run(&[Command::PushClip(canto)]);
        c.fill_path(&caminho, FillRule::NonZero, tinta);
        c.run(&[Command::PopClip]);
    }
}

/// A borda de `r`, por dentro dele.
fn borda(c: &mut Canvas<'_, '_>, t: &Theme, e: Scale, r: Rect) {
    let largura = e.px(t.border_width);
    if largura <= 0 {
        return;
    }
    let raio = e.px(t.radius);
    let lado = raio.max(largura);
    let tinta = Paint::Solid(t.border);
    let (x0, x1) = (r.x0 + lado, r.x1 - lado);
    let (y0, y1) = (r.y0 + lado, r.y1 - lado);
    for reta in [
        Rect::new(x0, r.y0, x1, r.y0 + largura),
        Rect::new(x0, r.y1 - largura, x1, r.y1),
        Rect::new(r.x0, y0, r.x0 + largura, y1),
        Rect::new(r.x1 - largura, y0, r.x1, y1),
    ] {
        c.fill_rect(reta, &tinta);
    }
    let caminho = arredondado(r, from_px(largura) / 2, raio);
    for canto in cantos(r, lado) {
        c.run(&[Command::PushClip(canto)]);
        c.stroke_path(&caminho, from_px(largura), &tinta);
        c.run(&[Command::PopClip]);
    }
}

/// Os degraus, a face e a borda do cartão em `r`, já avançado de `avanco` px:
/// os degraus ficam onde estavam.
pub(crate) fn corpo(c: &mut Canvas<'_, '_>, t: &Theme, e: Scale, r: Rect, avanco: i32) {
    let raio = e.px(t.radius);
    if t.depth > 0 {
        let sombra = if claro(t) { 48 } else { 128 };
        let degraus = [
            (3, mistura(t.background, Color::rgb(0, 0, 0), sombra)),
            (2, mistura(t.background, t.accent, 20)),
            (1, mistura(t.background, t.accent, 40)),
        ];
        // Só o que aparece: à direita, embaixo e nas frestas dos três cantos
        // redondos. O resto ficaria sob a face, repintando a tela à toa.
        for (k, cor) in degraus {
            let d = e.px(t.depth * k) + avanco;
            let degrau = Rect::new(r.x0 + d, r.y0 + d, r.x1 + d, r.y1 + d);
            let direita = Rect::new(r.x1, r.y0, degrau.x1, degrau.y1);
            let embaixo = Rect::new(r.x0, r.y1, r.x1, degrau.y1);
            let cantos = frestas(r, raio, true, false)
                .chain(frestas(r, raio, false, true))
                .chain(frestas(r, raio, true, true));
            for aparece in [direita, embaixo].into_iter().chain(cantos) {
                c.run(&[Command::PushClip(aparece)]);
                preencher(c, degrau, raio, &Paint::Solid(cor));
                c.run(&[Command::PopClip]);
            }
        }
    }
    preencher(c, r, raio, &Paint::Solid(face(t)));
    borda(c, t, e, r);
}

/// O que vai escrito na barra de título, e onde.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Rotulos {
    /// O título da spec, cortado para não chegar à marca.
    pub titulo: String,
    pub titulo_x: i32,
    pub marca: &'static str,
    pub marca_x: i32,
    /// O botão de fixar ou soltar, antes da marca (T-877).
    pub botao: Option<(&'static str, Rect)>,
}

/// Largura, em px, de `texto` no tamanho `tamanho` (px).
pub(crate) fn largura(fonte: &Face<'_>, texto: &str, tamanho: i32) -> i32 {
    let estilo = forge::Style::new(from_px(tamanho));
    (fonte.measure(texto, estilo) >> 8) + 1
}

/// `texto`, ou o começo dele com "…", em no máximo `cabe` px.
pub(crate) fn cortar(fonte: &Face<'_>, texto: &str, tamanho: i32, cabe: i32) -> String {
    let mut s = String::from(texto);
    if largura(fonte, &s, tamanho) <= cabe {
        return s;
    }
    while s.pop().is_some() {
        s.push('…');
        if largura(fonte, &s, tamanho) <= cabe {
            return s;
        }
        s.pop();
    }
    s
}

/// Um botão de `tinta` com cantos redondos; com o `foco`, o contorno de
/// destaque.
pub(crate) fn botao(c: &mut Canvas<'_, '_>, t: &Theme, e: Scale, r: Rect, foco: bool) {
    preencher(c, r, e.px(t.radius).min(e.px(6)), &Paint::Solid(face(t)));
    borda(c, t, e, r);
    if foco {
        let (l, tinta) = (e.px(2).max(2), Paint::Solid(t.accent));
        c.fill_rect(Rect::new(r.x0, r.y0, r.x1, r.y0 + l), &tinta);
        c.fill_rect(Rect::new(r.x0, r.y1 - l, r.x1, r.y1), &tinta);
        c.fill_rect(Rect::new(r.x0, r.y0, r.x0 + l, r.y1), &tinta);
        c.fill_rect(Rect::new(r.x1 - l, r.y0, r.x1, r.y1), &tinta);
    }
}

/// Escreve `texto`, com o começo em `x`, no meio da altura de `r`.
pub(crate) fn escrever(
    c: &mut Canvas<'_, '_>,
    fonte: &mut Face<'_>,
    r: Rect,
    x: i32,
    texto: &str,
    tamanho: i32,
    cor: Color,
) {
    let estilo = forge::Style::new(from_px(tamanho));
    let m = fonte.metrics(estilo);
    let base = from_px(r.y0) + (from_px(r.y1 - r.y0) + m.ascent - m.descent) / 2;
    fonte.draw(c, from_px(x), base, texto, estilo, &Paint::Solid(cor));
}

/// Arruma o título, o botão e a marca na barra `r`. A marca tem o lugar dela
/// primeiro, depois o botão; o título fica com o que sobra.
pub(crate) fn rotulos(
    fonte: &Face<'_>,
    e: Scale,
    r: Rect,
    titulo: &str,
    autor: Autor,
    botao: Option<&'static str>,
) -> Rotulos {
    let marca = autor.marca();
    let titulo_x = r.x0 + e.px(RESPIRO);
    let marca_x = r.x1 - e.px(RESPIRO) - largura(fonte, marca, e.px(MARCA));
    let botao = botao.map(|b| {
        let w = largura(fonte, b, e.px(MARCA)) + 2 * e.px(6);
        let x1 = marca_x - e.px(RESPIRO);
        (b, Rect::new(x1 - w, r.y0 + e.px(4), x1, r.y1 - e.px(4)))
    });
    let ate = botao.map_or(marca_x, |(_, b)| b.x0);
    let cabe = ate - e.px(RESPIRO) - titulo_x;
    // Sem sequências de espaços, o título não empurra uma palavra para junto
    // da marca.
    let palavras: Vec<&str> = titulo.split_whitespace().collect();
    Rotulos {
        titulo: cortar(fonte, &palavras.join(" "), e.px(TITULO), cabe),
        titulo_x,
        marca,
        marca_x,
        botao,
    }
}

/// A barra de título em `r`. É opaca: fica parada no topo e cobre o que rola
/// por baixo dela.
pub(crate) fn barra(
    c: &mut Canvas<'_, '_>,
    fonte: &mut Face<'_>,
    t: &Theme,
    e: Scale,
    r: Rect,
    cabecalho: &Cabecalho<'_>,
) -> Option<Rect> {
    let Cabecalho {
        titulo,
        autor,
        botao: botao_da_barra,
    } = *cabecalho;
    let chapado = t.is_flat();
    let raio = e.px(t.radius);
    // O cartão inteiro começa aqui; o recorte deixa só a barra.
    let cartao = Rect::new(r.x0, r.y0, r.x1, r.y1 + raio);
    c.run(&[Command::PushClip(r)]);
    let fundo = if chapado {
        Paint::Solid(t.surface)
    } else {
        let [esquerda, direita] = COBRE;
        Paint::Linear {
            from: Point::new(from_px(r.x0), from_px(r.y0)),
            to: Point::new(from_px(r.x1), from_px(r.y0)),
            stops: vec![
                parada(0, mistura(t.surface, t.copper, esquerda)),
                parada(100, mistura(t.surface, t.copper, direita)),
            ],
        }
    };
    preencher(c, cartao, raio, &fundo);
    borda(c, t, e, cartao);
    let (linha, cor) = if chapado {
        (e.px(t.border_width).max(1), t.border)
    } else {
        (e.px(1).max(1), mistura(t.surface, t.copper, 140))
    };
    let baixo = Rect::new(r.x0, r.y1 - linha, r.x1, r.y1);
    c.fill_rect(baixo, &Paint::Solid(cor));
    if !chapado {
        let fim = r.x0 + (r.x1 - r.x0) * 55 / 100;
        let fio = Paint::Linear {
            from: Point::new(from_px(r.x0), from_px(r.y0)),
            to: Point::new(from_px(fim), from_px(r.y0)),
            stops: vec![
                parada(0, com_alfa(Color::rgb(255, 255, 255), 170)),
                parada(100, com_alfa(t.accent, 0)),
            ],
        };
        let topo = Rect::new(r.x0 + raio, r.y0, fim, r.y0 + e.px(2));
        c.fill_rect(topo, &fio);
    }
    let q = rotulos(fonte, e, r, titulo, autor, botao_da_barra.map(|b| b.0));
    // A divisória deixa a marca fora do lugar do título.
    let x = q.marca_x - e.px(RESPIRO) / 2;
    let risco = Rect::new(x, r.y0 + e.px(6), x + linha, r.y1 - e.px(6));
    c.fill_rect(risco, &Paint::Solid(cor));
    let textos = [
        (q.titulo.as_str(), q.titulo_x, TITULO, cor_do_titulo(t)),
        (q.marca, q.marca_x, MARCA, t.text),
    ];
    for (texto, x, tamanho, cor) in textos {
        escrever(c, fonte, r, x, texto, e.px(tamanho), cor);
    }
    if let Some((rotulo, b)) = q.botao {
        botao(c, t, e, b, botao_da_barra.is_some_and(|b| b.1));
        escrever(c, fonte, b, b.x0 + e.px(6), rotulo, e.px(MARCA), t.text);
    }
    c.run(&[Command::PopClip]);
    q.botao.map(|b| b.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ofont::Font;

    const TEMAS: [&str; 3] = [
        include_str!("../../../data/themes/optimus.tema"),
        include_str!("../../../data/themes/claro.tema"),
        include_str!("../../../data/themes/contraste.tema"),
    ];
    const BRANCO: Color = Color::rgb(255, 255, 255);

    /// Luminância relativa (WCAG 2).
    fn luminancia(c: Color) -> f64 {
        let linear = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    fn contraste(a: Color, b: Color) -> f64 {
        let (a, b) = (luminancia(a), luminancia(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn confere(texto: Color, fundo: Color, o_que: &str) {
        let c = contraste(texto, fundo);
        assert!(c >= 4.5, "{o_que}: {c:.2} ({texto:?} sobre {fundo:?})");
    }

    #[test]
    fn contraste_minimo_no_cartao() {
        for (i, tema) in TEMAS.iter().enumerate() {
            let t = Theme::parse(tema).unwrap();
            let vidro = face(&t).a;
            // O que pode estar por baixo da face: o fundo, os metais da
            // moldura do núcleo e, no pior caso, o brilho da esfera.
            for baixo in [
                t.background,
                t.copper,
                t.copper_light,
                t.copper_dark,
                t.steel,
                t.steel_light,
                t.steel_dark,
                BRANCO,
            ] {
                let sobre = mistura(baixo, t.surface, vidro);
                confere(t.text, sobre, &alloc::format!("tema {i}, texto"));
                confere(t.text_dim, sobre, &alloc::format!("tema {i}, texto fraco"));
            }
            // As cores de ênfase, sobre o cartão no fundo da tela.
            let sobre = mistura(t.background, t.surface, vidro);
            for cor in [t.ok, t.accent_2, t.alert] {
                confere(cor, sobre, &alloc::format!("tema {i}, ênfase"));
            }
            // A barra é opaca: as duas pontas do gradiente, ou o painel.
            let cobre = if t.is_flat() { [0, 0] } else { COBRE };
            for q in cobre {
                let barra = mistura(t.surface, t.copper, q);
                confere(
                    cor_do_titulo(&t),
                    barra,
                    &alloc::format!("tema {i}, título"),
                );
                confere(t.text, barra, &alloc::format!("tema {i}, marca"));
            }
        }
    }

    #[test]
    fn o_titulo_nao_alcanca_a_marca() {
        let fonte = Face::new(
            Font::parse(include_bytes!("../../../data/fonts/Inter-Regular.ttf")).unwrap(),
            64 * 1024,
        );
        let longo = "Sistema                                  Sistema e mais um tanto";
        for escala in [100, 200, 300] {
            let e = Scale::new(escala);
            for w in [e.px(160), e.px(300), 612] {
                let r = Rect::new(8, 8, 8 + w, 8 + e.px(BARRA));
                for botao in [None, Some("Soltar")] {
                    let q = rotulos(&fonte, e, r, longo, Autor::Ia, botao);
                    assert_eq!(q.marca, "Feito pela IA");
                    let fim = q.titulo_x + largura(&fonte, &q.titulo, e.px(TITULO));
                    let ate = q.botao.map_or(q.marca_x, |(_, b)| b.x0);
                    assert!(q.titulo.is_empty() || fim <= ate, "{escala} {w}: {q:?}");
                    assert!(q.botao.is_none_or(|(_, b)| b.x1 <= q.marca_x));
                }
                let q = rotulos(&fonte, e, r, longo, Autor::Ia, None);
                assert!(q.marca_x >= r.x0, "{escala} {w}: a marca saiu do cartão");
                assert!(q.marca_x + largura(&fonte, q.marca, e.px(MARCA)) <= r.x1);
            }
        }
        let r = Rect::new(0, 0, 612, BARRA);
        let q = rotulos(&fonte, Scale::default(), r, longo, Autor::Ia, None);
        assert!(!q.titulo.contains("  "), "{q:?}");
        let q = rotulos(&fonte, Scale::default(), r, "Avisos", Autor::Sistema, None);
        assert_eq!((q.titulo.as_str(), q.marca), ("Avisos", "Sistema"));
    }
}
