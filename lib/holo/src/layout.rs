//! Layout flexbox de uma linha, em pixels inteiros.

use crate::tree::{Align, Dim, Direction, Edges, Justify, Kind, MAX_DIM, NodeId, Style, Tree};
use alloc::vec::Vec;
use forge::{Face, Fx, Rect, Style as TextStyle, from_px};

/// Mede texto para o layout.
pub trait Measure {
    /// Largura e altura (px) de uma linha de `text` com `size` px por em.
    fn text(&self, text: &str, size: i32) -> (i32, i32);
}

impl Measure for Face<'_> {
    fn text(&self, text: &str, size: i32) -> (i32, i32) {
        let st = TextStyle::new(from_px(size.max(1)));
        let up = |v: Fx| (v + 255) >> 8;
        (up(self.measure(text, st)), up(self.metrics(st).height()))
    }
}

fn clamp(v: i64) -> i32 {
    v.clamp(0, i64::from(MAX_DIM)) as i32
}

fn inset(s: &Style) -> Edges {
    let b = s.border.map_or(0, |b| b.width.max(0));
    Edges {
        l: s.padding.l.max(0) + b,
        t: s.padding.t.max(0) + b,
        r: s.padding.r.max(0) + b,
        b: s.padding.b.max(0) + b,
    }
}

fn split(dir: Direction, w: i32, h: i32) -> (i32, i32) {
    if dir == Direction::Row {
        (w, h)
    } else {
        (h, w)
    }
}

fn join(dir: Direction, main: i32, cross: i32) -> (i32, i32) {
    if dir == Direction::Row {
        (main, cross)
    } else {
        (cross, main)
    }
}

/// Margens (principal antes, principal depois, cruzado antes, cruzado depois).
fn margins(dir: Direction, m: Edges) -> (i32, i32, i32, i32) {
    let m = Edges {
        l: m.l.max(0),
        t: m.t.max(0),
        r: m.r.max(0),
        b: m.b.max(0),
    };
    if dir == Direction::Row {
        (m.l, m.r, m.t, m.b)
    } else {
        (m.t, m.b, m.l, m.r)
    }
}

/// Tamanho natural (caixa de borda) de um nó, sem margens.
fn natural(tree: &Tree, m: &dyn Measure, id: NodeId) -> (i32, i32) {
    let n = &tree.nodes[id.0 as usize];
    let (cw, ch) = match &n.kind {
        Kind::Text { text, size, .. } => m.text(text, *size),
        Kind::Image { width, height, .. } => (i32::from(*width), i32::from(*height)),
        Kind::Plot { .. } => (0, 0),
        // A altura vem do estilo, como no gráfico de linha.
        Kind::Bars {
            heights,
            width,
            gap,
            ..
        } => {
            let n = heights.len() as i64;
            let w = n * i64::from(*width) + (n - 1).max(0) * i64::from(*gap);
            (clamp(w), 0)
        }
        Kind::Box => {
            let dir = n.style.direction;
            let (mut main, mut cross) = (0i64, 0i64);
            for (i, &c) in n.children.iter().enumerate() {
                let cs = &tree.nodes[c.0 as usize].style;
                let (w, h) = size_of(tree, m, c);
                let (cm, cc) = split(dir, w, h);
                let (b, a, cb, ca) = margins(dir, cs.margin);
                main += i64::from(cm + b + a);
                if i > 0 {
                    main += i64::from(n.style.gap.max(0));
                }
                cross = cross.max(i64::from(cc + cb + ca));
            }
            let (w, h) = join(dir, clamp(main), clamp(cross));
            (w, h)
        }
    };
    let e = inset(&n.style);
    (
        clamp(i64::from(cw) + i64::from(e.l) + i64::from(e.r)),
        clamp(i64::from(ch) + i64::from(e.t) + i64::from(e.b)),
    )
}

/// Tamanho do nó: explícito onde há, natural no resto.
fn size_of(tree: &Tree, m: &dyn Measure, id: NodeId) -> (i32, i32) {
    let s = &tree.nodes[id.0 as usize].style;
    let (nw, nh) = natural(tree, m, id);
    let w = if let Dim::Px(v) = s.width {
        clamp(i64::from(v))
    } else {
        nw
    };
    let h = if let Dim::Px(v) = s.height {
        clamp(i64::from(v))
    } else {
        nh
    };
    (w, h)
}

/// Calcula os retângulos de toda a árvore dentro de `width` x `height`.
pub fn layout(tree: &mut Tree, m: &dyn Measure, width: i32, height: i32) {
    let (w, h) = (clamp(i64::from(width)), clamp(i64::from(height)));
    tree.nodes[0].rect = Rect::new(0, 0, w, h);
    place(tree, m, NodeId(0));
}

fn place(tree: &mut Tree, m: &dyn Measure, id: NodeId) {
    let (rect, style, kids) = {
        let n = &tree.nodes[id.0 as usize];
        (n.rect, n.style.clone(), n.children.clone())
    };
    if kids.is_empty() {
        return;
    }
    let e = inset(&style);
    let dir = style.direction;
    let cx = rect.x0 + e.l;
    let cy = rect.y0 + e.t;
    let cw = (rect.x1 - rect.x0 - e.l - e.r).max(0);
    let ch = (rect.y1 - rect.y0 - e.t - e.b).max(0);
    let (avail_main, avail_cross) = split(dir, cw, ch);
    let gap = i64::from(style.gap.max(0));

    struct Item {
        id: NodeId,
        base: i64,
        cross: i32,
        mb: i32,
        ma: i32,
        cb: i32,
        ca: i32,
        grow: u32,
        shrink: u32,
        align: Align,
    }
    let mut items: Vec<Item> = Vec::with_capacity(kids.len());
    for &k in &kids {
        let ks = tree.nodes[k.0 as usize].style.clone();
        let (w, h) = size_of(tree, m, k);
        let (nat_main, nat_cross) = split(dir, w, h);
        let (mb, ma, cb, ca) = margins(dir, ks.margin);
        let explicit_main = if dir == Direction::Row {
            ks.width
        } else {
            ks.height
        };
        let explicit_cross = if dir == Direction::Row {
            ks.height
        } else {
            ks.width
        };
        let base = match (ks.basis, explicit_main) {
            (Dim::Px(v), _) => clamp(i64::from(v)),
            _ => nat_main,
        };
        let align = ks.align_self.unwrap_or(style.align);
        let cross = if align == Align::Stretch && explicit_cross == Dim::Auto {
            (avail_cross - cb - ca).max(0)
        } else {
            nat_cross
        };
        items.push(Item {
            id: k,
            base: i64::from(base),
            cross,
            mb,
            ma,
            cb,
            ca,
            grow: ks.grow,
            shrink: ks.shrink,
            align,
        });
    }

    let total: i64 = items
        .iter()
        .map(|i| i.base + i64::from(i.mb + i.ma))
        .sum::<i64>()
        + gap * (items.len() as i64 - 1);
    let free = i64::from(avail_main) - total;
    let mut sizes: Vec<i64> = items.iter().map(|i| i.base).collect();
    if free > 0 {
        let sum: i64 = items.iter().map(|i| i64::from(i.grow)).sum();
        if sum > 0 {
            let mut given = 0;
            for (s, i) in sizes.iter_mut().zip(&items) {
                let d = free * i64::from(i.grow) / sum;
                *s += d;
                given += d;
            }
            // O resto da divisão vai, um pixel por vez, aos primeiros que crescem.
            let mut rest = free - given;
            for (s, i) in sizes.iter_mut().zip(&items) {
                if rest == 0 {
                    break;
                }
                if i.grow > 0 {
                    *s += 1;
                    rest -= 1;
                }
            }
        }
    } else if free < 0 {
        let weight: i64 = items.iter().map(|i| i.base * i64::from(i.shrink)).sum();
        if weight > 0 {
            let need = -free;
            let mut taken = 0;
            for (s, i) in sizes.iter_mut().zip(&items) {
                let d = need * (i.base * i64::from(i.shrink)) / weight;
                let d = d.min(*s);
                *s -= d;
                taken += d;
            }
            let mut rest = need - taken;
            for (s, i) in sizes.iter_mut().zip(&items) {
                if rest == 0 {
                    break;
                }
                if i.shrink > 0 && *s > 0 {
                    *s -= 1;
                    rest -= 1;
                }
            }
        }
    }

    let used: i64 = sizes.iter().sum::<i64>()
        + items.iter().map(|i| i64::from(i.mb + i.ma)).sum::<i64>()
        + gap * (items.len() as i64 - 1);
    let left = (i64::from(avail_main) - used).max(0);
    let n = items.len() as i64;
    let grew = items.iter().any(|i| i.grow > 0) && free > 0;
    let (mut pos, extra) = if grew {
        (0, 0)
    } else {
        match style.justify {
            Justify::Start => (0, 0),
            Justify::Center => (left / 2, 0),
            Justify::End => (left, 0),
            Justify::SpaceBetween => (0, if n > 1 { left / (n - 1) } else { 0 }),
            Justify::SpaceAround => (left / (2 * n), left / n),
            Justify::SpaceEvenly => (left / (n + 1), left / (n + 1)),
        }
    };
    let (origin_main, origin_cross) = if dir == Direction::Row {
        (cx, cy)
    } else {
        (cy, cx)
    };
    for (i, it) in items.iter().enumerate() {
        pos += i64::from(it.mb);
        let size = clamp(sizes[i]);
        let cross_free = avail_cross - it.cross - it.cb - it.ca;
        let cross_off = it.cb
            + match it.align {
                Align::Start | Align::Stretch => 0,
                Align::Center => cross_free / 2,
                Align::End => cross_free,
            };
        let m0 = clamp(i64::from(origin_main) + pos);
        let c0 = origin_cross + cross_off;
        let (x0, y0) = join(dir, m0, c0);
        let (w, h) = join(dir, size, it.cross);
        tree.nodes[it.id.0 as usize].rect =
            Rect::new(x0, y0, x0.saturating_add(w), y0.saturating_add(h));
        place(tree, m, it.id);
        pos += i64::from(size) + i64::from(it.ma) + gap + extra;
    }
}
