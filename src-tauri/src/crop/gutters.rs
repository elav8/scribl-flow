//! Look for regular whitespace separating adjacent cards.
use super::*;

pub(super) fn split_by_gutters(
    grid: &WorkGrid,
    region: Rect,
    scene_bg: Option<[u8; 3]>,
    depth: u8,
) -> Vec<Rect> {
    let (min_side, min_area, _) = work_limits(grid);
    let min_child = min_side.max(6);

    if depth >= 4 || region.w() < min_child || region.h() < min_child {
        return Vec::new();
    }

    let h_gutters = find_horizontal_gutters(grid, region, scene_bg, min_child);
    let v_gutters = find_vertical_gutters(grid, region, scene_bg, min_child);

    if h_gutters.is_empty() && v_gutters.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();

    // Split along the axis that yields clean gutters first, then recurse on each slice
    // (naturally handles arbitrary non-uniform and masonry/sidebar layouts).
    if !h_gutters.is_empty() {
        let gutter_rgb = h_gutters[0].2;
        let mut cursor = region.y0;
        let mut slices: Vec<Rect> = Vec::with_capacity(h_gutters.len() + 1);
        for &(gy0, gy1, _) in &h_gutters {
            if gy0 > cursor {
                slices.push(Rect {
                    x0: region.x0,
                    y0: cursor,
                    x1: region.x1,
                    y1: gy0,
                });
            }
            cursor = gy1;
        }
        if cursor < region.y1 {
            slices.push(Rect {
                x0: region.x0,
                y0: cursor,
                x1: region.x1,
                y1: region.y1,
            });
        }

        for slice in slices {
            let trimmed = trim_uniform_margins(grid, slice, gutter_rgb, scene_bg);
            if trimmed.w() < min_child || trimmed.h() < min_child || trimmed.area() < min_area {
                continue;
            }
            let sub = split_by_gutters(grid, trimmed, scene_bg.or(Some(gutter_rgb)), depth + 1);
            if sub.len() >= 2 {
                out.extend(sub);
            } else {
                out.push(trimmed);
            }
        }
    } else {
        let gutter_rgb = v_gutters[0].2;
        let mut cursor = region.x0;
        let mut slices: Vec<Rect> = Vec::with_capacity(v_gutters.len() + 1);
        for &(gx0, gx1, _) in &v_gutters {
            if gx0 > cursor {
                slices.push(Rect {
                    x0: cursor,
                    y0: region.y0,
                    x1: gx0,
                    y1: region.y1,
                });
            }
            cursor = gx1;
        }
        if cursor < region.x1 {
            slices.push(Rect {
                x0: cursor,
                y0: region.y0,
                x1: region.x1,
                y1: region.y1,
            });
        }

        for slice in slices {
            let trimmed = trim_uniform_margins(grid, slice, gutter_rgb, scene_bg);
            if trimmed.w() < min_child || trimmed.h() < min_child || trimmed.area() < min_area {
                continue;
            }
            let sub = split_by_gutters(grid, trimmed, scene_bg.or(Some(gutter_rgb)), depth + 1);
            if sub.len() >= 2 {
                out.extend(sub);
            } else {
                out.push(trimmed);
            }
        }
    }

    if out.len() >= 2 {
        out
    } else {
        Vec::new()
    }
}

fn row_median_rgb(grid: &WorkGrid, x0: usize, x1: usize, y: usize) -> [u8; 3] {
    let rw = x1 - x0;
    let samples = rw.min(15);
    let mut rs = [0u8; 15];
    let mut gs = [0u8; 15];
    let mut bs = [0u8; 15];
    for i in 0..samples {
        let x = if samples == 1 {
            x0
        } else {
            x0 + (i * (rw - 1)) / (samples - 1)
        };
        let p = grid.px(x, y);
        rs[i] = p[0];
        gs[i] = p[1];
        bs[i] = p[2];
    }
    [
        median_of_slice(&mut rs[..samples]),
        median_of_slice(&mut gs[..samples]),
        median_of_slice(&mut bs[..samples]),
    ]
}

fn find_horizontal_gutters(
    grid: &WorkGrid,
    region: Rect,
    scene_bg: Option<[u8; 3]>,
    min_child: usize,
) -> Vec<(usize, usize, [u8; 3])> {
    let rw = region.w();
    let rh = region.h();
    if rh < min_child * 2 + 1 {
        return Vec::new();
    }

    let mut uniform_rgb: Vec<Option<[u8; 3]>> = vec![None; rh];
    for (ly, color) in uniform_rgb.iter_mut().enumerate() {
        let gy = region.y0 + ly;
        let med = row_median_rgb(grid, region.x0, region.x1, gy);
        let row = &grid.pixels[gy * grid.w + region.x0..gy * grid.w + region.x1];
        let mut matches = 0usize;
        for &p in row {
            if color_diff([p[0], p[1], p[2]], med) <= 14 {
                matches += 1;
            }
        }
        if matches * 100 >= rw * 92 {
            *color = Some(med);
        }
    }

    let mut strips: Vec<(usize, usize, [u8; 3])> = Vec::new();
    let mut ly = 0;
    while ly < rh {
        if let Some(base) = uniform_rgb[ly] {
            let start = ly;
            let mut sum = [base[0] as u64, base[1] as u64, base[2] as u64];
            ly += 1;
            while ly < rh {
                if let Some(c) = uniform_rgb[ly] {
                    if color_diff(c, base) <= 16 {
                        sum[0] += c[0] as u64;
                        sum[1] += c[1] as u64;
                        sum[2] += c[2] as u64;
                        ly += 1;
                        continue;
                    }
                }
                break;
            }
            let len = (ly - start) as u64;
            let mean = [
                (sum[0] / len) as u8,
                (sum[1] / len) as u8,
                (sum[2] / len) as u8,
            ];
            strips.push((region.y0 + start, region.y0 + ly, mean));
        } else {
            ly += 1;
        }
    }

    let mut valid = Vec::new();
    for &(sy0, sy1, rgb) in &strips {
        // Must be strictly internal and leave at least min_child on both sides.
        if sy0 < region.y0 + min_child || sy1 + min_child > region.y1 {
            continue;
        }
        let strip_h = sy1 - sy0;
        let matches_bg = scene_bg.is_some_and(|bg| color_diff(rgb, bg) <= 22);
        let max_thick = if matches_bg { rh / 2 } else { rh / 5 };
        if strip_h > max_thick.max(1) {
            continue;
        }

        // Verify both-sides contrast along the strip (prevents slicing inside a single card).
        let above1 = sy0 - 1;
        let above2 = if sy0 >= region.y0 + 2 {
            sy0 - 2
        } else {
            above1
        };
        let below1 = sy1;
        let below2 = if sy1 + 1 < region.y1 { sy1 + 1 } else { below1 };

        let mut above_diff = 0usize;
        let mut below_diff = 0usize;
        for x in region.x0..region.x1 {
            let da = color_diff(grid.rgb(x, above1), rgb).max(color_diff(grid.rgb(x, above2), rgb));
            if da >= 12 {
                above_diff += 1;
            }
            let db = color_diff(grid.rgb(x, below1), rgb).max(color_diff(grid.rgb(x, below2), rgb));
            if db >= 12 {
                below_diff += 1;
            }
        }

        let req_pct = if matches_bg { 45 } else { 55 };
        if above_diff * 100 >= rw * req_pct && below_diff * 100 >= rw * req_pct {
            valid.push((sy0, sy1, rgb));
        }
    }

    // Reject a middle thick stripe whose thickness exceeds half the smaller child band
    // when it doesn't match the scene background (e.g. a 3-stripe flag).
    if !valid.is_empty() {
        let mut filtered = Vec::with_capacity(valid.len());
        let mut prev_end = region.y0;
        for (i, &(sy0, sy1, rgb)) in valid.iter().enumerate() {
            let next_start = if i + 1 < valid.len() {
                valid[i + 1].0
            } else {
                region.y1
            };
            let above_h = sy0.saturating_sub(prev_end);
            let below_h = next_start.saturating_sub(sy1);
            let min_adj = above_h.min(below_h);
            let matches_bg = scene_bg.is_some_and(|bg| color_diff(rgb, bg) <= 22);
            if min_adj >= min_child && (matches_bg || (sy1 - sy0) * 2 <= min_adj) {
                filtered.push((sy0, sy1, rgb));
                prev_end = sy1;
            }
        }
        return filtered;
    }

    valid
}

fn find_vertical_gutters(
    grid: &WorkGrid,
    region: Rect,
    scene_bg: Option<[u8; 3]>,
    min_child: usize,
) -> Vec<(usize, usize, [u8; 3])> {
    let rw = region.w();
    let rh = region.h();
    if rw < min_child * 2 + 1 {
        return Vec::new();
    }

    // Cache-friendly row-major column sampling to estimate per-column median RGB.
    let samples = rh.min(15);
    let mut sample_rows = [0usize; 15];
    for (i, row) in sample_rows.iter_mut().enumerate().take(samples) {
        *row = if samples == 1 {
            region.y0
        } else {
            region.y0 + (i * (rh - 1)) / (samples - 1)
        };
    }

    let mut col_samples = vec![[0u8; 45]; rw];
    for (si, &gy) in sample_rows[..samples].iter().enumerate() {
        let row = &grid.pixels[gy * grid.w + region.x0..gy * grid.w + region.x1];
        for lx in 0..rw {
            col_samples[lx][si] = row[lx][0];
            col_samples[lx][15 + si] = row[lx][1];
            col_samples[lx][30 + si] = row[lx][2];
        }
    }

    let mut col_med = vec![[0u8; 3]; rw];
    for lx in 0..rw {
        let s = &mut col_samples[lx];
        col_med[lx] = [
            median_of_slice(&mut s[0..samples]),
            median_of_slice(&mut s[15..15 + samples]),
            median_of_slice(&mut s[30..30 + samples]),
        ];
    }

    // Row-major match counting across all columns.
    let mut col_matches = vec![0usize; rw];
    for ly in 0..rh {
        let row = &grid.pixels
            [(region.y0 + ly) * grid.w + region.x0..(region.y0 + ly) * grid.w + region.x1];
        for lx in 0..rw {
            let p = row[lx];
            if color_diff([p[0], p[1], p[2]], col_med[lx]) <= 14 {
                col_matches[lx] += 1;
            }
        }
    }

    let mut uniform_rgb: Vec<Option<[u8; 3]>> = vec![None; rw];
    for lx in 0..rw {
        if col_matches[lx] * 100 >= rh * 92 {
            uniform_rgb[lx] = Some(col_med[lx]);
        }
    }

    let mut strips: Vec<(usize, usize, [u8; 3])> = Vec::new();
    let mut lx = 0;
    while lx < rw {
        if let Some(base) = uniform_rgb[lx] {
            let start = lx;
            let mut sum = [base[0] as u64, base[1] as u64, base[2] as u64];
            lx += 1;
            while lx < rw {
                if let Some(c) = uniform_rgb[lx] {
                    if color_diff(c, base) <= 16 {
                        sum[0] += c[0] as u64;
                        sum[1] += c[1] as u64;
                        sum[2] += c[2] as u64;
                        lx += 1;
                        continue;
                    }
                }
                break;
            }
            let len = (lx - start) as u64;
            let mean = [
                (sum[0] / len) as u8,
                (sum[1] / len) as u8,
                (sum[2] / len) as u8,
            ];
            strips.push((region.x0 + start, region.x0 + lx, mean));
        } else {
            lx += 1;
        }
    }

    let mut valid = Vec::new();
    for &(sx0, sx1, rgb) in &strips {
        if sx0 < region.x0 + min_child || sx1 + min_child > region.x1 {
            continue;
        }
        let strip_w = sx1 - sx0;
        let matches_bg = scene_bg.is_some_and(|bg| color_diff(rgb, bg) <= 22);
        let max_thick = if matches_bg { rw / 2 } else { rw / 5 };
        if strip_w > max_thick.max(1) {
            continue;
        }

        let left1 = sx0 - 1;
        let left2 = if sx0 >= region.x0 + 2 { sx0 - 2 } else { left1 };
        let right1 = sx1;
        let right2 = if sx1 + 1 < region.x1 { sx1 + 1 } else { right1 };

        let mut left_diff = 0usize;
        let mut right_diff = 0usize;
        for y in region.y0..region.y1 {
            let dl = color_diff(grid.rgb(left1, y), rgb).max(color_diff(grid.rgb(left2, y), rgb));
            if dl >= 12 {
                left_diff += 1;
            }
            let dr = color_diff(grid.rgb(right1, y), rgb).max(color_diff(grid.rgb(right2, y), rgb));
            if dr >= 12 {
                right_diff += 1;
            }
        }

        let req_pct = if matches_bg { 45 } else { 55 };
        if left_diff * 100 >= rh * req_pct && right_diff * 100 >= rh * req_pct {
            valid.push((sx0, sx1, rgb));
        }
    }

    if !valid.is_empty() {
        let mut filtered = Vec::with_capacity(valid.len());
        let mut prev_end = region.x0;
        for (i, &(sx0, sx1, rgb)) in valid.iter().enumerate() {
            let next_start = if i + 1 < valid.len() {
                valid[i + 1].0
            } else {
                region.x1
            };
            let left_w = sx0.saturating_sub(prev_end);
            let right_w = next_start.saturating_sub(sx1);
            let min_adj = left_w.min(right_w);
            let matches_bg = scene_bg.is_some_and(|bg| color_diff(rgb, bg) <= 22);
            if min_adj >= min_child && (matches_bg || (sx1 - sx0) * 2 <= min_adj) {
                filtered.push((sx0, sx1, rgb));
                prev_end = sx1;
            }
        }
        return filtered;
    }

    valid
}

fn row_matches_bg(
    grid: &WorkGrid,
    x0: usize,
    x1: usize,
    y: usize,
    bg1: [u8; 3],
    bg2: Option<[u8; 3]>,
) -> bool {
    let rw = x1 - x0;
    if rw == 0 {
        return true;
    }
    let row = &grid.pixels[y * grid.w + x0..y * grid.w + x1];
    let mut hits = 0usize;
    for &p in row {
        let rgb = [p[0], p[1], p[2]];
        if color_diff(rgb, bg1) <= 14 || bg2.is_some_and(|b| color_diff(rgb, b) <= 14) {
            hits += 1;
        }
    }
    hits * 100 >= rw * 94
}

fn col_matches_bg(
    grid: &WorkGrid,
    y0: usize,
    y1: usize,
    x: usize,
    bg1: [u8; 3],
    bg2: Option<[u8; 3]>,
) -> bool {
    let rh = y1 - y0;
    if rh == 0 {
        return true;
    }
    let mut hits = 0usize;
    for y in y0..y1 {
        let rgb = grid.rgb(x, y);
        if color_diff(rgb, bg1) <= 14 || bg2.is_some_and(|b| color_diff(rgb, b) <= 14) {
            hits += 1;
        }
    }
    hits * 100 >= rh * 94
}

fn trim_uniform_margins(
    grid: &WorkGrid,
    mut r: Rect,
    gutter_rgb: [u8; 3],
    scene_bg: Option<[u8; 3]>,
) -> Rect {
    while r.y0 < r.y1 && row_matches_bg(grid, r.x0, r.x1, r.y0, gutter_rgb, scene_bg) {
        r.y0 += 1;
    }
    while r.y1 > r.y0 && row_matches_bg(grid, r.x0, r.x1, r.y1 - 1, gutter_rgb, scene_bg) {
        r.y1 -= 1;
    }
    while r.x0 < r.x1 && col_matches_bg(grid, r.y0, r.y1, r.x0, gutter_rgb, scene_bg) {
        r.x0 += 1;
    }
    while r.x1 > r.x0 && col_matches_bg(grid, r.y0, r.y1, r.x1 - 1, gutter_rgb, scene_bg) {
        r.x1 -= 1;
    }
    r
}
