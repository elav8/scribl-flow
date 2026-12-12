//! Local object bounds for one frozen screen. No pixels survive this call.

mod background;
use background::{detect_linear_bg, estimate_bg, median_of_slice};
mod components;
use components::{overlap_len, segment_region};
mod gutters;
mod panels;
use gutters::split_by_gutters;
mod bounds;
use bounds::{filter_and_validate_candidates, full_res_limits, refine_boxes_full_res, work_limits};

#[cfg(test)]
mod tests;

const MAX_WORK_PIXELS: u64 = 550_000;
const MAX_WORK_DIM: u32 = 1024;
const HIST_LEN: usize = 32 * 32 * 32;
const MAX_RAW_COMPONENTS: usize = 6_000;
const MAX_GROUPING_COMPONENTS: usize = 1_500;
const MAX_OUTPUT_OBJECTS: usize = 32;

/// Detects a small set of plausible isolated visual objects (such as logos,
/// cards, panels, or UI controls) from an opaque RGBA framebuffer with tightly
/// packed rows.
///
/// Each returned element is `[left, top, right_exclusive, bottom_exclusive]` in
/// full-resolution pixel coordinates. Returns an empty `Vec` on malformed,
/// blank, noisy, or uncertain inputs.
pub fn detect(width: u32, height: u32, rgba: &[u8]) -> Vec<[u32; 4]> {
    if width < 16 || height < 16 {
        return Vec::new();
    }

    let expected_bytes = match usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|px| px.checked_mul(4))
    {
        Some(n) => n,
        None => return Vec::new(),
    };
    if rgba.len() != expected_bytes {
        return Vec::new();
    }

    let grid = WorkGrid::from_rgba(width, height, rgba);
    if grid.w < 8 || grid.h < 8 {
        return Vec::new();
    }

    let total_cells = (grid.w as u64) * (grid.h as u64);
    let mut flat_cells: u64 = 0;
    let mut chaos_cells: u64 = 0;
    for p in &grid.pixels {
        if p[3] <= 10 {
            flat_cells += 1;
        }
        if p[3] >= 24 {
            chaos_cells += 1;
        }
    }
    // Pure high-frequency pixel noise with virtually no smooth corridors or surfaces.
    if flat_cells * 1000 < total_cells * 3 && chaos_cells * 100 > total_cells * 70 {
        return Vec::new();
    }

    let mut scratch = Scratch::new();
    let full_rect = Rect {
        x0: 0,
        y0: 0,
        x1: grid.w,
        y1: grid.h,
    };

    let border_est = estimate_bg(&grid, full_rect, true, &mut scratch);
    let global_est = estimate_bg(&grid, full_rect, false, &mut scratch);
    let linear_bg = detect_linear_bg(&grid, global_est.share.max(border_est.share));

    let mut work_boxes: Vec<Candidate> = Vec::new();

    if let Some(plane) = linear_bg {
        let outcome = segment_region(&grid, full_rect, BgSpec::Linear(plane), 11, 0, &mut scratch);
        if !outcome.noisy {
            work_boxes = outcome.candidates;
        }
    } else if border_est.share < 0.30 && global_est.share < 0.30 {
        // Weak single-background confidence (e.g. edge-to-edge multi-colored cards
        // separated by tight light/dark gutters, or busy texture).
        let split = split_by_gutters(&grid, full_rect, None, 0);
        work_boxes = split
            .into_iter()
            .map(|r| Candidate::from_rect(r, r.area()))
            .collect();
    } else {
        let use_border_first = border_est.share >= 0.35;
        let (primary, alternate) = if use_border_first {
            (border_est, global_est)
        } else {
            (global_est, border_est)
        };

        let outcome = segment_region(
            &grid,
            full_rect,
            BgSpec::Constant(primary.rgb),
            primary.threshold(),
            0,
            &mut scratch,
        );

        let mut chosen = if outcome.noisy {
            Vec::new()
        } else {
            outcome.candidates
        };

        // Handle edge-to-edge identical-fill card grids separated by thin internal
        // dark/light gutter webs (0px outer margin).
        if outcome.saw_gutter_web {
            let gutter_rects = split_by_gutters(&grid, full_rect, None, 0);
            if gutter_rects.len() >= 2 && gutter_rects.len() <= 24 {
                let all_card_sized = gutter_rects
                    .iter()
                    .all(|r| r.area() * 100 <= total_cells * 25);
                if chosen.is_empty() || all_card_sized {
                    chosen = gutter_rects
                        .into_iter()
                        .map(|r| Candidate::from_rect(r, r.area()))
                        .collect();
                }
            }
        }

        // Try alternate background estimate if primary produced nothing.
        if chosen.is_empty()
            && alternate.share >= 0.25
            && color_diff(primary.rgb, alternate.rgb) > 12
        {
            let alt_outcome = segment_region(
                &grid,
                full_rect,
                BgSpec::Constant(alternate.rgb),
                alternate.threshold(),
                0,
                &mut scratch,
            );
            if !alt_outcome.noisy {
                chosen = alt_outcome.candidates;
            }
        }

        // Final fallback: direct gutter corridor splitting on the full image.
        if chosen.is_empty() {
            let split = split_by_gutters(&grid, full_rect, Some(primary.rgb), 0);
            if split.len() >= 2 {
                chosen = split
                    .into_iter()
                    .map(|r| Candidate::from_rect(r, r.area()))
                    .collect();
            }
        }

        work_boxes = chosen;
    }

    if work_boxes.is_empty() {
        return Vec::new();
    }

    let filtered = filter_and_validate_candidates(&grid, work_boxes);
    if filtered.is_empty() {
        return Vec::new();
    }

    let filtered = panels::separate(&grid, filtered, &mut scratch);
    let mut full_boxes: Vec<[u32; 4]> = filtered
        .into_iter()
        .map(|c| {
            let l = (c.rect.x0 as u32).saturating_mul(grid.step);
            let t = (c.rect.y0 as u32).saturating_mul(grid.step);
            let r = (c.rect.x1 as u32).saturating_mul(grid.step).min(width);
            let b = (c.rect.y1 as u32).saturating_mul(grid.step).min(height);
            [l, t, r, b]
        })
        .collect();

    if grid.step > 1 {
        refine_boxes_full_res(width, height, rgba, grid.step, &mut full_boxes);
    }

    let (min_side, min_area, max_area) = full_res_limits(width, height);
    full_boxes.retain(|&[l, t, r, b]| {
        if l >= r || t >= b || r > width || b > height {
            return false;
        }
        let bw = r - l;
        let bh = b - t;
        let area = (bw as u64) * (bh as u64);
        if bw < min_side || bh < min_side || area < min_area || area > max_area {
            return false;
        }
        let long_side = bw.max(bh) as u64;
        let short_side = bw.min(bh) as u64;
        if long_side > short_side * 14 {
            return false;
        }
        if (bw as u64) * 100 >= (width as u64) * 92 && (bh as u64) * 100 >= (height as u64) * 85 {
            return false;
        }
        true
    });

    full_boxes.sort_unstable_by(|a, b| {
        a[1].cmp(&b[1])
            .then(a[0].cmp(&b[0]))
            .then(a[3].cmp(&b[3]))
            .then(a[2].cmp(&b[2]))
    });
    full_boxes
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

impl Rect {
    #[inline(always)]
    fn w(self) -> usize {
        self.x1.saturating_sub(self.x0)
    }

    #[inline(always)]
    fn h(self) -> usize {
        self.y1.saturating_sub(self.y0)
    }

    #[inline(always)]
    fn area(self) -> u64 {
        (self.w() as u64) * (self.h() as u64)
    }
}

#[derive(Clone, Copy, Debug)]
struct Candidate {
    rect: Rect,
    fg_pixels: u64,
}

impl Candidate {
    #[inline(always)]
    fn from_rect(rect: Rect, fg_pixels: u64) -> Self {
        Self { rect, fg_pixels }
    }
}

struct WorkGrid {
    step: u32,
    w: usize,
    h: usize,
    /// Packed `[r, g, b, smooth_grad]` where `smooth_grad = min(h_grad, v_grad)`.
    pixels: Vec<[u8; 4]>,
}

impl WorkGrid {
    fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Self {
        let step = choose_step(width, height);
        let gw = (((width - 1) / step) + 1) as usize;
        let gh = (((height - 1) / step) + 1) as usize;
        let mut pixels = vec![[0u8; 4]; gw * gh];

        let stride_bytes = (width as usize) * 4;
        let step_usize = step as usize;
        let half = (step / 2) as usize;
        let w_max = (width - 1) as usize;
        let h_max = (height - 1) as usize;

        for gy in 0..gh {
            let sy = (gy * step_usize + half).min(h_max);
            let row_start = sy * stride_bytes;
            let row = &rgba[row_start..row_start + stride_bytes];
            let dst_row = &mut pixels[gy * gw..(gy + 1) * gw];
            if step == 1 {
                for (gx, dst) in dst_row.iter_mut().enumerate() {
                    let off = gx * 4;
                    dst[0] = row[off];
                    dst[1] = row[off + 1];
                    dst[2] = row[off + 2];
                }
            } else {
                let mut sx = half.min(w_max);
                for dst in dst_row.iter_mut() {
                    let off = sx * 4;
                    dst[0] = row[off];
                    dst[1] = row[off + 1];
                    dst[2] = row[off + 2];
                    sx = (sx + step_usize).min(w_max);
                }
            }
        }

        // Compute directional smoothness: min(h_grad, v_grad).
        // Preserves flatness on 1-cell tight gutters and 1-cell outer margins while
        // assigning high gradient to 2D texture/noise.
        if gw > 1 {
            for y in 0..gh {
                let row = &mut pixels[y * gw..(y + 1) * gw];
                let mut prev_d = 0u8;
                for x in 0..gw - 1 {
                    let d = color_diff_p(row[x], row[x + 1]);
                    row[x][3] = if x == 0 { d } else { prev_d.max(d) };
                    prev_d = d;
                }
                row[gw - 1][3] = prev_d;
            }
        }

        if gh > 1 {
            let mut prev_down = vec![0u8; gw];
            for y in 0..gh - 1 {
                let (top_part, bot_part) = pixels.split_at_mut((y + 1) * gw);
                let r0 = &mut top_part[y * gw..(y + 1) * gw];
                let r1 = &bot_part[..gw];
                for x in 0..gw {
                    let d = color_diff_p(r0[x], r1[x]);
                    let v_grad = if y == 0 { d } else { prev_down[x].max(d) };
                    r0[x][3] = r0[x][3].min(v_grad);
                    prev_down[x] = d;
                }
            }
            let last_row = &mut pixels[(gh - 1) * gw..gh * gw];
            for x in 0..gw {
                last_row[x][3] = last_row[x][3].min(prev_down[x]);
            }
        }

        Self {
            step,
            w: gw,
            h: gh,
            pixels,
        }
    }

    #[inline(always)]
    fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let p = self.pixels[y * self.w + x];
        [p[0], p[1], p[2]]
    }

    #[inline(always)]
    fn px(&self, x: usize, y: usize) -> [u8; 4] {
        self.pixels[y * self.w + x]
    }
}

struct Scratch {
    hist: Vec<u32>,
    touched: Vec<u16>,
    mask: Vec<u8>,
    labels: Vec<u32>,
    uf: Vec<u32>,
}

impl Scratch {
    fn new() -> Self {
        Self {
            hist: vec![0u32; HIST_LEN],
            touched: Vec::with_capacity(512),
            mask: Vec::new(),
            labels: Vec::new(),
            uf: Vec::new(),
        }
    }

    fn clear_hist(&mut self) {
        for &idx in &self.touched {
            self.hist[idx as usize] = 0;
        }
        self.touched.clear();
    }

    #[inline(always)]
    fn bump_hist(&mut self, p: [u8; 4]) {
        let bin =
            (((p[0] as usize) >> 3) << 10) | (((p[1] as usize) >> 3) << 5) | ((p[2] as usize) >> 3);
        let slot = &mut self.hist[bin];
        if *slot == 0 {
            self.touched.push(bin as u16);
        }
        *slot += 1;
    }
}

#[derive(Clone, Copy)]
struct BgEstimate {
    rgb: [u8; 3],
    share: f32,
    spread: u8,
}

impl BgEstimate {
    #[inline(always)]
    fn threshold(self) -> u8 {
        let t = 10u16 + (self.spread as u16) * 2;
        t.clamp(10, 26) as u8
    }
}

#[derive(Clone, Copy)]
struct LinearPlane {
    center: [i32; 3],
    dx: [i32; 3],
    dy: [i32; 3],
    denom_x: i32,
    denom_y: i32,
    w_minus_1: i32,
    h_minus_1: i32,
}

impl LinearPlane {
    #[inline(always)]
    fn eval(self, x: usize, y: usize) -> [u8; 3] {
        let fx = (x as i32) * 2 - self.w_minus_1;
        let fy = (y as i32) * 2 - self.h_minus_1;
        let r =
            (self.center[0] + (self.dx[0] * fx) / self.denom_x + (self.dy[0] * fy) / self.denom_y)
                .clamp(0, 255) as u8;
        let g =
            (self.center[1] + (self.dx[1] * fx) / self.denom_x + (self.dy[1] * fy) / self.denom_y)
                .clamp(0, 255) as u8;
        let b =
            (self.center[2] + (self.dx[2] * fx) / self.denom_x + (self.dy[2] * fy) / self.denom_y)
                .clamp(0, 255) as u8;
        [r, g, b]
    }
}

#[derive(Clone, Copy)]
enum BgSpec {
    Constant([u8; 3]),
    Linear(LinearPlane),
}

struct SegOutcome {
    candidates: Vec<Candidate>,
    saw_gutter_web: bool,
    noisy: bool,
}

impl SegOutcome {
    fn noisy() -> Self {
        Self {
            candidates: Vec::new(),
            saw_gutter_web: false,
            noisy: true,
        }
    }
}

fn choose_step(width: u32, height: u32) -> u32 {
    let min_by_dim = width.max(height).saturating_add(MAX_WORK_DIM - 1) / MAX_WORK_DIM;
    let mut step = min_by_dim.max(1);
    loop {
        let gw = ((width - 1) / step) + 1;
        let gh = ((height - 1) / step) + 1;
        if (gw as u64) * (gh as u64) <= MAX_WORK_PIXELS {
            return step;
        }
        step = step.saturating_add(1);
    }
}

#[inline(always)]
fn color_diff(a: [u8; 3], b: [u8; 3]) -> u8 {
    let dr = a[0].abs_diff(b[0]) as u16;
    let dg = a[1].abs_diff(b[1]) as u16;
    let db = a[2].abs_diff(b[2]) as u16;
    let max_c = dr.max(dg).max(db);
    let mean_c = (dr + dg + db) / 3;
    ((max_c + mean_c) >> 1) as u8
}

#[inline(always)]
fn color_diff_p(a: [u8; 4], b: [u8; 4]) -> u8 {
    color_diff([a[0], a[1], a[2]], [b[0], b[1], b[2]])
}
