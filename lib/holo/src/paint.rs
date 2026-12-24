//! Desenho da árvore com o `forge`.

use crate::tree::{Kind, NodeId, Tree};
use forge::{Canvas, Color, Command, Face, Paint, Path, Rect, Style as TextStyle, from_px};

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
