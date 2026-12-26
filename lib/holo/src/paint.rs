//! Desenho da árvore com o `forge`.

use crate::tree::{Kind, NodeId, Tree};
use forge::{Canvas, Color, Command, Face, Paint, Path, Rect, Style as TextStyle, from_px};

/// Opacidade do preenchimento da área, para a linha se destacar.
const AREA: u32 = 80;

fn fade(c: Color, op: u32) -> Color {
    Color::rgba(c.r, c.g, c.b, ((u32::from(c.a) * op + 127) / 255) as u8)
}

/// Desenha a árvore (já com [`crate::layout`]) em `canvas`; `face` desenha
/// os textos.
pub fn paint(tree: &Tree, canvas: &mut Canvas<'_, '_>, face: &mut Face<'_>) {
    node(tree, canvas, face, NodeId(0), (0, 0), 255);
}

fn node(
    tree: &Tree,
    canvas: &mut Canvas<'_, '_>,
    face: &mut Face<'_>,
    id: NodeId,
    shift: (i32, i32),
    parent_op: u32,
) {
    let n = &tree.nodes[id.0 as usize];
    let s = &n.style;
    if s.hidden {
        return;
    }
    let op = parent_op * u32::from(s.opacity) / 255;
    let sh = (
        shift.0.saturating_add(s.offset.0),
        shift.1.saturating_add(s.offset.1),
    );
    let r = Rect::new(
        n.rect.x0.saturating_add(sh.0),
        n.rect.y0.saturating_add(sh.1),
        n.rect.x1.saturating_add(sh.0),
        n.rect.y1.saturating_add(sh.1),
    );
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    if let Some(bg) = s.background {
        let p = Paint::Solid(fade(bg, op));
        if s.radius > 0 {
            let path = Path::rounded_rect(
                from_px(r.x0),
                from_px(r.y0),
                from_px(w),
                from_px(h),
                from_px(s.radius),
            );
            canvas.fill_path(&path, forge::FillRule::NonZero, &p);
        } else {
            canvas.fill_rect(r, &p);
        }
    }
    if let Some(b) = s.border
        && b.width > 0
    {
        border(canvas, r, s.radius, b.width, fade(b.color, op));
    }
    if let Kind::Text { text, size, color } = &n.kind {
        let st = TextStyle::new(from_px((*size).max(1)));
        let asc = face.metrics(st).ascent;
        let p = Paint::Solid(fade(*color, op));
        face.draw(canvas, from_px(r.x0), from_px(r.y0) + asc, text, st, &p);
    }
    if let Kind::Image {
        pixels,
        width,
        height,
    } = &n.kind
    {
        canvas.draw_image(r, pixels, i32::from(*width), i32::from(*height));
    }
    if let Kind::Bars {
        heights,
        width,
        gap,
        color,
    } = &n.kind
    {
        bars(canvas, r, heights, *width, *gap, fade(*color, op));
    }
    if let Kind::Plot {
        points,
        base,
        area,
        stroke,
        color,
    } = &n.kind
    {
        plot(canvas, r, points, *base, *area, *stroke, fade(*color, op));
    }
    let clip = s.clip && !n.children.is_empty();
    if clip {
        canvas.run(&[Command::PushClip(r)]);
    }
    for &c in &n.children {
        node(tree, canvas, face, c, sh, op);
    }
    if clip {
        canvas.run(&[Command::PopClip]);
    }
}

/// Traça a borda de `r`, por dentro dele. Só os cantos passam pelo
/// rasterizador, e os lados são retângulos: a cobertura tem o tamanho da caixa
/// do caminho, e a de um quadro alto inteiro (cerca de 1 MiB) não cabe na cota
/// do `cockpit` (T-880).
fn border(canvas: &mut Canvas<'_, '_>, r: Rect, radius: i32, width: i32, color: Color) {
    let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
    let half = from_px(width) / 2;
    let path = Path::rounded_rect(
        from_px(r.x0) + half,
        from_px(r.y0) + half,
        from_px(w) - 2 * half,
        from_px(h) - 2 * half,
        from_px(radius),
    );
    let paint = Paint::Solid(color);
    // Lado do quadrado de cada canto: pega o arco inteiro.
    let side = radius.max(0).saturating_add(width);
    if w <= side.saturating_mul(2) || h <= side.saturating_mul(2) {
        canvas.stroke_path(&path, from_px(width), &paint);
        return;
    }
    let (x0, x1) = (r.x0 + side, r.x1 - side);
    let (y0, y1) = (r.y0 + side, r.y1 - side);
    for edge in [
        Rect::new(x0, r.y0, x1, r.y0 + width),
        Rect::new(x0, r.y1 - width, x1, r.y1),
        Rect::new(r.x0, y0, r.x0 + width, y1),
        Rect::new(r.x1 - width, y0, r.x1, y1),
    ] {
        canvas.fill_rect(edge, &paint);
    }
    for corner in [
        Rect::new(r.x0, r.y0, x0, y0),
        Rect::new(x1, r.y0, r.x1, y0),
        Rect::new(r.x0, y1, x0, r.y1),
        Rect::new(x1, y1, r.x1, r.y1),
    ] {
        canvas.run(&[Command::PushClip(corner)]);
        canvas.stroke_path(&path, from_px(width), &paint);
        canvas.run(&[Command::PopClip]);
    }
}

/// Desenha um [`Kind::Bars`] em `r`.
fn bars(canvas: &mut Canvas<'_, '_>, r: Rect, heights: &[i32], width: i32, gap: i32, color: Color) {
    let n = i32::try_from(heights.len()).unwrap_or(i32::MAX).max(1);
    let sobra = (r.x1 - r.x0).saturating_sub(gap.saturating_mul(n - 1));
    let width = width.min(sobra / n);
    if width <= 0 {
        return;
    }
    let paint = Paint::Solid(color);
    let mut x = r.x0;
    for &h in heights {
        let h = h.clamp(0, r.y1 - r.y0);
        canvas.fill_rect(Rect::new(x, r.y1 - h, x + width, r.y1), &paint);
        x += width + gap;
    }
}

/// Desenha um [`Kind::Plot`] em `r`. A linha fica meia espessura para dentro,
/// para não passar da borda.
fn plot(
    canvas: &mut Canvas<'_, '_>,
    r: Rect,
    points: &[u16],
    base: u16,
    area: bool,
    stroke: i32,
    color: Color,
) {
    let largura = from_px(stroke.max(1));
    let meia = largura / 2;
    let x0 = from_px(r.x0) + meia;
    let dx = from_px(r.x1 - r.x0) - 2 * meia;
    let y1 = from_px(r.y1) - meia;
    let dy = from_px(r.y1 - r.y0) - 2 * meia;
    if points.is_empty() || dx <= 0 || dy <= 0 {
        return;
    }
    let y = |v: u16| y1 - (i64::from(v.min(1000)) * i64::from(dy) / 1000) as i32;
    let n = points.len().max(2);
    let ponto = |i: usize| {
        let x = x0 + (i64::from(dx) * i as i64 / (n as i64 - 1)) as i32;
        (x, y(points[i.min(points.len() - 1)]))
    };
    let mut linha = Path::new();
    let (x, v) = ponto(0);
    linha.move_to(x, v);
    for i in 1..n {
        let (x, v) = ponto(i);
        linha.line_to(x, v);
    }
    if area {
        let mut fundo = linha.clone();
        fundo.line_to(x0 + dx, y(base)).line_to(x0, y(base)).close();
        let claro = Paint::Solid(fade(color, AREA));
        canvas.fill_path(&fundo, forge::FillRule::NonZero, &claro);
    }
    canvas.stroke_path(&linha, largura, &Paint::Solid(color));
}
