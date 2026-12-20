//! Drives the display's hardware cursor from the compositor thread.
//!
//! See `output::hwcursor` for why. This side decides *what* the cursor looks
//! like (client cursor surface, the built-in arrow, or hidden) and *where* it
//! is, and falls back to drawing it in the frame whenever the hardware cannot
//! take the image or reports an error (`State::hw_cursor_on` is false then,
//! and `composite_one_monitor` paints it as before).

use super::*;
use crate::output::hwcursor::Sprite;

/// Rebuild the built-in arrow as premultiplied RGBA. Opaque white fill with a
/// black outline, hotspot at the tip, same shape the software path draws.
fn arrow_sprite() -> (Vec<u8>, u32, u32) {
    let h = ARROW.len();
    let w = ARROW[0].len();
    let mut px = vec![0u8; w * h * 4];
    for (y, row) in ARROW.iter().enumerate() {
        for (x, &ch) in row.iter().enumerate() {
            let c = match ch {
                b'#' => 255u8,
                b'.' => 0u8,
                _ => continue,
            };
            let i = (y * w + x) * 4;
            px[i..i + 4].copy_from_slice(&[c, c, c, 255]);
        }
    }
    (px, w as u32, h as u32)
}

/// Bring the hardware cursor in line with the current image and pointer.
/// Cheap when nothing changed (two integer compares), so it is called from
/// the pointer-motion path and at the top of every composite.
pub(super) fn sync(state: &mut State) {
    let Some(hw) = state.hw_cursor.clone() else {
        return;
    };

    if state.hw_cursor_gen != state.cursor_gen {
        state.hw_image_ok = upload(state, &hw);
        state.hw_cursor_gen = state.cursor_gen;
        state.hw_last = None;
    }

    let ok = if state.hw_image_ok {
        let idx = active_monitor_idx(state);
        let (px, py) = state.monitors.get(idx).map_or((0, 0), |m| {
            (m.pointer_pos.0 as i32, m.pointer_pos.1 as i32)
        });
        let target = (idx, px, py);
        // After a failed update `hw_cursor_on` is false, so it is retried on
        // every call until the hardware takes it again.
        if state.hw_last == Some(target) && state.hw_cursor_on && !hw.needs_apply() {
            true
        } else {
            let ok = hw.update(Some(idx), px, py);
            state.hw_last = ok.then_some(target);
            ok
        }
    } else {
        if state.hw_cursor_on {
            // The image no longer fits the plane: hide it before software
            // takes over.
            let _ = hw.update(None, 0, 0);
            state.hw_last = None;
        }
        false
    };

    if ok != state.hw_cursor_on {
        state.hw_cursor_on = ok;
        // Either the software cursor must be erased from the frame, or it
        // must be drawn into it again.
        mark_dirty_full(state);
    }
}

/// Upload the current cursor image. `true` if the hardware now shows it (a
/// hidden cursor counts: nothing to draw either way).
fn upload(state: &State, hw: &crate::output::hwcursor::HwCursor) -> bool {
    match &state.cursor_status {
        CursorImageStatus::Hidden => hw.set_image(None),
        CursorImageStatus::Named(_) => {
            let (px, w, h) = arrow_sprite();
            hw.set_image(Some(Sprite {
                rgba: &px,
                w,
                h,
                hot: (0, 0),
            }))
        }
        CursorImageStatus::Surface(cs) => {
            let Some(sb) = state.surface_buffers.get(&cs.id()) else {
                return false;
            };
            // A cursor with subsurfaces cannot be one plane image.
            let mut subs = false;
            with_surface_tree_downward(
                cs,
                (),
                |_, _, ()| TraversalAction::DoChildren(()),
                |s, _, ()| subs |= s != cs,
                |_, _, ()| true,
            );
            if subs {
                return false;
            }
            let hotspot = with_states(cs, |s| {
                s.data_map
                    .get::<std::sync::Mutex<CursorImageAttributes>>()
                    .map(|m| m.lock().unwrap().hotspot)
                    .unwrap_or_default()
            });
            hw.set_image(Some(Sprite {
                rgba: &sb.rgba,
                w: sb.w,
                h: sb.h,
                hot: (hotspot.x, hotspot.y),
            }))
        }
    }
}
