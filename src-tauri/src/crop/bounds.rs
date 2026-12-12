//! Reject noise and refine the coarse boxes against full-resolution edges.
use super::*;

pub(super) fn full_res_limits(width: u32, height: u32) -> (u32, u64, u64) {
    let min_side = (width.min(height) / 70).clamp(10, 20);
    let full_area = (width as u64) * (height as u64);
    let min_area = (full_area / 3500).max(144);
    let max_area = (full_area * 48) / 100;
    (min_side, min_area, max_area)
}

pub(super) fn work_limits(grid: &WorkGrid) -> (usize, u64, u64) {
    let orig_w = (grid.w as u32).saturating_mul(grid.step);
    let orig_h = (grid.h as u32).saturating_mul(grid.step);
    let (full_min_side, full_min_area, _) = full_res_limits(orig_w, orig_h);
    let step = grid.step as usize;
    let min_side = ((full_min_side as usize) / step).max(3);
    let step2 = (grid.step as u64) * (grid.step as u64);
    let min_area = (full_min_area / step2).max(12);
    let work_full = (grid.w as u64) * (grid.h as u64);
    let max_area = (work_full * 48) / 100;
    (min_side, min_area, max_area)
}

pub(super) fn filter_and_validate_candidates(
    grid: &WorkGrid,
    raw: Vec<Candidate>,
) -> Vec<Candidate> {
    let (min_side, min_area, max_area) = work_limits(grid);

    let mut kept: Vec<Candidate> = raw
        .into_iter()
        .filter(|c| {
            let bw = c.rect.w();
            let bh = c.rect.h();
            let area = c.rect.area();
            if bw < min_side || bh < min_side || area < min_area || area > max_area {
                return false;
            }
            if (bw.max(bh) as u64) > (bw.min(bh) as u64) * 14 {
                return false;
            }
            if bw * 100 >= grid.w * 92 && bh * 100 >= grid.h * 85 {
                return false;
            }
            if c.fg_pixels * 100 < area * 4 {
                return false;
            }
            halo_is_isolated_and_contrasting(grid, c.rect)
        })
        .collect();

    if kept.is_empty() {
        return Vec::new();
    }

    // Deduplicate near-identical overlapping candidates.
    kept.sort_unstable_by_key(|c| std::cmp::Reverse(c.rect.area()));
    let mut deduped: Vec<Candidate> = Vec::with_capacity(kept.len());
    for cand in kept {
        let mut is_dup = false;
        for existing in &deduped {
            let inter = rect_intersection_area(cand.rect, existing.rect);
            if inter == 0 {
                continue;
            }
            let c_area = cand.rect.area();
            let e_area = existing.rect.area();
            let union_area = c_area + e_area - inter;
            if inter * 100 >= union_area * 78 {
                is_dup = true;
                break;
            }
            if inter * 100 >= c_area * 90 && e_area <= c_area * 2 {
                is_dup = true;
                break;
            }
        }
        if !is_dup {
            deduped.push(cand);
        }
    }

    // Bimodal clutter pruning: if many tiny stray specks accompany a few prominent objects,
    // prune specks far below the prominent object scale while preserving genuine UI controls.
    if deduped.len() > 14 {
        let ref_idx = 5.min(deduped.len() - 1);
        let ref_area = deduped[ref_idx].rect.area();
        deduped.retain(|c| c.rect.area() * 40 >= ref_area);
    }

    // Too many competing objects of comparable size indicates dense clutter/mosaic/noise.
    if deduped.is_empty() || deduped.len() > MAX_OUTPUT_OBJECTS {
        return Vec::new();
    }

    // Verify that the outside background is not overwhelmingly chaotic pixel noise.
    if outside_is_chaotic_noise(grid, &deduped) {
        return Vec::new();
    }

    deduped
}

fn rect_intersection_area(a: Rect, b: Rect) -> u64 {
    let iw = overlap_len(a.x0, a.x1, b.x0, b.x1) as u64;
    let ih = overlap_len(a.y0, a.y1, b.y0, b.y1) as u64;
    iw * ih
}

/// Checks that the 1-cell halo immediately outside `r` is tangentially smooth
/// (clean canvas or clean tight gutter, even 1 cell wide) and contrasts with `r`.
fn halo_is_isolated_and_contrasting(grid: &WorkGrid, r: Rect) -> bool {
    let mut smooth_pairs: u64 = 0;
    let mut total_pairs: u64 = 0;
    let mut contrast_hits: u64 = 0;
    let mut contrast_total: u64 = 0;

    if r.y0 > 0 {
        let hy = r.y0 - 1;
        let iy = r.y0;
        let mut prev = grid.rgb(r.x0, hy);
        for x in r.x0..r.x1 {
            let cur = grid.rgb(x, hy);
            if x > r.x0 {
                total_pairs += 1;
                if color_diff(prev, cur) <= 14 {
                    smooth_pairs += 1;
                }
            }
            prev = cur;
            contrast_total += 1;
            if color_diff(cur, grid.rgb(x, iy)) >= 10 {
                contrast_hits += 1;
            }
        }
    }

    if r.y1 < grid.h {
        let hy = r.y1;
        let iy = r.y1 - 1;
        let mut prev = grid.rgb(r.x0, hy);
        for x in r.x0..r.x1 {
            let cur = grid.rgb(x, hy);
            if x > r.x0 {
                total_pairs += 1;
                if color_diff(prev, cur) <= 14 {
                    smooth_pairs += 1;
                }
            }
            prev = cur;
            contrast_total += 1;
            if color_diff(cur, grid.rgb(x, iy)) >= 10 {
                contrast_hits += 1;
            }
        }
    }

    if r.x0 > 0 {
        let hx = r.x0 - 1;
        let ix = r.x0;
        let mut prev = grid.rgb(hx, r.y0);
        for y in r.y0..r.y1 {
            let cur = grid.rgb(hx, y);
            if y > r.y0 {
                total_pairs += 1;
                if color_diff(prev, cur) <= 14 {
                    smooth_pairs += 1;
                }
            }
            prev = cur;
            contrast_total += 1;
            if color_diff(cur, grid.rgb(ix, y)) >= 10 {
                contrast_hits += 1;
            }
        }
    }

    if r.x1 < grid.w {
        let hx = r.x1;
        let ix = r.x1 - 1;
        let mut prev = grid.rgb(hx, r.y0);
        for y in r.y0..r.y1 {
            let cur = grid.rgb(hx, y);
            if y > r.y0 {
                total_pairs += 1;
                if color_diff(prev, cur) <= 14 {
                    smooth_pairs += 1;
                }
            }
            prev = cur;
            contrast_total += 1;
            if color_diff(cur, grid.rgb(ix, y)) >= 10 {
                contrast_hits += 1;
            }
        }
    }

    if total_pairs == 0 || contrast_total == 0 {
        return false;
    }

    // Clean canvas or tight gutter yields ~0.85..1.00; busy pixel noise yields ~0.00..0.20.
    if smooth_pairs * 100 < total_pairs * 50 {
        return false;
    }
    // At least a modest fraction of boundary pixels (or interior for rounded shapes) must contrast.
    if contrast_hits * 100 >= contrast_total * 6 {
        return true;
    }

    // For circular/organic shapes whose bbox corners touch background, check interior contrast
    // against a halo sample color.
    let sample_bg = if r.y0 > 0 {
        grid.rgb((r.x0 + r.x1) / 2, r.y0 - 1)
    } else if r.y1 < grid.h {
        grid.rgb((r.x0 + r.x1) / 2, r.y1)
    } else if r.x0 > 0 {
        grid.rgb(r.x0 - 1, (r.y0 + r.y1) / 2)
    } else {
        grid.rgb(r.x1, (r.y0 + r.y1) / 2)
    };
    let sx = (r.w() / 8).max(1);
    let sy = (r.h() / 8).max(1);
    let mut y = r.y0;
    while y < r.y1 {
        let mut x = r.x0;
        while x < r.x1 {
            if color_diff(grid.rgb(x, y), sample_bg) >= 10 {
                return true;
            }
            x += sx;
        }
        y += sy;
    }
    false
}

fn outside_is_chaotic_noise(grid: &WorkGrid, cands: &[Candidate]) -> bool {
    let sx = (grid.w / 96).max(1);
    let sy = (grid.h / 64).max(1);
    let mut total_sampled: u64 = 0;
    let mut outside_total: u64 = 0;
    let mut outside_chaos: u64 = 0;
    let mut outside_flat: u64 = 0;

    let mut y = 0;
    while y < grid.h {
        let mut x = 0;
        while x < grid.w {
            total_sampled += 1;
            let inside = cands
                .iter()
                .any(|c| x >= c.rect.x0 && x < c.rect.x1 && y >= c.rect.y0 && y < c.rect.y1);
            if !inside {
                outside_total += 1;
                let g = grid.px(x, y)[3];
                if g >= 24 {
                    outside_chaos += 1;
                }
                if g <= 10 {
                    outside_flat += 1;
                }
            }
            x += sx;
        }
        y += sy;
    }

    outside_total * 10 >= total_sampled
        && outside_chaos * 100 > outside_total * 45
        && outside_flat * 100 < outside_total * 25
}

pub(super) fn refine_boxes_full_res(
    width: u32,
    height: u32,
    rgba: &[u8],
    step: u32,
    boxes: &mut [[u32; 4]],
) {
    let orig = boxes.to_vec();
    let stride = (width as usize) * 4;
    let half = (step / 2).max(1);

    let read_rgb = |x: u32, y: u32| -> [u8; 3] {
        let off = (y as usize) * stride + (x as usize) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2]]
    };

    let col_median = |x: u32, y0: u32, y1: u32| -> [u8; 3] {
        let span = (y1 - y0) as usize;
        let samples = span.clamp(1, 15);
        let mut rs = [0u8; 15];
        let mut gs = [0u8; 15];
        let mut bs = [0u8; 15];
        for i in 0..samples {
            let y = if samples == 1 {
                y0
            } else {
                y0 + ((i * (span - 1)) / (samples - 1)) as u32
            };
            let rgb = read_rgb(x, y);
            rs[i] = rgb[0];
            gs[i] = rgb[1];
            bs[i] = rgb[2];
        }
        [
            median_of_slice(&mut rs[..samples]),
            median_of_slice(&mut gs[..samples]),
            median_of_slice(&mut bs[..samples]),
        ]
    };

    let row_median = |y: u32, x0: u32, x1: u32| -> [u8; 3] {
        let span = (x1 - x0) as usize;
        let samples = span.clamp(1, 15);
        let mut rs = [0u8; 15];
        let mut gs = [0u8; 15];
        let mut bs = [0u8; 15];
        for i in 0..samples {
            let x = if samples == 1 {
                x0
            } else {
                x0 + ((i * (span - 1)) / (samples - 1)) as u32
            };
            let rgb = read_rgb(x, y);
            rs[i] = rgb[0];
            gs[i] = rgb[1];
            bs[i] = rgb[2];
        }
        [
            median_of_slice(&mut rs[..samples]),
            median_of_slice(&mut gs[..samples]),
            median_of_slice(&mut bs[..samples]),
        ]
    };

    let col_has_fg = |x: u32, y0: u32, y1: u32, bg: [u8; 3]| -> bool {
        let mut subtle = 0u32;
        for y in y0..y1 {
            let d = color_diff(read_rgb(x, y), bg);
            if d >= 15 {
                return true;
            }
            if d >= 10 {
                subtle += 1;
                if subtle >= 2 {
                    return true;
                }
            }
        }
        false
    };

    let row_has_fg = |y: u32, x0: u32, x1: u32, bg: [u8; 3]| -> bool {
        let mut subtle = 0u32;
        for x in x0..x1 {
            let d = color_diff(read_rgb(x, y), bg);
            if d >= 15 {
                return true;
            }
            if d >= 10 {
                subtle += 1;
                if subtle >= 2 {
                    return true;
                }
            }
        }
        false
    };

    for i in 0..orig.len() {
        let [l, t, r, b] = orig[i];
        if l >= r || t >= b {
            continue;
        }

        let mut clamp_l = l.saturating_sub(step);
        let mut clamp_t = t.saturating_sub(step);
        let mut clamp_r = r.saturating_add(step).min(width);
        let mut clamp_b = b.saturating_add(step).min(height);

        // Never expand across the midpoint of a tight gutter into a sibling box.
        for (j, &[ol, ot, or_, ob]) in orig.iter().enumerate() {
            if i == j {
                continue;
            }
            if t < ob && ot < b {
                if or_ <= l {
                    let mid = or_ + (l - or_) / 2;
                    if mid > clamp_l {
                        clamp_l = mid;
                    }
                }
                if r <= ol {
                    let mid = r + (ol - r) / 2;
                    if mid < clamp_r {
                        clamp_r = mid;
                    }
                }
            }
            if l < or_ && ol < r {
                if ob <= t {
                    let mid = ob + (t - ob) / 2;
                    if mid > clamp_t {
                        clamp_t = mid;
                    }
                }
                if b <= ot {
                    let mid = b + (ot - b) / 2;
                    if mid < clamp_b {
                        clamp_b = mid;
                    }
                }
            }
        }

        let mut new_l = l;
        if l > 0 {
            let hx = l.saturating_sub(half);
            let edge_bg = col_median(hx, t, b);
            if col_has_fg(l, t, b, edge_bg) {
                while new_l > clamp_l && col_has_fg(new_l - 1, t, b, edge_bg) {
                    new_l -= 1;
                }
            } else {
                let max_in = l.saturating_add(step).min(r.saturating_sub(1));
                while new_l < max_in && !col_has_fg(new_l, t, b, edge_bg) {
                    new_l += 1;
                }
            }
        }

        let mut new_r = r;
        if r < width {
            let hx = r.saturating_add(half).min(width - 1);
            let edge_bg = col_median(hx, t, b);
            if col_has_fg(r - 1, t, b, edge_bg) {
                while new_r < clamp_r && col_has_fg(new_r, t, b, edge_bg) {
                    new_r += 1;
                }
            } else {
                let min_in = r.saturating_sub(step).max(new_l + 1);
                while new_r > min_in && !col_has_fg(new_r - 1, t, b, edge_bg) {
                    new_r -= 1;
                }
            }
        }

        let mut new_t = t;
        if t > 0 {
            let hy = t.saturating_sub(half);
            let edge_bg = row_median(hy, new_l, new_r);
            if row_has_fg(t, new_l, new_r, edge_bg) {
                while new_t > clamp_t && row_has_fg(new_t - 1, new_l, new_r, edge_bg) {
                    new_t -= 1;
                }
            } else {
                let max_in = t.saturating_add(step).min(b.saturating_sub(1));
                while new_t < max_in && !row_has_fg(new_t, new_l, new_r, edge_bg) {
                    new_t += 1;
                }
            }
        }

        let mut new_b = b;
        if b < height {
            let hy = b.saturating_add(half).min(height - 1);
            let edge_bg = row_median(hy, new_l, new_r);
            if row_has_fg(b - 1, new_l, new_r, edge_bg) {
                while new_b < clamp_b && row_has_fg(new_b, new_l, new_r, edge_bg) {
                    new_b += 1;
                }
            } else {
                let min_in = b.saturating_sub(step).max(new_t + 1);
                while new_b > min_in && !row_has_fg(new_b - 1, new_l, new_r, edge_bg) {
                    new_b -= 1;
                }
            }
        }

        if new_l < new_r && new_t < new_b {
            boxes[i] = [new_l, new_t, new_r, new_b];
        }
    }
}
