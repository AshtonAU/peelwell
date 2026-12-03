//! Tables in printer dots: the inverted header, the rules, then each cell's words, set by the
//! text renderer in the box inside the cell's rules and padding.
use super::{Drawing, FrozenLayer, FrozenLayout, Mask, text_ink};
use crate::tables::{Area, Table};

/// Where a table's numbered cells keep their glyph positions.
pub(super) enum Pin<'a> {
    Capture(&'a mut FrozenLayout),
    Use(Option<&'a FrozenLayout>),
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    local: &mut Drawing<'_>,
    index: usize,
    table: &Table,
    variant: &crate::Variant,
    master: &crate::Master,
    ctx: &crate::fields::Context,
    pin: Option<Pin>,
    scale: u32,
    renderer: crate::RendererRevision,
) -> Result<(), String> {
    let (w, h) = (local.width as i32, local.height as i32);
    // Track sizes and default type are set in millimetres, so a finer drawing has more dots
    // to the inch.
    let dpi = master.dpi.saturating_mul(scale as u16);
    let (xs, ys) = table.grid(w, h, dpi);
    let areas = table.areas();
    for a in areas.iter().filter(|a| inverted(table, a)) {
        let [x, y, cw, ch] = table.cell_rect(*a, &xs, &ys);
        local.rect(x, y, cw, ch, true);
    }
    let stroke = i32::from(table.borders.stroke) * scale as i32;
    rules(local, table, &areas, &xs, &ys, stroke);
    let columns = table.column_count();
    let empty = FrozenLayout::new();
    let mut captured = FrozenLayout::new();
    let (capturing, frozen) = match pin {
        Some(Pin::Capture(capture)) => (Some(capture), None),
        // A table whose cells hold no serial froze nothing.
        Some(Pin::Use(frozen)) => (None, Some(frozen.unwrap_or(&empty))),
        None => (None, None),
    };
    for a in &areas {
        let cell = &table.cells[a.top][a.left];
        if cell.text.is_empty() {
            continue;
        }
        let [x, y, bw, bh] = table.text_box_at_stroke(*a, &xs, &ys, dpi, stroke);
        if bw <= 0 || bh <= 0 {
            continue;
        }
        let kind = table.text_kind(a.top, a.left, dpi);
        let key = a.top * columns + a.left;
        let [left, top, right, bottom] = local.bounds();
        let x0 = (left - x).max(0);
        let y0 = (top - y).max(0);
        let x1 = (right - x).min(bw);
        let y1 = (bottom - y).min(bh);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let mut words = Mask::blank((x1 - x0) as u32, (y1 - y0) as u32);
        let cell_pin = match (frozen, capturing.is_some()) {
            (_, true) => Some(text_ink::Pin::Capture(key, &mut captured)),
            (Some(layout), false) => Some(text_ink::Pin::Use(key, layout)),
            (None, false) => None,
        };
        text_ink::render(
            &mut Drawing {
                width: bw as u32,
                height: bh as u32,
                origin: [x0, y0],
                mask: &mut words,
            },
            &kind,
            variant,
            master,
            ctx,
            cell_pin,
            "a cell of its own",
            scale,
            renderer,
        )
        .map_err(|e| format!("row {}, column {}: {}", a.top + 1, a.left + 1, e))?;
        let opaque = inverted(table, a);
        for row in y0..y1 {
            for col in x0..x1 {
                let on = words.ink((col - x0) as u32, (row - y0) as u32);
                if on || opaque {
                    local.set(x + col, y + row, on);
                }
            }
        }
    }
    if let Some(capture) = capturing
        && !captured.is_empty()
    {
        capture.insert(index, FrozenLayer::Table(captured));
    }
    Ok(())
}

/// Whether a cell prints inverted: it starts in the header row.
fn inverted(table: &Table, area: &Area) -> bool {
    table.header && area.top == 0
}

/// The header's cells, `[x, y, width, height]` in the layer's dots. Their paper covers what
/// lies beneath them, as an inverted text layer's box does.
pub(super) fn opaque_areas(table: &Table, w: i32, h: i32, dpi: u16) -> Vec<[i32; 4]> {
    if !table.header {
        return Vec::new();
    }
    let (xs, ys) = table.grid(w, h, dpi);
    table
        .areas()
        .iter()
        .filter(|a| inverted(table, a))
        .map(|a| table.cell_rect(*a, &xs, &ys))
        .collect()
}

/// The outer rule inside the box's edge, and the rules between rows and columns centred on
/// their edges, except where a merged cell runs across.
fn rules(local: &mut Drawing<'_>, table: &Table, areas: &[Area], xs: &[i32], ys: &[i32], s: i32) {
    let b = table.borders;
    let (w, h) = (*xs.last().unwrap_or(&0), *ys.last().unwrap_or(&0));
    let columns = table.column_count();
    let mut owner = vec![0; table.row_count() * columns];
    for (n, a) in areas.iter().enumerate() {
        for r in a.top..=a.bottom {
            for c in a.left..=a.right {
                owner[r * columns + c] = n;
            }
        }
    }
    let same = |r0: usize, c0: usize, r1: usize, c1: usize| {
        owner[r0 * columns + c0] == owner[r1 * columns + c1]
    };
    if b.horizontal {
        for (k, edge) in ys.iter().enumerate().take(table.row_count()).skip(1) {
            let y = edge - s / 2;
            for c in 0..columns {
                if !same(k - 1, c, k, c) {
                    local.rect(xs[c], y, xs[c + 1] - xs[c], s, true);
                }
            }
        }
    }
    if b.vertical {
        for (k, edge) in xs.iter().enumerate().take(columns).skip(1) {
            let x = edge - s / 2;
            for r in 0..table.row_count() {
                if !same(r, k - 1, r, k) {
                    local.rect(x, ys[r], s, ys[r + 1] - ys[r], true);
                }
            }
        }
    }
    if b.outer {
        local.rect(0, 0, w, s, true);
        local.rect(0, h - s, w, s, true);
        local.rect(0, 0, s, h, true);
        local.rect(w - s, 0, s, h, true);
    }
}
