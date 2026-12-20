//! Rounded window corners.
//!
//! A window is blitted square, with its border drawn as four square strips.
//! Rather than teaching every blit path about a mask, the four corner squares
//! of the area the window will cover are saved first. Once the window is on,
//! each pixel there is recomposed from three layers:
//!
//! ```text
//!   outside the outer arc            -> what was under the window (saved)
//!   between the outer and inner arc  -> the border colour over what was under
//!   inside the inner arc             -> the window as blitted
//! ```
//!
//! The arcs are concentric: the inner one has the window's radius, the outer
//! one is a border-width larger. Both edges are anti-aliased by coverage.
//! Only the corner squares are touched, so the cost is a few hundred pixels
//! per window, and `clip` is honoured so a partial repaint never reads or
//! writes pixels it was not asked to redraw.

use crate::layout::Rect;

/// The pixels under a window's four corners, taken before it was drawn.
pub(super) struct Corners {
    /// Border plus window.
    outer: Rect,
    /// Outer arc radius (inner radius plus the border width).
    ro: i32,
    /// Window arc radius.
    ri: i32,
    /// `ro * ro` pixels per corner: top-left, top-right, bottom-left,
    /// bottom-right. Entries outside the buffer or the clip are unused.
    saved: [Vec<[u8; 4]>; 4],
}

/// Whether `(x, y)` is a pixel this frame may read and write.
fn usable(x: i32, y: i32, w: u32, h: u32, clip: &Rect) -> bool {
    x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h && clip.contains(x, y)
}

/// Top-left of corner `k`'s square and the arc centre (output pixels).
fn corner_geometry(outer: &Rect, ro: i32, k: usize) -> ((i32, i32), (f32, f32)) {
    let right = k & 1 == 1;
    let bottom = k & 2 == 2;
    let ox = if right {
        outer.x + outer.w as i32 - ro
    } else {
        outer.x
    };
    let oy = if bottom {
        outer.y + outer.h as i32 - ro
    } else {
        outer.y
    };
    let cx = ox as f32 + if right { 0.0 } else { ro as f32 };
    let cy = oy as f32 + if bottom { 0.0 } else { ro as f32 };
    ((ox, oy), (cx, cy))
}

/// Save the corner squares under `outer` (the window grown by its border
/// width `border`). `radius` is the window's own corner radius; `None` when
/// there is nothing to round (radius 0, or no room for it).
pub(super) fn save(
    back: &[u8],
    w: u32,
    h: u32,
    outer: Rect,
    radius: u32,
    border: u32,
    clip: Rect,
) -> Option<Corners> {
    // Both arcs must fit: the four outer squares may not overlap.
    let room = (outer.w.min(outer.h) / 2).saturating_sub(border) as i32;
    let ri = (radius as i32).min(room);
    if ri <= 0 {
        return None;
    }
    let ro = ri + border as i32;
    let side = ro as usize;
    let mut saved: [Vec<[u8; 4]>; 4] = Default::default();
    for (k, sv) in saved.iter_mut().enumerate() {
        let ((ox, oy), _) = corner_geometry(&outer, ro, k);
        sv.resize(side * side, [0; 4]);
        for ly in 0..ro {
            for lx in 0..ro {
                let (x, y) = (ox + lx, oy + ly);
                if usable(x, y, w, h, &clip) {
                    let i = (y as usize * w as usize + x as usize) * 4;
                    sv[ly as usize * side + lx as usize].copy_from_slice(&back[i..i + 4]);
                }
            }
        }
    }
    Some(Corners {
        outer,
        ro,
        ri,
        saved,
    })
}

/// Recompose the corner squares now that the window is drawn. `border_rgb` and
/// `border_alpha` are what the border strips were drawn with (alpha is below
/// 1.0 while the window fades in).
pub(super) fn apply(
    c: &Corners,
    back: &mut [u8],
    w: u32,
    h: u32,
    border_rgb: [u8; 4],
    border_alpha: f32,
    clip: Rect,
) {
    let side = c.ro as usize;
    let has_border = c.ro > c.ri;
    let a = (border_alpha.clamp(0.0, 1.0) * 256.0) as u32;
    // Pixels closer to the centre than this are inside both arcs: untouched.
    let inner_edge = c.ri as f32 - 0.5;
    for (k, sv) in c.saved.iter().enumerate() {
        let ((ox, oy), (cx, cy)) = corner_geometry(&c.outer, c.ro, k);
        for ly in 0..c.ro {
            for lx in 0..c.ro {
                let (x, y) = (ox + lx, oy + ly);
                if !usable(x, y, w, h, &clip) {
                    continue;
                }
                let (dx, dy) = (cx - x as f32 - 0.5, cy - y as f32 - 0.5);
                let d = (dx * dx + dy * dy).sqrt();
                if d <= inner_edge {
                    continue;
                }
                let co = (c.ro as f32 - d + 0.5).clamp(0.0, 1.0);
                let ci = (c.ri as f32 - d + 0.5).clamp(0.0, 1.0);
                let under = sv[ly as usize * side + lx as usize];
                let i = (y as usize * w as usize + x as usize) * 4;
                let mut out = [0u8; 4];
                for ch in 0..3 {
                    let cur = f32::from(back[i + ch]);
                    let ub = f32::from(under[ch]);
                    // The border over what was under, same blend as the strips.
                    let bordered = if has_border {
                        ((u32::from(border_rgb[ch]) * a + u32::from(under[ch]) * (256 - a)) >> 8)
                            as f32
                    } else {
                        cur
                    };
                    let shape = ci * cur + (1.0 - ci) * bordered;
                    out[ch] = (co * shape + (1.0 - co) * ub).round().clamp(0.0, 255.0) as u8;
                }
                out[3] = 255;
                back[i..i + 4].copy_from_slice(&out);
            }
        }
    }
}

/// Soft drop shadow behind a window whose border-inclusive rect is `outer`
/// (corner radius `radius`, border included). `blur` is the fall-off distance
/// in pixels, `alpha` scales the darkest value (about 0.5 of black right at
/// the edge), and the shadow sits a third of `blur` lower than the window, as
/// if lit from above. Pixels under the window are skipped: it covers them.
///
/// The shadow is an analytic rounded-rectangle distance falloff, so it costs
/// only the ring of pixels around the window, not a blur pass.
pub(super) fn draw_shadow(
    back: &mut [u8],
    w: u32,
    h: u32,
    outer: Rect,
    radius: u32,
    blur: u32,
    alpha: f32,
    clip: Rect,
) {
    if blur == 0 || alpha <= 0.0 || outer.w == 0 || outer.h == 0 {
        return;
    }
    let b = blur as i32;
    let dy = (blur / 3) as i32;
    let reach = Rect {
        x: outer.x - b,
        y: outer.y - b + dy,
        w: outer.w + 2 * blur,
        h: outer.h + 2 * blur,
    };
    let region = reach.intersect(&clip.clamp_to(w, h));
    if region.w == 0 || region.h == 0 {
        return;
    }
    let (rx1, ry1) = (region.x + region.w as i32, region.y + region.h as i32);
    let hw = outer.w as f32 / 2.0;
    let hh = outer.h as f32 / 2.0;
    let cx = outer.x as f32 + hw;
    let cy = (outer.y + dy) as f32 + hh;
    let rad = (radius as f32).min(hw.min(hh));
    let max_a = (0.5 * alpha.clamp(0.0, 1.0)) * 256.0;
    let ro = radius as i32;
    let (ox0, oy0) = (outer.x, outer.y);
    let (ox1, oy1) = (outer.x + outer.w as i32, outer.y + outer.h as i32);
    for y in region.y..ry1 {
        // Which x ranges of this row are not hidden under the window. The
        // window covers its whole rect except the corner squares' outer bits,
        // which the corner pass restores anyway, so only the straight middle
        // part of its rows is skipped.
        let in_rows = y >= oy0 && y < oy1;
        let in_cross = y >= oy0 + ro && y < oy1 - ro;
        let spans: [(i32, i32); 2] = if !in_rows {
            [(region.x, rx1), (0, 0)]
        } else if in_cross {
            [(region.x, ox0.min(rx1)), (ox1.max(region.x), rx1)]
        } else {
            [
                (region.x, (ox0 + ro).min(rx1)),
                ((ox1 - ro).max(region.x), rx1),
            ]
        };
        for (xa, xb) in spans {
            for x in xa..xb {
                let qx = (x as f32 + 0.5 - cx).abs() - (hw - rad);
                let qy = (y as f32 + 0.5 - cy).abs() - (hh - rad);
                let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0)
                    - rad;
                if d >= blur as f32 {
                    continue;
                }
                let t = (d / blur as f32).clamp(0.0, 1.0);
                let fall = (1.0 - t) * (1.0 - t);
                let a = (max_a * fall) as u32;
                if a == 0 {
                    continue;
                }
                let i = (y as usize * w as usize + x as usize) * 4;
                for ch in 0..3 {
                    back[i + ch] = ((u32::from(back[i + ch]) * (256 - a)) >> 8) as u8;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 64;
    const H: u32 = 64;
    const BG: [u8; 4] = [10, 20, 30, 255];
    const WIN: [u8; 4] = [200, 200, 200, 255];
    const BORDER: [u8; 4] = [255, 0, 0, 255];
    const FULL: Rect = Rect {
        x: 0,
        y: 0,
        w: W,
        h: H,
    };

    fn px(buf: &[u8], x: u32, y: u32) -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
    }

    fn fill(buf: &mut [u8], r: Rect, c: [u8; 4]) {
        for y in r.y..r.y + r.h as i32 {
            for x in r.x..r.x + r.w as i32 {
                let i = ((y as u32 * W + x as u32) * 4) as usize;
                buf[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    /// A 32x32 window at (16,16) with a 4px border, drawn square.
    fn scene(radius: u32) -> (Vec<u8>, Option<Corners>) {
        let mut buf = vec![0u8; (W * H * 4) as usize];
        fill(&mut buf, FULL, BG);
        let outer = Rect {
            x: 12,
            y: 12,
            w: 40,
            h: 40,
        };
        let saved = save(&buf, W, H, outer, radius, 4, FULL);
        fill(&mut buf, outer, BORDER);
        let inner = Rect {
            x: 16,
            y: 16,
            w: 32,
            h: 32,
        };
        fill(&mut buf, inner, WIN);
        (buf, saved)
    }

    #[test]
    fn the_outer_corner_shows_what_was_under_the_window() {
        let (mut buf, saved) = scene(8);
        apply(&saved.unwrap(), &mut buf, W, H, BORDER, 1.0, FULL);
        assert_eq!(px(&buf, 12, 12), BG);
        assert_eq!(px(&buf, 51, 51), BG);
        assert_eq!(px(&buf, 51, 12), BG);
        assert_eq!(px(&buf, 12, 51), BG);
    }

    #[test]
    fn the_window_corner_is_cut_back_to_the_border() {
        let (mut buf, saved) = scene(8);
        assert_eq!(px(&buf, 16, 16), WIN);
        apply(&saved.unwrap(), &mut buf, W, H, BORDER, 1.0, FULL);
        assert_eq!(px(&buf, 16, 16), BORDER);
    }

    #[test]
    fn edges_and_the_middle_are_left_alone() {
        let (mut buf, saved) = scene(8);
        apply(&saved.unwrap(), &mut buf, W, H, BORDER, 1.0, FULL);
        assert_eq!(px(&buf, 32, 32), WIN);
        assert_eq!(px(&buf, 32, 12), BORDER);
        assert_eq!(px(&buf, 12, 32), BORDER);
        assert_eq!(px(&buf, 32, 16), WIN);
    }

    #[test]
    fn the_arc_edge_is_anti_aliased() {
        let (mut buf, saved) = scene(8);
        apply(&saved.unwrap(), &mut buf, W, H, BORDER, 1.0, FULL);
        let mixed = (12..24).any(|x| {
            let p = px(&buf, x, 13);
            p != BG && p != BORDER && p != WIN
        });
        assert!(mixed, "expected at least one blended edge pixel");
    }

    #[test]
    fn a_shadow_darkens_around_the_window_and_not_under_it() {
        let mut buf = vec![0u8; (W * H * 4) as usize];
        fill(&mut buf, FULL, [200, 200, 200, 255]);
        let outer = Rect {
            x: 20,
            y: 20,
            w: 24,
            h: 24,
        };
        draw_shadow(&mut buf, W, H, outer, 8, 8, 1.0, FULL);
        // Under the straight middle of the window: untouched.
        assert_eq!(px(&buf, 32, 32), [200, 200, 200, 255]);
        // Just below the window, in the shadow: darker, but not black.
        let below = px(&buf, 32, 46)[0];
        assert!(below < 200 && below > 60, "{below}");
        // Far from it: untouched.
        assert_eq!(px(&buf, 2, 2), [200, 200, 200, 255]);
        // Fades with distance.
        assert!(px(&buf, 32, 50)[0] > below);
    }

    #[test]
    fn no_blur_or_no_alpha_draws_no_shadow() {
        let mut buf = vec![7u8; (W * H * 4) as usize];
        let before = buf.clone();
        let outer = Rect {
            x: 20,
            y: 20,
            w: 24,
            h: 24,
        };
        draw_shadow(&mut buf, W, H, outer, 8, 0, 1.0, FULL);
        draw_shadow(&mut buf, W, H, outer, 8, 8, 0.0, FULL);
        assert_eq!(buf, before);
    }

    #[test]
    fn zero_radius_or_no_room_rounds_nothing() {
        let (_, saved) = scene(0);
        assert!(saved.is_none());
        let buf = vec![0u8; (W * H * 4) as usize];
        let tiny = Rect {
            x: 0,
            y: 0,
            w: 4,
            h: 4,
        };
        assert!(save(&buf, W, H, tiny, 10, 4, FULL).is_none());
    }

    #[test]
    fn pixels_outside_the_clip_are_not_touched() {
        let (mut buf, saved) = scene(8);
        let clip = Rect {
            x: 30,
            y: 30,
            w: 8,
            h: 8,
        };
        let before = buf.clone();
        apply(&saved.unwrap(), &mut buf, W, H, BORDER, 1.0, clip);
        assert_eq!(buf, before);
    }

    #[test]
    fn a_window_hanging_off_the_screen_does_not_panic() {
        let mut buf = vec![0u8; (W * H * 4) as usize];
        fill(&mut buf, FULL, BG);
        let outer = Rect {
            x: -10,
            y: 40,
            w: 40,
            h: 40,
        };
        let saved = save(&buf, W, H, outer, 8, 4, FULL).unwrap();
        apply(&saved, &mut buf, W, H, BORDER, 1.0, FULL);
    }
}
