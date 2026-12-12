//! Label foreground regions, split large panels and join related fragments.
use super::*;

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

pub(super) fn segment_region(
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

    // Join overlapping and contained components.
    comps = merge_pass(comps, full_area, 0, |a, b| rects_overlap(a.rect, b.rect));

    // Combine adjacent letters and thin strokes.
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

    // A detached curve can sit just below a mark. Look for a short,
    // centered, partially filled piece. Dense adjacent cards stay separate.
    let max_v_limit = (grid.h / 35).max(4);
    comps = merge_pass(comps, full_area, 0, |a, b| {
        let (small, large) = if a.rect.h() < b.rect.h() {
            (a, b)
        } else {
            (b, a)
        };
        let (s, l) = (small.rect, large.rect);
        let centered = (s.x0 + s.x1).abs_diff(l.x0 + l.x1) <= l.w() / 5;
        // Resampling can split a stack of curved strokes into two or three
        // separate pieces, or make the lower one a pixel wider than the top.
        let stacked_curves =
            s.w() >= 3 * s.h() && l.w() >= 3 * l.h() && large.fg_pixels * 100 < l.area() * 80;
        if (s.h() * 2 <= l.h() || stacked_curves)
            && s.w() * 2 >= l.w()
            && s.w() * 10 <= l.w() * 11
            && centered
            && gap_y(s, l) <= (s.h() / 4).clamp(2, max_v_limit)
            && small.fg_pixels * 100 < s.area() * 80
        {
            return true;
        }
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

    // Newly joined fragments may overlap another component.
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
pub(super) fn overlap_len(a0: usize, a1: usize, b0: usize, b1: usize) -> usize {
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
