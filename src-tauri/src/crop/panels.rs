//! Recover groups of marks when a fine divider vanishes during downsampling.
//! Work only inside a candidate that already passed the contrast and noise checks.
use super::*;

fn runs(projection: &[usize], bridge: usize) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = vec![];
    for (i, &count) in projection.iter().enumerate() {
        if count < 2 {
            continue;
        }
        if let Some((_, end)) = spans.last_mut() {
            if i - *end <= bridge {
                *end = i + 1;
                continue;
            }
        }
        spans.push((i, i + 1));
    }
    spans
}

fn regular(spans: &[(usize, usize)], len: usize) -> bool {
    // Require distinct, evenly distributed masses. Tiny flecks, text lines,
    // asymmetric sidebars and patterns that run off an edge aren't a board.
    let cell = len / spans.len().max(1);
    cell >= 18
        && spans.iter().enumerate().all(|(i, &(start, end))| {
            let expected = (2 * i + 1) * cell;
            let extent = end - start;
            extent * 100 >= cell * 32
                && extent * 100 <= cell * 91
                && (start + end).abs_diff(expected) * 100 <= cell * 37
        })
}

fn split(grid: &WorkGrid, rect: Rect, scratch: &mut Scratch) -> Option<Vec<Candidate>> {
    let (w, h) = (rect.w(), rect.h());
    let side = w.min(h);
    if side < 32 || w.max(h) < 65 {
        return None;
    }
    let bg = estimate_bg(grid, rect, false, scratch);
    if bg.share < 0.5 {
        return None;
    }
    let mut columns = vec![0; w];
    let mut rows = vec![0; h];
    let inset = (side / 25).max(2);
    let contrast = bg.threshold().max(32);
    let foreground =
        |x: usize, y: usize| color_diff(grid.rgb(rect.x0 + x, rect.y0 + y), bg.rgb) >= contrast;
    for (y, row) in rows.iter_mut().enumerate().take(h - inset).skip(inset) {
        for (x, col) in columns.iter_mut().enumerate().take(w - inset).skip(inset) {
            if foreground(x, y) {
                *col += 1;
                *row += 1;
            }
        }
    }
    let bridge = (side / 16).max(2);
    let cols = runs(&columns, bridge);
    let rows = runs(&rows, bridge);
    let n = cols.len() * rows.len();
    if !(2..=24).contains(&n) || !regular(&cols, w) || !regular(&rows, h) {
        return None;
    }
    let (cw, ch) = (w / cols.len(), h / rows.len());
    if cw.max(ch) * 10 > 17 * cw.min(ch) {
        return None;
    }
    let mut parts = Vec::with_capacity(n);
    for &(y0, y1) in &rows {
        for &(x0, x1) in &cols {
            let mut bounds = Rect {
                x0: x1,
                y0: y1,
                x1: 0,
                y1: 0,
            };
            let mut count = 0;
            for y in y0..y1 {
                for x in x0..x1 {
                    if !foreground(x, y) {
                        continue;
                    }
                    count += 1;
                    bounds.x0 = bounds.x0.min(x);
                    bounds.x1 = bounds.x1.max(x + 1);
                    bounds.y0 = bounds.y0.min(y);
                    bounds.y1 = bounds.y1.max(y + 1);
                }
            }
            if bounds.w() * 3 < cw || bounds.h() * 3 < ch || count * 100 < (cw * ch) as u64 * 4 {
                return None;
            }
            bounds.x0 += rect.x0;
            bounds.y0 += rect.y0;
            bounds.x1 += rect.x0;
            bounds.y1 += rect.y0;
            parts.push(Candidate::from_rect(bounds, count));
        }
    }
    Some(parts)
}

pub(super) fn separate(
    grid: &WorkGrid,
    original: Vec<Candidate>,
    scratch: &mut Scratch,
) -> Vec<Candidate> {
    let mut result = Vec::new();
    let mut space = MAX_OUTPUT_OBJECTS.saturating_sub(original.len());
    for candidate in original {
        let area = candidate.rect.area();
        if space > 0
            && area * 100 >= grid.w as u64 * grid.h as u64
            && candidate.fg_pixels * 100 >= area * 55
        {
            if let Some(parts) = split(grid, candidate.rect, scratch) {
                if parts.len() <= space + 1 {
                    space -= parts.len() - 1;
                    result.extend(parts);
                    continue;
                }
            }
        }
        result.push(candidate)
    }
    result
}
