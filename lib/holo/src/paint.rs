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
        let half = from_px(b.width) / 2;
        let path = Path::rounded_rect(
            from_px(r.x0) + half,
            from_px(r.y0) + half,
            from_px(w) - 2 * half,
            from_px(h) - 2 * half,
            from_px(s.radius),
        );
        canvas.stroke_path(&path, from_px(b.width), &Paint::Solid(fade(b.color, op)));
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
