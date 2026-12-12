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

fn estimate_bg(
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

fn median_of_slice(vals: &mut [u8]) -> u8 {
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

fn detect_linear_bg(grid: &WorkGrid, best_const_share: f32) -> Option<LinearPlane> {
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

#[inline(always)]
fn uf_find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        let gp = parent[parent[x as usize] as usize];
        parent[x as usize] = gp;
        x = gp;
    }
    x
}

#[inline(always)]
fn uf_union(parent: &mut [u32], a: u32, b: u32) -> u32 {
    let ra = uf_find(parent, a);
    let rb = uf_find(parent, b);
    if ra == rb {
        ra
    } else if ra < rb {
        parent[rb as usize] = ra;
        ra
    } else {
        parent[ra as usize] = rb;
        rb
    }
}

fn segment_region(
    grid: &WorkGrid,
    region: Rect,
    bg: BgSpec,
    thresh: u8,
    depth: u8,
    scratch: &mut Scratch,
) -> SegOutcome {
    let rw = region.w();
    let rh = region.h();
    if rw < 4 || rh < 4 {
        return SegOutcome {
            candidates: Vec::new(),
            saw_gutter_web: false,
            noisy: false,
        };
    }

    let n = rw * rh;
    scratch.mask.clear();
    scratch.mask.resize(n, 0);

    match bg {
        BgSpec::Constant(bg_rgb) => {
            for ly in 0..rh {
                let src_row = &grid.pixels
                    [(region.y0 + ly) * grid.w + region.x0..(region.y0 + ly) * grid.w + region.x1];
                let dst_row = &mut scratch.mask[ly * rw..(ly + 1) * rw];
                for lx in 0..rw {
                    let p = src_row[lx];
                    if color_diff([p[0], p[1], p[2]], bg_rgb) >= thresh {
                        dst_row[lx] = 1;
                    }
                }
            }
        }
        BgSpec::Linear(plane) => {
            for ly in 0..rh {
                let gy = region.y0 + ly;
                let src_row = &grid.pixels[gy * grid.w + region.x0..gy * grid.w + region.x1];
                let dst_row = &mut scratch.mask[ly * rw..(ly + 1) * rw];
                for lx in 0..rw {
                    let p = src_row[lx];
                    let expected = plane.eval(region.x0 + lx, gy);
                    if color_diff([p[0], p[1], p[2]], expected) >= thresh {
                        dst_row[lx] = 1;
                    }
                }
            }
        }
    }

    // Two-pass 8-connected component labeling with union-find.
    scratch.labels.clear();
    scratch.labels.resize(n, 0);
    scratch.uf.clear();
    scratch.uf.push(0);

    for ly in 0..rh {
        let row_off = ly * rw;
        for lx in 0..rw {
            let idx = row_off + lx;
            if scratch.mask[idx] == 0 {
                continue;
            }

            let mut best = 0u32;
            if ly > 0 {
                let prev_row = row_off - rw;
                if lx > 0 {
                    let l = scratch.labels[prev_row + lx - 1];
                    if l != 0 {
                        best = l;
                    }
                }
                let l = scratch.labels[prev_row + lx];
                if l != 0 {
                    best = if best == 0 {
                        l
                    } else {
                        uf_union(&mut scratch.uf, best, l)
                    };
                }
                if lx + 1 < rw {
                    let l = scratch.labels[prev_row + lx + 1];
                    if l != 0 {
                        best = if best == 0 {
                            l
                        } else {
                            uf_union(&mut scratch.uf, best, l)
                        };
                    }
                }
            }
            if lx > 0 {
                let l = scratch.labels[idx - 1];
                if l != 0 {
                    best = if best == 0 {
                        l
                    } else {
                        uf_union(&mut scratch.uf, best, l)
                    };
                }
            }

            if best == 0 {
                let new_lbl = scratch.uf.len() as u32;
                scratch.uf.push(new_lbl);
                scratch.labels[idx] = new_lbl;
            } else {
                scratch.labels[idx] = best;
            }
        }
    }

    let uf_len = scratch.uf.len();
    if uf_len <= 1 {
        return SegOutcome {
            candidates: Vec::new(),
            saw_gutter_web: false,
            noisy: false,
        };
    }

    let mut root_to_comp = vec![u32::MAX; uf_len];
    let mut raw_comps: Vec<Candidate> = Vec::new();
    for (i, mapped) in root_to_comp.iter_mut().enumerate().skip(1) {
        let r = uf_find(&mut scratch.uf, i as u32);
        scratch.uf[i] = r;
        if r as usize == i {
            *mapped = raw_comps.len() as u32;
            raw_comps.push(Candidate {
                rect: Rect {
                    x0: usize::MAX,
                    y0: usize::MAX,
                    x1: 0,
                    y1: 0,
                },
                fg_pixels: 0,
            });
            if raw_comps.len() > MAX_RAW_COMPONENTS {
                return SegOutcome::noisy();
            }
        }
    }

    for ly in 0..rh {
        let row_off = ly * rw;
        let gy = region.y0 + ly;
        for lx in 0..rw {
            let lbl = scratch.labels[row_off + lx];
            if lbl != 0 {
                let root = scratch.uf[lbl as usize] as usize;
                let cid = root_to_comp[root] as usize;
                let c = &mut raw_comps[cid];
                let gx = region.x0 + lx;
                if gx < c.rect.x0 {
                    c.rect.x0 = gx;
                }
                if gy < c.rect.y0 {
                    c.rect.y0 = gy;
                }
                if gx + 1 > c.rect.x1 {
                    c.rect.x1 = gx + 1;
                }
                if gy + 1 > c.rect.y1 {
                    c.rect.y1 = gy + 1;
                }
                c.fg_pixels += 1;
            }
        }
    }

    // Separate oversized frames/webs and large container panels BEFORE grouping
    // so screen-wide borders or gutter webs never swallow interior objects.
    let full_area = (grid.w as u64) * (grid.h as u64);
    let region_area = region.area();

    let mut normal_comps: Vec<Candidate> = Vec::new();
    let mut decompose_queue: Vec<(Candidate, bool)> = Vec::new(); // (comp, must_replace)
    let mut saw_gutter_web = false;

    for c in raw_comps {
        if c.fg_pixels == 0 || c.rect.x0 >= c.rect.x1 || c.rect.y0 >= c.rect.y1 {
            continue;
        }
        let c_area = c.rect.area();
        let spans_full = c.rect.w() * 100 >= grid.w * 92 && c.rect.h() * 100 >= grid.h * 85;
        let oversized_global = c_area * 100 > full_area * 48 || spans_full;
        let oversized_parent = depth > 0 && c_area * 100 > region_area * 75;
        let is_oversized = oversized_global || oversized_parent;
        let is_filled = c.fg_pixels * 100 >= c_area * 22;

        if is_oversized {
            if is_filled {
                if depth < 2 {
                    decompose_queue.push((c, true));
                }
            } else if depth == 0 && (c_area * 100 > full_area * 55 || spans_full) {
                saw_gutter_web = true;
            }
        } else if depth < 2
            && is_filled
            && c_area * 100 > full_area * 26
            && c.rect.w() >= 20
            && c.rect.h() >= 20
        {
            decompose_queue.push((c, false));
        } else {
            normal_comps.push(c);
        }
    }

    // Drop single-pixel dust if component count is large.
    if normal_comps.len() > 1_200 {
        normal_comps.retain(|c| c.fg_pixels >= 2);
    }
    if normal_comps.len() > MAX_GROUPING_COMPONENTS {
        return SegOutcome::noisy();
    }

    let mut candidates = group_fragments(grid, normal_comps);

    // Recursively inspect large panels or merged grids.
    for (panel, must_replace) in decompose_queue {
        let mut children = decompose_panel(grid, panel.rect, depth, scratch);
        if children.len() >= 2 {
            candidates.append(&mut children);
        } else if !must_replace {
            candidates.push(panel);
        } else if children.len() == 1 {
            // Rescue a single valid object inside an overly large discarded container.
            let only = children[0];
            if only.rect.area() * 100 <= full_area * 48 {
                candidates.push(only);
            }
        }
    }

    SegOutcome {
        candidates,
        saw_gutter_web,
        noisy: false,
    }
}

fn decompose_panel(
    grid: &WorkGrid,
    panel_rect: Rect,
    depth: u8,
    scratch: &mut Scratch,
) -> Vec<Candidate> {
    if panel_rect.w() < 12 || panel_rect.h() < 12 {
        return Vec::new();
    }

    // Try A: Interior CCL against the panel's own dominant interior surface.
    let inset = if panel_rect.w() >= 8 && panel_rect.h() >= 8 {
        Rect {
            x0: panel_rect.x0 + 1,
            y0: panel_rect.y0 + 1,
            x1: panel_rect.x1 - 1,
            y1: panel_rect.y1 - 1,
        }
    } else {
        panel_rect
    };

    let inner_border = estimate_bg(grid, inset, true, scratch);
    let inner_global = estimate_bg(grid, inset, false, scratch);
    let inner_bg = if inner_border.share >= 0.35 {
        inner_border
    } else {
        inner_global
    };

    if inner_bg.share >= 0.25 {
        let outcome = segment_region(
            grid,
            inset,
            BgSpec::Constant(inner_bg.rgb),
            inner_bg.threshold(),
            depth + 1,
            scratch,
        );
        if !outcome.noisy {
            let valid = quick_filter_plausible(grid, outcome.candidates);
            if valid.len() >= 2 && valid.len() <= 24 {
                return valid;
            }
            if valid.len() == 1 {
                // Keep as potential rescue if the enclosing container was overly large.
                let gutter_children = split_by_gutters(grid, panel_rect, None, 0);
                if gutter_children.len() >= 2 && gutter_children.len() <= 24 {
                    return gutter_children
                        .into_iter()
                        .map(|r| Candidate::from_rect(r, r.area()))
                        .collect();
                }
                return valid;
            }
        }
    }

    // Try B: Uniform gutter valley splitting (handles merged tight-gutter card grids
    // or multi-colored panels without a single dominant interior background).
    let gutter_children = split_by_gutters(grid, panel_rect, None, 0);
    if gutter_children.len() >= 2 && gutter_children.len() <= 24 {
        return gutter_children
            .into_iter()
            .map(|r| Candidate::from_rect(r, r.area()))
            .collect();
    }

    Vec::new()
}

fn quick_filter_plausible(grid: &WorkGrid, comps: Vec<Candidate>) -> Vec<Candidate> {
    let (min_side, min_area, max_area) = work_limits(grid);
    comps
        .into_iter()
        .filter(|c| {
            let bw = c.rect.w();
            let bh = c.rect.h();
            let area = c.rect.area();
            bw >= min_side
                && bh >= min_side
                && area >= min_area
                && area <= max_area
                && (bw.max(bh) as u64) <= (bw.min(bh) as u64) * 14
                && c.fg_pixels * 100 >= area * 4
        })
        .collect()
}

fn group_fragments(grid: &WorkGrid, mut comps: Vec<Candidate>) -> Vec<Candidate> {
    if comps.len() <= 1 {
        return comps;
    }

    let full_area = (grid.w as u64) * (grid.h as u64);
    let min_solid_side = (grid.w.min(grid.h) / 28).max(8);

    // Pass G1: Merge overlapping or contained bounding boxes (100% gutter-safe).
    comps = merge_pass(comps, full_area, 0, |a, b| rects_overlap(a.rect, b.rect));

    // Pass G2a: Horizontal fragment merge (wordmark letters, thin adjacent logo strokes).
    let max_h_limit = (grid.w / 60).max(4);
    comps = merge_pass(comps, full_area, max_h_limit, |a, b| {
        if is_solid_object(a, min_solid_side) && is_solid_object(b, min_solid_side) {
            return false;
        }
        let dx = gap_x(a.rect, b.rect);
        if dx == 0 && rects_overlap(a.rect, b.rect) {
            return true;
        }
        let v_ov = overlap_len(a.rect.y0, a.rect.y1, b.rect.y0, b.rect.y1);
        let min_h = a.rect.h().min(b.rect.h());
        let max_h = a.rect.h().max(b.rect.h());
        if v_ov * 100 < min_h * 45 || max_h > min_h * 3 {
            return false;
        }
        let allowed = (min_h / 2).clamp(2, max_h_limit);
        dx <= allowed
    });

    // Pass G2b: Tight vertical fragment attach (e.g. a thin wordmark beneath a logo icon
    // or stacked thin bars of one icon). Never merges two solid cards/controls.
    let max_v_limit = (grid.h / 35).max(4);
    comps = merge_pass(comps, full_area, 0, |a, b| {
        if is_solid_object(a, min_solid_side) && is_solid_object(b, min_solid_side) {
            return false;
        }
        if rects_overlap(a.rect, b.rect) {
            return true;
        }
        let h_ov = overlap_len(a.rect.x0, a.rect.x1, b.rect.x0, b.rect.x1);
        let min_w = a.rect.w().min(b.rect.w());
        if h_ov * 100 < min_w * 45 {
            return false;
        }
        let dy = gap_y(a.rect, b.rect);
        let min_h = a.rect.h().min(b.rect.h());
        let max_h = a.rect.h().max(b.rect.h());

        let thin_caption = min_h < min_solid_side && min_h * 3 <= max_h;
        let stacked_thin_bars = max_h <= 8 && a.rect.w().abs_diff(b.rect.w()) <= min_w / 2;
        if !thin_caption && !stacked_thin_bars {
            return false;
        }
        let allowed = if stacked_thin_bars {
            min_h.clamp(2, 6)
        } else {
            min_h.clamp(2, max_v_limit)
        };
        dy <= allowed
    });

    // Final Pass G1 cleanup in case G2 created overlapping bounding boxes.
    merge_pass(comps, full_area, 0, |a, b| rects_overlap(a.rect, b.rect))
}

#[inline(always)]
fn is_solid_object(c: Candidate, min_solid_side: usize) -> bool {
    let area = c.rect.area().max(1);
    c.rect.w() >= min_solid_side && c.rect.h() >= min_solid_side && c.fg_pixels * 100 >= area * 40
}

#[inline(always)]
fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

#[inline(always)]
fn gap_x(a: Rect, b: Rect) -> usize {
    if a.x1 <= b.x0 {
        b.x0 - a.x1
    } else {
        a.x0.saturating_sub(b.x1)
    }
}

#[inline(always)]
fn gap_y(a: Rect, b: Rect) -> usize {
    if a.y1 <= b.y0 {
        b.y0 - a.y1
    } else {
        a.y0.saturating_sub(b.y1)
    }
}

#[inline(always)]
fn overlap_len(a0: usize, a1: usize, b0: usize, b1: usize) -> usize {
    a1.min(b1).saturating_sub(a0.max(b0))
}

#[inline(always)]
fn rect_union(a: Rect, b: Rect) -> Rect {
    Rect {
        x0: a.x0.min(b.x0),
        y0: a.y0.min(b.y0),
        x1: a.x1.max(b.x1),
        y1: a.y1.max(b.y1),
    }
}

fn merge_pass<F>(
    mut comps: Vec<Candidate>,
    full_area: u64,
    max_x_gap: usize,
    should_merge: F,
) -> Vec<Candidate>
where
    F: Fn(Candidate, Candidate) -> bool,
{
    let n = comps.len();
    if n <= 1 {
        return comps;
    }

    comps.sort_unstable_by_key(|c| (c.rect.x0, c.rect.y0));
    let mut parent: Vec<u32> = (0..n as u32).collect();

    for (i, &a) in comps.iter().enumerate() {
        let limit_x = a.rect.x1.saturating_add(max_x_gap);
        for (j, &b) in comps.iter().enumerate().skip(i + 1) {
            if b.rect.x0 > limit_x {
                break;
            }
            if !should_merge(a, b) {
                continue;
            }
            let u = rect_union(a.rect, b.rect);
            let u_area = u.area();
            if u_area * 100 > full_area * 48 {
                continue;
            }
            let combined_area = a.rect.area() + b.rect.area();
            if u_area * 100 > full_area * 25 && u_area > combined_area * 3 {
                continue;
            }
            uf_union(&mut parent, i as u32, j as u32);
        }
    }

    let mut groups: Vec<Option<Candidate>> = vec![None; n];
    for (i, comp) in comps.into_iter().enumerate() {
        let r = uf_find(&mut parent, i as u32) as usize;
        match &mut groups[r] {
            Some(acc) => {
                acc.rect = rect_union(acc.rect, comp.rect);
                acc.fg_pixels += comp.fg_pixels;
            }
            None => {
                groups[r] = Some(comp);
            }
        }
    }

    groups.into_iter().flatten().collect()
}

fn split_by_gutters(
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

fn full_res_limits(width: u32, height: u32) -> (u32, u64, u64) {
    let min_side = (width.min(height) / 70).clamp(10, 20);
    let full_area = (width as u64) * (height as u64);
    let min_area = (full_area / 3500).max(144);
    let max_area = (full_area * 48) / 100;
    (min_side, min_area, max_area)
}

fn work_limits(grid: &WorkGrid) -> (usize, u64, u64) {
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

fn filter_and_validate_candidates(grid: &WorkGrid, raw: Vec<Candidate>) -> Vec<Candidate> {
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

fn refine_boxes_full_res(width: u32, height: u32, rgba: &[u8], step: u32, boxes: &mut [[u32; 4]]) {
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

#[cfg(test)]
mod tests {
    use super::detect;

    struct Canvas {
        w: u32,
        h: u32,
        rgba: Vec<u8>,
    }

    impl Canvas {
        fn new(w: u32, h: u32, bg: [u8; 3]) -> Self {
            let mut rgba = vec![255u8; (w as usize) * (h as usize) * 4];
            for px in rgba.as_chunks_mut::<4>().0 {
                px[0] = bg[0];
                px[1] = bg[1];
                px[2] = bg[2];
                px[3] = 255;
            }
            Self { w, h, rgba }
        }

        fn fill_gradient_v(&mut self, top: [u8; 3], bot: [u8; 3]) {
            let denom = (self.h.saturating_sub(1)).max(1) as i32;
            for y in 0..self.h {
                let t = y as i32;
                let r = (top[0] as i32 + ((bot[0] as i32 - top[0] as i32) * t) / denom) as u8;
                let g = (top[1] as i32 + ((bot[1] as i32 - top[1] as i32) * t) / denom) as u8;
                let b = (top[2] as i32 + ((bot[2] as i32 - top[2] as i32) * t) / denom) as u8;
                let row_start = (y as usize) * (self.w as usize) * 4;
                for x in 0..self.w as usize {
                    let off = row_start + x * 4;
                    self.rgba[off] = r;
                    self.rgba[off + 1] = g;
                    self.rgba[off + 2] = b;
                    self.rgba[off + 3] = 255;
                }
            }
        }

        fn fill_rect(&mut self, l: u32, t: u32, r: u32, b: u32, c: [u8; 3]) {
            let x0 = l.min(self.w);
            let x1 = r.min(self.w);
            let y0 = t.min(self.h);
            let y1 = b.min(self.h);
            for y in y0..y1 {
                let row_start = (y as usize) * (self.w as usize) * 4;
                for x in x0..x1 {
                    let off = row_start + (x as usize) * 4;
                    self.rgba[off] = c[0];
                    self.rgba[off + 1] = c[1];
                    self.rgba[off + 2] = c[2];
                    self.rgba[off + 3] = 255;
                }
            }
        }

        fn draw_ring(&mut self, cx: u32, cy: u32, r_outer: u32, r_inner: u32, c: [u8; 3]) {
            let ro2 = (r_outer as i64) * (r_outer as i64);
            let ri2 = (r_inner as i64) * (r_inner as i64);
            let x0 = cx.saturating_sub(r_outer);
            let x1 = (cx + r_outer + 1).min(self.w);
            let y0 = cy.saturating_sub(r_outer);
            let y1 = (cy + r_outer + 1).min(self.h);
            for y in y0..y1 {
                let dy = (y as i64) - (cy as i64);
                let row_start = (y as usize) * (self.w as usize) * 4;
                for x in x0..x1 {
                    let dx = (x as i64) - (cx as i64);
                    let d2 = dx * dx + dy * dy;
                    if d2 <= ro2 && d2 >= ri2 {
                        let off = row_start + (x as usize) * 4;
                        self.rgba[off] = c[0];
                        self.rgba[off + 1] = c[1];
                        self.rgba[off + 2] = c[2];
                    }
                }
            }
        }

        fn draw_logo_inside(&mut self, card: [u32; 4], accent: [u8; 3], secondary: [u8; 3]) {
            let cw = card[2] - card[0];
            let ch = card[3] - card[1];
            let cx = card[0] + cw / 2;
            let cy = card[1] + (ch * 44) / 100;
            let rad = (cw.min(ch) * 24) / 100;
            self.draw_ring(cx, cy, rad, rad / 2, accent);
            let inner = (rad / 3).max(2);
            self.fill_rect(
                cx.saturating_sub(inner),
                cy.saturating_sub(inner),
                cx + inner,
                cy + inner,
                secondary,
            );
            let bar_w = (cw * 44) / 100;
            let bar_h = (ch / 16).max(4);
            let bar_y = card[1] + (ch * 74) / 100;
            self.fill_rect(
                cx.saturating_sub(bar_w / 2),
                bar_y,
                cx + bar_w / 2,
                bar_y + bar_h,
                secondary,
            );
        }
    }

    fn box_iou(a: [u32; 4], b: [u32; 4]) -> f64 {
        let il = a[0].max(b[0]);
        let it = a[1].max(b[1]);
        let ir = a[2].min(b[2]);
        let ib = a[3].min(b[3]);
        if il >= ir || it >= ib {
            return 0.0;
        }
        let inter = ((ir - il) as f64) * ((ib - it) as f64);
        let aa = ((a[2] - a[0]) as f64) * ((a[3] - a[1]) as f64);
        let ba = ((b[2] - b[0]) as f64) * ((b[3] - b[1]) as f64);
        inter / (aa + ba - inter)
    }

    fn assert_boxes_match(detected: &[[u32; 4]], expected: &[[u32; 4]], min_iou: f64) {
        assert_eq!(
            detected.len(),
            expected.len(),
            "expected {} boxes, got {}: {:?}",
            expected.len(),
            detected.len(),
            detected
        );
        let mut used = vec![false; detected.len()];
        for &exp in expected {
            let mut best_idx = None;
            let mut best_iou = 0.0;
            for (i, &det) in detected.iter().enumerate() {
                if !used[i] {
                    let iou = box_iou(det, exp);
                    if iou > best_iou {
                        best_iou = iou;
                        best_idx = Some(i);
                    }
                }
            }
            assert!(
                best_iou >= min_iou,
                "expected box {:?} not matched (best IoU {:.3}); detected = {:?}",
                exp,
                best_iou,
                detected
            );
            used[best_idx.unwrap()] = true;
        }
    }

    fn assert_valid_bounds(boxes: &[[u32; 4]], w: u32, h: u32) {
        for &[l, t, r, b] in boxes {
            assert!(
                l < r && r <= w,
                "invalid x bounds [{}, {}) for w={}",
                l,
                r,
                w
            );
            assert!(
                t < b && b <= h,
                "invalid y bounds [{}, {}) for h={}",
                t,
                b,
                h
            );
        }
    }

    #[test]
    fn test_malformed_and_degenerate_inputs() {
        assert!(detect(0, 0, &[]).is_empty());
        assert!(detect(0, 100, &[]).is_empty());
        assert!(detect(100, 0, &[]).is_empty());
        assert!(detect(0, 0, &[255; 16]).is_empty());
        assert!(detect(u32::MAX, u32::MAX, &[]).is_empty());
        assert!(detect(1 << 20, 1 << 20, &[255; 64]).is_empty());

        // Truncated and oversized RGBA buffers.
        let valid_buf = vec![240u8; 64 * 64 * 4];
        assert!(detect(64, 64, &valid_buf[..valid_buf.len() - 1]).is_empty());
        assert!(detect(64, 64, &valid_buf[..valid_buf.len() / 2]).is_empty());
        let mut extra = valid_buf.clone();
        extra.extend_from_slice(&[255, 255, 255, 255]);
        assert!(detect(64, 64, &extra).is_empty());

        // Tiny valid buffers and extreme aspect ratios.
        assert!(detect(1, 1, &[128, 128, 128, 255]).is_empty());
        assert!(detect(8, 8, &vec![200u8; 8 * 8 * 4]).is_empty());
        assert!(detect(2000, 4, &vec![200u8; 2000 * 4 * 4]).is_empty());
        assert!(detect(4, 2000, &vec![200u8; 4 * 2000 * 4]).is_empty());

        // Blank solid light and dark frames.
        let blank_light = Canvas::new(400, 300, [250, 250, 252]);
        assert!(detect(blank_light.w, blank_light.h, &blank_light.rgba).is_empty());
        let blank_dark = Canvas::new(400, 300, [16, 18, 22]);
        assert!(detect(blank_dark.w, blank_dark.h, &blank_dark.rgba).is_empty());
    }

    #[test]
    fn test_light_background_six_logo_grid_in_cards_with_clutter() {
        let mut c = Canvas::new(900, 600, [238, 240, 243]);
        let accents = [
            [225, 65, 55],
            [40, 120, 235],
            [30, 165, 110],
            [230, 150, 25],
            [140, 70, 220],
            [20, 160, 190],
        ];
        let mut expected = Vec::new();
        for row in 0..2u32 {
            for col in 0..3u32 {
                let l = 60 + col * (240 + 30);
                let t = 65 + row * (220 + 30);
                let card = [l, t, l + 240, t + 220];
                c.fill_rect(card[0], card[1], card[2], card[3], [255, 255, 255]);
                let idx = (row * 3 + col) as usize;
                c.draw_logo_inside(card, accents[idx], [40, 46, 58]);
                expected.push(card);
            }
        }
        // Scatter small clutter specks in margins that must be discarded.
        for i in 0..15u32 {
            let x = 10 + i * 58;
            c.fill_rect(x, 12, x + 3, 15, [80, 84, 92]);
            c.fill_rect(x, 580, x + 4, 584, [80, 84, 92]);
        }

        let boxes = detect(c.w, c.h, &c.rgba);
        assert_valid_bounds(&boxes, c.w, c.h);
        assert_boxes_match(&boxes, &expected, 0.95);
    }

    #[test]
    fn test_dark_background_six_logo_grid_in_cards() {
        // 2x3 vertical grid with subtle dark-on-dark card elevation (#1f232b on #101216).
        let mut c = Canvas::new(720, 900, [16, 18, 22]);
        let accents = [
            [70, 200, 255],
            [255, 185, 65],
            [255, 95, 120],
            [110, 230, 140],
            [185, 125, 255],
            [95, 225, 210],
        ];
        let mut expected = Vec::new();
        for row in 0..3u32 {
            for col in 0..2u32 {
                let l = 68 + col * (280 + 24);
                let t = 66 + row * (240 + 24);
                let card = [l, t, l + 280, t + 240];
                c.fill_rect(card[0], card[1], card[2], card[3], [31, 35, 43]);
                let idx = (row * 2 + col) as usize;
                c.draw_logo_inside(card, accents[idx], [230, 236, 244]);
                expected.push(card);
            }
        }

        let boxes = detect(c.w, c.h, &c.rgba);
        assert_valid_bounds(&boxes, c.w, c.h);
        assert_boxes_match(&boxes, &expected, 0.95);
    }

    #[test]
    fn test_tight_light_and_dark_gutters() {
        // A: 4px tight light gutters separating 6 dark cards.
        let mut light_gutter = Canvas::new(1200, 800, [255, 255, 255]);
        let mut expected_a = Vec::new();
        for row in 0..2u32 {
            for col in 0..3u32 {
                let l = 56 + col * (360 + 4);
                let t = 38 + row * (360 + 4);
                let card = [l, t, l + 360, t + 360];
                light_gutter.fill_rect(card[0], card[1], card[2], card[3], [34, 38, 46]);
                light_gutter.draw_logo_inside(card, [90, 200, 255], [240, 244, 250]);
                expected_a.push(card);
            }
        }
        let boxes_a = detect(light_gutter.w, light_gutter.h, &light_gutter.rgba);
        assert_valid_bounds(&boxes_a, light_gutter.w, light_gutter.h);
        assert_boxes_match(&boxes_a, &expected_a, 0.96);

        // B: 4px tight dark gutters separating 6 light cards.
        let mut dark_gutter = Canvas::new(1200, 800, [16, 18, 22]);
        let mut expected_b = Vec::new();
        for row in 0..2u32 {
            for col in 0..3u32 {
                let l = 56 + col * (360 + 4);
                let t = 38 + row * (360 + 4);
                let card = [l, t, l + 360, t + 360];
                dark_gutter.fill_rect(card[0], card[1], card[2], card[3], [248, 249, 251]);
                dark_gutter.draw_logo_inside(card, [220, 70, 60], [36, 40, 50]);
                expected_b.push(card);
            }
        }
        let boxes_b = detect(dark_gutter.w, dark_gutter.h, &dark_gutter.rgba);
        assert_valid_bounds(&boxes_b, dark_gutter.w, dark_gutter.h);
        assert_boxes_match(&boxes_b, &expected_b, 0.96);

        // C: Edge-to-edge 6 differently-colored cards (0px outer margin),
        // separated ONLY by 4px internal light or dark gutters.
        let card_fills = [
            [43, 76, 126],
            [126, 63, 43],
            [43, 126, 92],
            [108, 43, 126],
            [126, 107, 43],
            [43, 107, 126],
        ];
        for &gutter_rgb in &[[255, 255, 255], [13, 15, 18]] {
            let mut edge = Canvas::new(1200, 800, gutter_rgb);
            let xs = [(0, 398), (402, 798), (802, 1200)];
            let ys = [(0, 398), (402, 800)];
            let mut expected_c = Vec::new();
            for (ry, &(t, b)) in ys.iter().enumerate() {
                for (cx, &(l, r)) in xs.iter().enumerate() {
                    let card = [l, t, r, b];
                    edge.fill_rect(l, t, r, b, card_fills[ry * 3 + cx]);
                    edge.draw_logo_inside(card, [245, 245, 245], [220, 230, 240]);
                    expected_c.push(card);
                }
            }
            let boxes_c = detect(edge.w, edge.h, &edge.rgba);
            assert_valid_bounds(&boxes_c, edge.w, edge.h);
            assert_boxes_match(&boxes_c, &expected_c, 0.95);
        }
    }

    #[test]
    fn test_logos_within_large_panel_plus_sidebar_and_controls() {
        let mut c = Canvas::new(1280, 720, [20, 23, 29]);

        // Left sidebar panel (13.9% of screen).
        let sidebar = [20, 40, 220, 680];
        c.fill_rect(sidebar[0], sidebar[1], sidebar[2], sidebar[3], [32, 37, 48]);
        c.fill_rect(40, 80, 180, 96, [64, 72, 88]);
        c.fill_rect(40, 120, 160, 136, [64, 72, 88]);

        // Oversized white content window (>50% screen) holding 6 isolated logos.
        c.fill_rect(250, 40, 1060, 680, [255, 255, 255]);
        let mut expected = vec![sidebar];
        let colors = [
            [220, 60, 60],
            [45, 115, 225],
            [35, 160, 100],
            [225, 145, 30],
            [135, 65, 210],
            [25, 155, 185],
        ];
        for row in 0..2u32 {
            for col in 0..3u32 {
                let l = 310 + col * 245;
                let t = 110 + row * 280;
                let logo = [l, t, l + 160, t + 160];
                let idx = (row * 3 + col) as usize;
                c.fill_rect(logo[0], logo[1], logo[2], logo[3], colors[idx]);
                c.fill_rect(
                    logo[0] + 30,
                    logo[1] + 30,
                    logo[2] - 30,
                    logo[3] - 30,
                    [255, 255, 255],
                );
                c.fill_rect(
                    logo[0] + 55,
                    logo[1] + 55,
                    logo[2] - 55,
                    logo[3] - 55,
                    colors[idx],
                );
                expected.push(logo);
            }
        }

        // Two isolated UI control buttons on the right.
        let btn1 = [1090, 80, 1250, 140];
        let btn2 = [1090, 170, 1250, 230];
        c.fill_rect(btn1[0], btn1[1], btn1[2], btn1[3], [59, 130, 246]);
        c.fill_rect(btn2[0], btn2[1], btn2[2], btn2[3], [46, 54, 68]);
        expected.push(btn1);
        expected.push(btn2);

        let boxes = detect(c.w, c.h, &c.rgba);
        assert_valid_bounds(&boxes, c.w, c.h);
        assert_boxes_match(&boxes, &expected, 0.92);
    }

    #[test]
    fn test_multi_part_staggered_logos_on_gradient_background() {
        let mut c = Canvas::new(800, 500, [240, 240, 240]);
        c.fill_gradient_v([248, 249, 252], [220, 226, 236]);

        let draw_multipart = |c: &mut Canvas, x: u32, y: u32, accent: [u8; 3]| -> [u32; 4] {
            // Outer hollow frame + inner shape (nested) + 4 separate wordmark letters below.
            c.fill_rect(x, y, x + 120, y + 12, accent);
            c.fill_rect(x, y + 88, x + 120, y + 100, accent);
            c.fill_rect(x, y, x + 12, y + 100, accent);
            c.fill_rect(x + 108, y, x + 120, y + 100, accent);
            c.fill_rect(x + 36, y + 26, x + 84, y + 74, [230, 75, 65]);
            for k in 0..4u32 {
                let lx = x + 22 + k * 19;
                c.fill_rect(lx, y + 109, lx + 14, y + 122, [34, 38, 48]);
            }
            [x, y, x + 120, y + 122]
        };

        let expected = vec![
            draw_multipart(&mut c, 70, 55, [45, 110, 220]),
            draw_multipart(&mut c, 340, 200, [30, 155, 105]),
            draw_multipart(&mut c, 590, 80, [130, 65, 205]),
        ];

        let boxes = detect(c.w, c.h, &c.rgba);
        assert_valid_bounds(&boxes, c.w, c.h);
        assert_boxes_match(&boxes, &expected, 0.90);
    }

    #[test]
    fn test_busy_noise_clutter_and_oversized_fallback_empty() {
        // A: Deterministic pseudo-random pixel static.
        let w = 400u32;
        let h = 300u32;
        let mut noise = vec![255u8; (w as usize) * (h as usize) * 4];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        for px in noise.as_chunks_mut::<4>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            px[0] = (state & 0xFF) as u8;
            px[1] = ((state >> 8) & 0xFF) as u8;
            px[2] = ((state >> 16) & 0xFF) as u8;
            px[3] = 255;
        }
        assert!(
            detect(w, h, &noise).is_empty(),
            "random pixel static must return empty"
        );

        // B: High-frequency checkerboard.
        let mut checker = vec![255u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let v = if ((x / 2) ^ (y / 2)) & 1 == 0 {
                    20
                } else {
                    235
                };
                let off = ((y * w + x) as usize) * 4;
                checker[off] = v;
                checker[off + 1] = v;
                checker[off + 2] = v;
                checker[off + 3] = 255;
            }
        }
        assert!(
            detect(w, h, &checker).is_empty(),
            "checkerboard noise must return empty"
        );

        // C: Dense competing clutter (96 separated squares filling the canvas).
        let mut confetti = Canvas::new(640, 480, [245, 245, 248]);
        for row in 0..8u32 {
            for col in 0..12u32 {
                let x = 20 + col * 50;
                let y = 20 + row * 56;
                confetti.fill_rect(x, y, x + 22, y + 22, [45, 65, 110]);
            }
        }
        assert!(
            detect(confetti.w, confetti.h, &confetti.rgba).is_empty(),
            "dense competing clutter must fall back to empty"
        );

        // D: Single overly large uniform panel (>75% of screen) with no sub-objects.
        let mut huge = Canvas::new(600, 400, [240, 242, 245]);
        huge.fill_rect(30, 20, 570, 380, [40, 46, 60]);
        assert!(
            detect(huge.w, huge.h, &huge.rgba).is_empty(),
            "overly large featureless component must be discarded"
        );
    }

    #[test]
    fn test_4k_six_card_grid_tight_non_aligned_gutters() {
        let mut c = Canvas::new(3840, 2160, [18, 20, 26]);
        let accents = [
            [235, 70, 60],
            [50, 130, 245],
            [35, 175, 115],
            [240, 160, 30],
            [155, 80, 235],
            [25, 175, 205],
        ];
        // Non-multiple-of-4 coordinates with tight 4px gutters at 4K.
        let mut expected = Vec::new();
        for row in 0..2u32 {
            for col in 0..3u32 {
                let l = 125 + col * (1194 + 4);
                let t = 113 + row * (965 + 4);
                let card = [l, t, l + 1194, t + 965];
                c.fill_rect(card[0], card[1], card[2], card[3], [255, 255, 255]);
                let idx = (row * 3 + col) as usize;
                c.draw_logo_inside(card, accents[idx], [32, 36, 46]);
                expected.push(card);
            }
        }

        let boxes = detect(c.w, c.h, &c.rgba);
        assert_valid_bounds(&boxes, c.w, c.h);
        assert_boxes_match(&boxes, &expected, 0.99);

        // Verify full-resolution edge refinement landed within 2px on every edge.
        let mut sorted_exp = expected;
        sorted_exp.sort_unstable_by(|a, b| a[1].cmp(&b[1]).then(a[0].cmp(&b[0])));
        for (det, exp) in boxes.iter().zip(sorted_exp.iter()) {
            for k in 0..4 {
                assert!(
                    det[k].abs_diff(exp[k]) <= 2,
                    "edge {} drifted: got {:?}, expected {:?}",
                    k,
                    det,
                    exp
                );
            }
        }
    }
}
