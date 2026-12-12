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
fn dense_text_keeps_the_padded_ink_fallback() {
    // Synthetic stem-and-bar glyphs give this page regular text rhythm
    // without relying on installed fonts or including a real document.
    for (paper, ink) in [
        ([252, 252, 252], [48, 54, 58]),
        ([21, 25, 30], [219, 224, 230]),
    ] {
        let mut c = Canvas::new(960, 640, paper);
        for row in 0..25 {
            let y = 16 + row * 24;
            for col in 0..(88 - row * 7 % 20) {
                if (col + row) % 7 == 0 {
                    continue;
                }
                let x = 24 + col * 10;
                let top = y + (col + row) % 3 * 2;
                c.fill_rect(x, top, x + 2, y + 14, ink);
                c.fill_rect(x, top, x + 7, top + 2, ink);
                c.fill_rect(x, y + 8, x + 6, y + 10, ink);
            }
        }
        let boxes = detect(c.w, c.h, &c.rgba);
        assert!(boxes.is_empty(), "unexpected page expansion: {boxes:?}");
    }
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

fn rendered_board(bytes: &[u8]) -> Canvas {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut rgb = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgb).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    let mut rgba = Vec::with_capacity(info.width as usize * info.height as usize * 4);
    for &[r, g, b] in rgb.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[r, g, b, 255]);
    }
    Canvas {
        w: info.width,
        h: info.height,
        rgba,
    }
}

#[test]
fn an_edit_to_a_wave_includes_the_rest_of_its_mark() {
    let grid = rendered_board(include_bytes!("../../../tests/fixtures/dark-grid.png"));
    let bounds = detect(grid.w, grid.h, &grid.rgba);
    // The lower wave is detached from the disk. A pen on either should
    // include the other but neither neighboring mark.
    let hits: Vec<_> = bounds
        .iter()
        .filter(|&&[l, t, r, b]| l <= 389 && r > 389 && t <= 449 && b > 449)
        .collect();
    assert_eq!(hits.len(), 1, "{bounds:?}");
    let [l, t, r, b] = *hits[0];
    assert!(
        (262..=332).contains(&l) && (257..=333).contains(&t) && (469..542).contains(&r) && b >= 460,
        "{bounds:?}"
    );
}

#[test]
fn six_logo_board_ignores_adjacent_drafts() {
    let grid = rendered_board(include_bytes!("../../../tests/fixtures/board.png"));
    let bounds = detect(grid.w, grid.h, &grid.rgba);
    for y in [300, 567] {
        for x in [184, 452, 719] {
            let cells: Vec<_> = bounds
                .iter()
                .filter(|&&[l, t, r, b]| l < x && r > x && t < y && b > y)
                .collect();
            assert_eq!(cells.len(), 1, "{bounds:?}");
            let [l, t, r, b] = *cells[0];
            assert!(l <= x - 75 && r >= x + 75 && t <= y - 55 && b >= y + 55);
            assert!(r - l <= 275 && b - t <= 275 && r <= 856, "{bounds:?}");
        }
    }
}

#[test]
fn an_arrow_at_a_compact_logo_does_not_select_the_entire_row() {
    let image = rendered_board(include_bytes!("../../../tests/fixtures/compact.png"));
    let boxes = detect(image.w, image.h, &image.rgba);
    let touched: Vec<_> = boxes
        .iter()
        .filter(|&&[l, t, r, b]| l <= 410 && r >= 410 && t <= 224 && b >= 224)
        .collect();
    assert_eq!(touched.len(), 1, "{boxes:?}");
    let [l, t, r, b] = *touched[0];
    assert!(l <= 297 && r >= 448 && t <= 210 && b >= 308, "{boxes:?}");
    assert!(l >= 245 && r < 500 && b < 385, "{boxes:?}");
}

#[test]
fn a_regular_board_can_be_a_small_part_of_a_large_desktop() {
    let image = rendered_board(include_bytes!("../../../tests/fixtures/compact.png"));
    let mut desktop = Canvas::new(3440, 1440, [241, 240, 233]);
    let (x, y) = (1233, 342);
    let stride = 4 * image.w as usize;
    for (i, row) in image.rgba.chunks_exact(stride).enumerate() {
        let start = 4 * (x + (y + i) * desktop.w as usize);
        desktop.rgba[start..start + stride].copy_from_slice(row);
    }
    let boxes = detect(desktop.w, desktop.h, &desktop.rgba);
    for row in [261, 481] {
        for col in [154, 375, 591] {
            let (cx, cy) = (x as u32 + col, y as u32 + row);
            let matched: Vec<_> = boxes
                .iter()
                .filter(|&&[l, t, r, b]| l <= cx && r >= cx && t <= cy && b >= cy)
                .collect();
            assert_eq!(matched.len(), 1, "{boxes:?}");
            let [l, t, r, b] = *matched[0];
            assert!(r - l < 255 && b - t < 250, "{boxes:?}");
        }
    }
}
