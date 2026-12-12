//! Estimate local flat and gradient backgrounds using sampled colors.
use super::*;

pub(super) fn estimate_bg(
    grid: &WorkGrid,
    region: Rect,
    border_only: bool,
    scratch: &mut Scratch,
) -> BgEstimate {
    scratch.clear_hist();
    let rw = region.w();
    let rh = region.h();
    if rw == 0 || rh == 0 {
        return BgEstimate {
            rgb: [0, 0, 0],
            share: 0.0,
            spread: 0,
        };
    }

    let mut sampled: u64 = 0;
    if border_only {
        for x in region.x0..region.x1 {
            let p_top = grid.px(x, region.y0);
            if p_top[3] <= 10 {
                scratch.bump_hist(p_top);
            }
            sampled += 1;
            if rh > 1 {
                let p_bot = grid.px(x, region.y1 - 1);
                if p_bot[3] <= 10 {
                    scratch.bump_hist(p_bot);
                }
                sampled += 1;
            }
        }
        for y in (region.y0 + 1)..region.y1.saturating_sub(1) {
            let p_left = grid.px(region.x0, y);
            if p_left[3] <= 10 {
                scratch.bump_hist(p_left);
            }
            sampled += 1;
            if rw > 1 {
                let p_right = grid.px(region.x1 - 1, y);
                if p_right[3] <= 10 {
                    scratch.bump_hist(p_right);
                }
                sampled += 1;
            }
        }
    } else {
        for y in region.y0..region.y1 {
            let row = &grid.pixels[y * grid.w + region.x0..y * grid.w + region.x1];
            for &p in row {
                if p[3] <= 10 {
                    scratch.bump_hist(p);
                }
            }
        }
        sampled = (rw as u64) * (rh as u64);
    }

    let mut best_bin: usize = 0;
    let mut best_count: u32 = 0;
    for &idx in &scratch.touched {
        let c = scratch.hist[idx as usize];
        if c > best_count {
            best_count = c;
            best_bin = idx as usize;
        }
    }
    scratch.clear_hist();

    if best_count == 0 || sampled == 0 {
        return BgEstimate {
            rgb: [0, 0, 0],
            share: 0.0,
            spread: 0,
        };
    }

    // Refine inside the winning 5-bit bin using 2x2x2 (6-bit, width-4) sub-bins
    // so subtle pairs like #f0f0f0 vs #ffffff or #101010 vs #1c1c1c never blend.
    let br = best_bin >> 10;
    let bg = (best_bin >> 5) & 31;
    let bb = best_bin & 31;
    let mut sub_counts = [0u32; 8];
    let mut sub_sums = [[0u64; 3]; 8];

    let mut accumulate_bin = |p: [u8; 4]| {
        if p[3] <= 10
            && ((p[0] as usize) >> 3) == br
            && ((p[1] as usize) >> 3) == bg
            && ((p[2] as usize) >> 3) == bb
        {
            let sb = (((p[0] as usize >> 2) & 1) << 2)
                | (((p[1] as usize >> 2) & 1) << 1)
                | ((p[2] as usize >> 2) & 1);
            sub_counts[sb] += 1;
            sub_sums[sb][0] += p[0] as u64;
            sub_sums[sb][1] += p[1] as u64;
            sub_sums[sb][2] += p[2] as u64;
        }
    };

    if border_only {
        for x in region.x0..region.x1 {
            accumulate_bin(grid.px(x, region.y0));
            if rh > 1 {
                accumulate_bin(grid.px(x, region.y1 - 1));
            }
        }
        for y in (region.y0 + 1)..region.y1.saturating_sub(1) {
            accumulate_bin(grid.px(region.x0, y));
            if rw > 1 {
                accumulate_bin(grid.px(region.x1 - 1, y));
            }
        }
    } else {
        for y in region.y0..region.y1 {
            let row = &grid.pixels[y * grid.w + region.x0..y * grid.w + region.x1];
            for &p in row {
                accumulate_bin(p);
            }
        }
    }

    let mut best_sb = 0usize;
    for i in 1..8 {
        if sub_counts[i] > sub_counts[best_sb] {
            best_sb = i;
        }
    }
    let sc = sub_counts[best_sb].max(1) as u64;
    let seed_rgb = [
        (sub_sums[best_sb][0] / sc) as u8,
        (sub_sums[best_sb][1] / sc) as u8,
        (sub_sums[best_sb][2] / sc) as u8,
    ];

    // Exact mean & noise spread strictly within the background peak (diff <= 8),
    // preventing nearby subtle card fills (diff >= 10) from inflating spread.
    let mut sum_rgb = [0u64; 3];
    let mut peak_cnt: u64 = 0;
    let mut spread_sum: u64 = 0;
    let mut share_cnt: u64 = 0;

    let mut eval_px = |p: [u8; 4]| {
        let rgb = [p[0], p[1], p[2]];
        let d = color_diff(rgb, seed_rgb);
        if d <= 8 {
            sum_rgb[0] += p[0] as u64;
            sum_rgb[1] += p[1] as u64;
            sum_rgb[2] += p[2] as u64;
            peak_cnt += 1;
            spread_sum += d as u64;
            share_cnt += 1;
        }
    };

    if border_only {
        for x in region.x0..region.x1 {
            eval_px(grid.px(x, region.y0));
            if rh > 1 {
                eval_px(grid.px(x, region.y1 - 1));
            }
        }
        for y in (region.y0 + 1)..region.y1.saturating_sub(1) {
            eval_px(grid.px(region.x0, y));
            if rw > 1 {
                eval_px(grid.px(region.x1 - 1, y));
            }
        }
    } else {
        for y in region.y0..region.y1 {
            let row = &grid.pixels[y * grid.w + region.x0..y * grid.w + region.x1];
            for &p in row {
                eval_px(p);
            }
        }
    }

    let final_rgb = if peak_cnt == 0 {
        seed_rgb
    } else {
        sum_rgb
            .map(|value| value / peak_cnt.max(1))
            .map(|c| c as u8)
    };
    let spread = spread_sum.checked_div(peak_cnt).unwrap_or_default().min(8) as u8;

    BgEstimate {
        rgb: final_rgb,
        share: (share_cnt as f32) / (sampled as f32),
        spread,
    }
}

pub(super) fn median_of_slice(vals: &mut [u8]) -> u8 {
    vals.sort_unstable();
    vals[vals.len() / 2]
}

fn edge_median_rgb(
    grid: &WorkGrid,
    x0: usize,
    y0: usize,
    dx: usize,
    dy: usize,
    count: usize,
) -> Option<[u8; 3]> {
    let mut rs = [0u8; 31];
    let mut gs = [0u8; 31];
    let mut bs = [0u8; 31];
    let mut n = 0usize;
    let samples = count.min(31);
    if samples == 0 {
        return None;
    }
    for i in 0..samples {
        let t = if samples == 1 {
            0
        } else {
            (i * (count - 1)) / (samples - 1)
        };
        let p = grid.px(x0 + dx * t, y0 + dy * t);
        if p[3] <= 10 {
            rs[n] = p[0];
            gs[n] = p[1];
            bs[n] = p[2];
            n += 1;
        }
    }
    if n < samples / 2 || n == 0 {
        return None;
    }
    Some([
        median_of_slice(&mut rs[..n]),
        median_of_slice(&mut gs[..n]),
        median_of_slice(&mut bs[..n]),
    ])
}

pub(super) fn detect_linear_bg(grid: &WorkGrid, best_const_share: f32) -> Option<LinearPlane> {
    if grid.w < 16 || grid.h < 16 || best_const_share >= 0.88 {
        return None;
    }
    let top = edge_median_rgb(grid, 0, 0, 1, 0, grid.w)?;
    let bot = edge_median_rgb(grid, 0, grid.h - 1, 1, 0, grid.w)?;
    let left = edge_median_rgb(grid, 0, 0, 0, 1, grid.h)?;
    let right = edge_median_rgb(grid, grid.w - 1, 0, 0, 1, grid.h)?;

    let dv = color_diff(top, bot);
    let dh = color_diff(left, right);
    let max_drift = dv.max(dh);
    if !(10..=110).contains(&max_drift) {
        return None;
    }

    let center = [
        (top[0] as i32 + bot[0] as i32 + left[0] as i32 + right[0] as i32) / 4,
        (top[1] as i32 + bot[1] as i32 + left[1] as i32 + right[1] as i32) / 4,
        (top[2] as i32 + bot[2] as i32 + left[2] as i32 + right[2] as i32) / 4,
    ];
    let plane = LinearPlane {
        center,
        dx: [
            right[0] as i32 - left[0] as i32,
            right[1] as i32 - left[1] as i32,
            right[2] as i32 - left[2] as i32,
        ],
        dy: [
            bot[0] as i32 - top[0] as i32,
            bot[1] as i32 - top[1] as i32,
            bot[2] as i32 - top[2] as i32,
        ],
        denom_x: (2 * (grid.w - 1)) as i32,
        denom_y: (2 * (grid.h - 1)) as i32,
        w_minus_1: (grid.w - 1) as i32,
        h_minus_1: (grid.h - 1) as i32,
    };

    // Verify the linear plane genuinely explains both borders and interior
    // substantially better than any constant color.
    let mut border_total = 0u64;
    let mut border_hits = 0u64;
    let bx_step = (grid.w / 32).max(1);
    let mut x = 0;
    while x < grid.w {
        border_total += 2;
        if color_diff(grid.rgb(x, 0), plane.eval(x, 0)) <= 8 {
            border_hits += 1;
        }
        if color_diff(grid.rgb(x, grid.h - 1), plane.eval(x, grid.h - 1)) <= 8 {
            border_hits += 1;
        }
        x += bx_step;
    }
    let by_step = (grid.h / 32).max(1);
    let mut y = 0;
    while y < grid.h {
        border_total += 2;
        if color_diff(grid.rgb(0, y), plane.eval(0, y)) <= 8 {
            border_hits += 1;
        }
        if color_diff(grid.rgb(grid.w - 1, y), plane.eval(grid.w - 1, y)) <= 8 {
            border_hits += 1;
        }
        y += by_step;
    }
    if border_total == 0 || border_hits * 100 < border_total * 70 {
        return None;
    }

    let mut total = 0u64;
    let mut plane_hits = 0u64;
    let sx = (grid.w / 64).max(1);
    let sy = (grid.h / 64).max(1);
    let mut yy = 0;
    while yy < grid.h {
        let mut xx = 0;
        while xx < grid.w {
            total += 1;
            if color_diff(grid.rgb(xx, yy), plane.eval(xx, yy)) <= 8 {
                plane_hits += 1;
            }
            xx += sx;
        }
        yy += sy;
    }
    if total == 0 {
        return None;
    }
    let plane_share = (plane_hits as f32) / (total as f32);
    if plane_share >= 0.50 && plane_share >= best_const_share + 0.05 {
        Some(plane)
    } else {
        None
    }
}
