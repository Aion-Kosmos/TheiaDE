//! Window overview (mango-style grid) of EVERY window on the monitor, across
//! all its workspaces. `Monitor::overview` holds the selected entry index
//! (into `entries`, ordered by workspace) while it is open; picking a window
//! on another workspace switches to it. Windows keep their real size — thumbnails
//! are a render-time downscale, so nothing is reconfigured and toggling it
//! never resizes a client. Modal: the keyboard and pointer belong to the
//! overview until it closes.

use super::*;

/// Outer margin around the whole grid, in output pixels.
const MARGIN: i32 = 48;
/// Padding inside each grid cell around its thumbnail.
const CELL_PAD: i32 = 20;

/// (columns, rows) of the smallest near-square grid that holds `n` windows.
pub(super) fn grid_dims(n: usize) -> (usize, usize) {
    if n == 0 {
        return (0, 0);
    }
    let cols = (n as f64).sqrt().ceil() as usize;
    (cols, n.div_ceil(cols))
}

/// One cell per window inside `area`; a short last row is centred.
pub(super) fn cells(n: usize, area: Rect) -> Vec<Rect> {
    let (cols, rows) = grid_dims(n);
    if n == 0 {
        return Vec::new();
    }
    let iw = (area.w as i32 - 2 * MARGIN).max(cols as i32);
    let ih = (area.h as i32 - 2 * MARGIN).max(rows as i32);
    let (cw, ch) = (iw / cols as i32, ih / rows as i32);
    let last_row_items = n - (rows - 1) * cols;
    (0..n)
        .map(|i| {
            let (col, row) = ((i % cols) as i32, (i / cols) as i32);
            let shift = if row as usize == rows - 1 {
                (cols - last_row_items) as i32 * cw / 2
            } else {
                0
            };
            Rect {
                x: area.x + MARGIN + col * cw + shift,
                y: area.y + MARGIN + row * ch,
                w: cw as u32,
                h: ch as u32,
            }
        })
        .collect()
}

/// A `src_w` x `src_h` window scaled down to fit `cell` (never upscaled),
/// centred in it.
pub(super) fn fit(src_w: u32, src_h: u32, cell: Rect) -> Rect {
    let aw = (cell.w as i32 - 2 * CELL_PAD).max(1) as f64;
    let ah = (cell.h as i32 - 2 * CELL_PAD).max(1) as f64;
    let s = (aw / f64::from(src_w.max(1)))
        .min(ah / f64::from(src_h.max(1)))
        .min(1.0);
    let dw = ((f64::from(src_w) * s).round() as u32).max(1);
    let dh = ((f64::from(src_h) * s).round() as u32).max(1);
    Rect {
        x: cell.x + (cell.w as i32 - dw as i32) / 2,
        y: cell.y + (cell.h as i32 - dh as i32) / 2,
        w: dw,
        h: dh,
    }
}

/// One window in the overview.
pub(super) struct Entry {
    /// Index into `State::toplevels`.
    pub tl: usize,
    pub ws: u8,
    /// Size to render the window at before shrinking it.
    pub size: (u32, u32),
    pub surf: Option<WlSurface>,
}

/// Every live window on monitor `idx`, grouped by workspace (toplevel order
/// within one). Windows on the active workspace use their tiled size; the
/// others have no tile, so they use their own window-geometry size.
pub(super) fn entries(
    toplevels: &[super::types::Window],
    idx: usize,
    active_ws: u8,
    layout_rects: &[Rect],
    cache: &HashMap<ObjectId, SurfaceBuf>,
    out_size: (u32, u32),
) -> Vec<Entry> {
    let mut live = 0usize;
    let mut v: Vec<Entry> = Vec::new();
    for (tl, t) in toplevels
        .iter()
        .enumerate()
        .filter(|(_, t)| t.alive() && t.monitor == idx)
    {
        let surf = t.wl_surface();
        let tiled = if t.workspace == active_ws {
            live += 1;
            layout_rects.get(live - 1).map(|r| (r.w, r.h))
        } else {
            None
        };
        let size = tiled
            .or_else(|| surf.as_ref().and_then(|s| natural_size(s, cache)))
            .unwrap_or(out_size);
        v.push(Entry {
            tl,
            ws: t.workspace,
            size,
            surf,
        });
    }
    v.sort_by_key(|e| e.ws);
    v
}

fn natural_size(surf: &WlSurface, cache: &HashMap<ObjectId, SurfaceBuf>) -> Option<(u32, u32)> {
    let geo = with_states(surf, |s| {
        s.cached_state
            .get::<SurfaceCachedState>()
            .current()
            .geometry
    });
    geo.map(|g| (g.size.w.max(1) as u32, g.size.h.max(1) as u32))
        .or_else(|| cache.get(&surf.id()).map(|b| (b.w, b.h)))
}

fn entries_of(state: &State, idx: usize) -> Vec<Entry> {
    let m = &state.monitors[idx];
    entries(
        &state.toplevels,
        idx,
        m.active_workspace,
        &m.layout_rects,
        &state.surface_buffers,
        (m.output_w, m.output_h),
    )
}

/// Thumbnail rects for monitor `idx`, same order as `entries`.
pub(super) fn thumbs(state: &State, idx: usize) -> Vec<Rect> {
    let es = entries_of(state, idx);
    let area = tiling_area(state, idx);
    cells(es.len(), area)
        .into_iter()
        .zip(&es)
        .map(|(c, e)| fit(e.size.0, e.size.1, c))
        .collect()
}

pub(super) fn toggle(state: &mut State) {
    let idx = active_monitor_idx(state);
    if state.monitors[idx].overview.is_some() {
        state.monitors[idx].overview = None;
    } else {
        let es = entries_of(state, idx);
        if es.is_empty() {
            return;
        }
        // Start on the focused window of the active workspace.
        let focused_tl = live_toplevel(state, idx, state.monitors[idx].layout.focused);
        let sel = es
            .iter()
            .position(|e| Some(e.tl) == focused_tl)
            .unwrap_or(0);
        state.monitors[idx].overview = Some(sel);
    }
    mark_dirty_full(state);
}

fn close(state: &mut State, idx: usize) {
    state.monitors[idx].overview = None;
    mark_dirty_full(state);
}

/// Focus window `sel`, close the overview, and re-tile (scroll mode reveals
/// the chosen column).
fn choose(state: &mut State, idx: usize, sel: usize) {
    state.monitors[idx].overview = None;
    let Some((tl, ws)) = entries_of(state, idx).get(sel).map(|e| (e.tl, e.ws)) else {
        mark_dirty_full(state);
        return;
    };
    if ws != state.monitors[idx].active_workspace {
        // Same path as the workspace keybind: saves/restores per-workspace
        // layout state and runs the slide.
        dispatch_action(state, theia_config::Action::SwitchWorkspace(ws + 1));
    }
    // Position of the window among its workspace's live windows.
    let pos = state
        .toplevels
        .iter()
        .take(tl)
        .filter(|t| t.alive() && t.monitor == idx && t.workspace == ws)
        .count();
    state.monitors[idx].layout.focused = pos;
    relayout_monitor(state, idx);
    refocus_keyboard(state);
    mark_dirty_full(state);
}

pub(super) fn click(state: &mut State, idx: usize) {
    let m = &state.monitors[idx];
    let (px, py) = (m.pointer_pos.0 as i32, m.pointer_pos.1 as i32);
    match thumbs(state, idx).iter().position(|r| r.contains(px, py)) {
        Some(i) => choose(state, idx, i),
        None => close(state, idx),
    }
}

pub(super) fn handle_key(state: &mut State, mods: &ModifiersState, keysym: KeysymHandle<'_>) {
    let idx = active_monitor_idx(state);
    let Some(sel) = state.monitors[idx].overview else {
        return;
    };
    let n = entries_of(state, idx).len();
    if n == 0 {
        close(state, idx);
        return;
    }
    let sel = sel.min(n - 1);
    let (cols, _) = grid_dims(n);
    let sym = keysym.modified_sym().raw();
    let mod_held = match state.keybinds.mod_key {
        theia_config::ModKey::Super => mods.logo,
        theia_config::ModKey::Ctrl => mods.ctrl,
        theia_config::ModKey::Alt => mods.alt,
        theia_config::ModKey::Shift => mods.shift,
    };
    let next = match sym {
        keysyms::KEY_Escape => return close(state, idx),
        keysyms::KEY_o | keysyms::KEY_O if mod_held => return close(state, idx),
        keysyms::KEY_Return | keysyms::KEY_KP_Enter => return choose(state, idx, sel),
        keysyms::KEY_Left | keysyms::KEY_h => sel.saturating_sub(1),
        keysyms::KEY_Right | keysyms::KEY_l => (sel + 1).min(n - 1),
        keysyms::KEY_Up | keysyms::KEY_k if sel >= cols => sel - cols,
        keysyms::KEY_Down | keysyms::KEY_j if sel + cols < n => sel + cols,
        keysyms::KEY_Tab => (sel + 1) % n,
        keysyms::KEY_ISO_Left_Tab => (sel + n - 1) % n,
        _ => sel,
    };
    if next != sel {
        state.monitors[idx].overview = Some(next);
        mark_dirty_full(state);
    }
}

/// Dim everything drawn so far and paint one scaled thumbnail per window.
/// `es` is the monitor's windows from [`entries`]; each thumbnail carries its
/// workspace number in the corner.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    back: &mut [u8],
    w: u32,
    h: u32,
    cache: &HashMap<ObjectId, SurfaceBuf>,
    es: &[Entry],
    area: Rect,
    sel: usize,
    theme: &theia_config::Theme,
    clip: Rect,
) {
    let full = Rect { x: 0, y: 0, w, h }.intersect(&clip.clamp_to(w, h));
    blend_rect(back, w, full, [6, 6, 10, 255], 0.85);
    let n = es.len();
    if n == 0 {
        return;
    }
    let sel = sel.min(n - 1);
    let (mut scratch, mut scaled): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    for (i, cell) in cells(n, area).into_iter().enumerate() {
        let (rw, rh) = es[i].size;
        let t = fit(rw, rh, cell);
        let color = if i == sel {
            theme.accent
        } else {
            theme.text_dim
        };
        let thick = if i == sel { 3 } else { 1 };
        blend_rect(back, w, t.intersect(&full), [14, 14, 20, 255], 0.9);
        draw_border_alpha(back, w, h, t, thick, color, clip, 1.0);
        let Some(surf) = es[i].surf.as_ref() else {
            continue;
        };
        if !surface_size_ok(rw as usize, rh as usize) {
            continue;
        }
        // Render the window at its real size, then shrink it.
        scratch.clear();
        scratch.resize(rw as usize * rh as usize * 4, 0);
        let (gx, gy) = geometry_origin(surf);
        let whole = Rect {
            x: 0,
            y: 0,
            w: rw,
            h: rh,
        };
        blit_subtree(&mut scratch, rw, rh, cache, surf, (-gx, -gy), whole);
        let crop = (0.0, 0.0, f64::from(rw), f64::from(rh));
        if scale_into(&scratch, rw, rh, crop, t.w, t.h, &mut scaled) {
            let sb = SurfaceBuf {
                rgba: std::mem::take(&mut scaled),
                w: t.w,
                h: t.h,
                raw: None,
            };
            blit(back, w, h, &sb, t.x, t.y, clip);
            scaled = sb.rgba;
        }
    }
    // Workspace tags last, so a thumbnail never covers its own label.
    for (i, cell) in cells(n, area).into_iter().enumerate() {
        let t = fit(es[i].size.0, es[i].size.1, cell);
        let tag = format!("{}", es[i].ws + 1);
        let pill = Rect {
            x: t.x + 4,
            y: t.y + 4,
            w: 12 * tag.len() as u32 + 8,
            h: 22,
        };
        blend_rect(back, w, pill.intersect(&full), [6, 6, 10, 255], 0.75);
        let color = if i == sel { theme.accent } else { theme.text };
        crate::font5x7::draw_text(back, w, h, pill.x + 4, pill.y + 4, 2, &tag, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: 0,
        y: 30,
        w: 1920,
        h: 1050,
    };

    #[test]
    fn grid_is_near_square() {
        assert_eq!(grid_dims(0), (0, 0));
        assert_eq!(grid_dims(1), (1, 1));
        assert_eq!(grid_dims(4), (2, 2));
        assert_eq!(grid_dims(5), (3, 2));
        assert_eq!(grid_dims(9), (3, 3));
    }

    #[test]
    fn cells_stay_inside_area_and_dont_overlap() {
        for n in 1..=12 {
            let c = cells(n, AREA);
            assert_eq!(c.len(), n);
            for (i, a) in c.iter().enumerate() {
                assert!(a.x >= AREA.x && a.y >= AREA.y);
                assert!(a.x + a.w as i32 <= AREA.x + AREA.w as i32, "n={n}");
                assert!(a.y + a.h as i32 <= AREA.y + AREA.h as i32, "n={n}");
                for b in &c[i + 1..] {
                    assert!(a.intersect(b).is_empty(), "n={n}: cells overlap");
                }
            }
        }
    }

    #[test]
    fn fit_keeps_aspect_never_upscales_and_centres() {
        let cell = Rect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        };
        let t = fit(1920, 1080, cell);
        assert!(t.w as i32 <= 400 - 2 * CELL_PAD);
        assert!((f64::from(t.w) / f64::from(t.h) - 16.0 / 9.0).abs() < 0.05);
        let small = fit(100, 80, cell);
        assert_eq!((small.w, small.h), (100, 80));
        assert_eq!(small.x, 100 + (400 - 100) / 2);
    }
}
