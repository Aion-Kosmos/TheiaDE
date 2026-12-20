//! `xdg-toplevel-drag-v1`: drag a window (or a tab torn out into a new one) by
//! the pointer during a drag-and-drop. Chromium and Firefox use it for tab
//! tear-off and re-docking.
//!
//! Smithay 0.7 has no server side for it, so it sits on the `wayland-protocols`
//! bindings and Theia's own floating windows:
//! - `get_xdg_toplevel_drag` ties a drag object to the `wl_data_source`.
//! - When the client starts that source's drag (`ClientDndGrabHandler::started`)
//!   and has attached a toplevel, the window is floated under the pointer; an
//!   `attach` during the drag does the same. The pointer then moves it
//!   (`motion`, called from the input path alongside the normal DnD flow).
//! - The window is skipped by pointer hit-testing while attached, so it never
//!   becomes the drop target of its own drag.
//! - When the drag ends the window is handed back to the layout: dropped on
//!   nothing (not accepted by any target) it pops out as a normal tiled
//!   window; dropped on a window that accepts it (a browser docking the tab
//!   into another window) it is left alone, since the client closes it
//!   itself. A window that was already floating before the drag stays so.
//!
//! The offset is taken as where the pointer sits inside the window geometry,
//! so the window origin is `pointer - offset`. The protocol calls it a hint.
//!
//! Limits: the window follows the pointer on the monitor it lives on; it does
//! not hop to another monitor mid-drag.

use super::*;
use smithay::reexports::wayland_server::protocol::wl_data_source::WlDataSource;
use wayland_protocols::xdg::toplevel_drag::v1::server::{
    xdg_toplevel_drag_manager_v1::{self, XdgToplevelDragManagerV1},
    xdg_toplevel_drag_v1::{self, XdgToplevelDragV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

struct Entry {
    resource: XdgToplevelDragV1,
    source: WlDataSource,
    /// The attached window's surface and the offset the client gave.
    attached: Option<(WlSurface, (i32, i32))>,
}

pub struct ToplevelDragState {
    entries: Vec<Entry>,
    /// The source of the drag in progress, if a toplevel drag object exists
    /// for it.
    active: Option<WlDataSource>,
    /// The window we floated for the drag, and whether it floated before.
    restore: Option<(WlSurface, bool)>,
}

impl ToplevelDragState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, XdgToplevelDragManagerV1, ()>(1, ());
        Self {
            entries: Vec::new(),
            active: None,
            restore: None,
        }
    }

    /// The window being dragged right now, with its offset.
    fn current(&self) -> Option<&(WlSurface, (i32, i32))> {
        let active = self.active.as_ref()?;
        self.entries
            .iter()
            .find(|e| &e.source == active && e.resource.is_alive())?
            .attached
            .as_ref()
    }

    /// Is `surface` the window attached to the drag in progress?
    pub fn is_dragged(&self, surface: &WlSurface) -> bool {
        self.current().is_some_and(|(w, _)| w == surface)
    }
}

fn window_index(state: &State, surface: &WlSurface) -> Option<usize> {
    state
        .toplevels
        .iter()
        .position(|t| t.alive() && t.wl_surface().as_ref() == Some(surface))
}

/// Float the attached window under the pointer.
fn prepare(state: &mut State) {
    let Some((surface, off)) = state.toplevel_drag.current().cloned() else {
        return;
    };
    let Some(ti) = window_index(state, &surface) else {
        return;
    };
    let idx = state.toplevels[ti].monitor;
    let area = tiling_area(state, idx);
    let (px, py) = state.monitors[idx].pointer_pos;
    let (w, h) = state.toplevels[ti]
        .float_rect
        .map_or_else(|| crate::float::default_size(area), |r| (r.w, r.h));
    let rect = crate::float::clamp_into(
        Rect {
            x: px as i32 - off.0,
            y: py as i32 - off.1,
            w,
            h,
        },
        area,
    );
    let was_floating = state.toplevels[ti].floating;
    if state.toplevel_drag.restore.as_ref().map(|(s, _)| s) != Some(&surface) {
        state.toplevel_drag.restore = Some((surface.clone(), was_floating));
    }
    let tl = &mut state.toplevels[ti];
    tl.floating = true;
    tl.float_checked = true;
    tl.float_rect = Some(rect);
    state.monitors[idx].layout.zoomed = false;
    relayout_monitor(state, idx);
}

/// The pointer moved on monitor `idx`: carry the attached window with it.
pub(super) fn motion(state: &mut State, idx: usize) {
    let Some((surface, off)) = state.toplevel_drag.current().cloned() else {
        return;
    };
    let Some(ti) = window_index(state, &surface) else {
        return;
    };
    if state.toplevels[ti].monitor != idx {
        return;
    }
    let Some(cur) = state.toplevels[ti].float_rect else {
        return;
    };
    let (px, py) = state.monitors[idx].pointer_pos;
    let area = tiling_area(state, idx);
    let new = crate::float::clamp_into(
        Rect {
            x: px as i32 - off.0,
            y: py as i32 - off.1,
            w: cur.w,
            h: cur.h,
        },
        area,
    );
    if new == cur {
        return;
    }
    state.toplevels[ti].float_rect = Some(new);
    // A move changes nowhere but the rect: no configure round trip.
    if let Some(pos) = live_position(state, ti) {
        if let Some(slot) = state.monitors[idx].layout_rects.get_mut(pos) {
            *slot = new;
        }
    }
    mark_dirty_full(state);
}

/// `ClientDndGrabHandler::started`.
pub(super) fn started(state: &mut State, source: Option<WlDataSource>) {
    let ts = &mut state.toplevel_drag;
    ts.entries.retain(|e| e.resource.is_alive());
    if let Some(s) = source.filter(|s| ts.entries.iter().any(|e| &e.source == s)) {
        ts.active = Some(s);
        prepare(state);
    }
}

/// `ClientDndGrabHandler::dropped` (a cancel arrives here too). `validated`:
/// a target accepted the drop.
///
/// Not accepted: the client keeps the window, so it joins the layout as a
/// tiled window next to the others and takes focus. Accepted: the client
/// moves its content elsewhere and closes the window; leave it alone.
pub(super) fn ended(state: &mut State, validated: bool) {
    state.toplevel_drag.active = None;
    let Some((surface, was_floating)) = state.toplevel_drag.restore.take() else {
        return;
    };
    tracing::info!("[toplevel-drag] ended: validated={validated} was_floating={was_floating}");
    if validated || was_floating {
        return;
    }
    let Some(ti) = window_index(state, &surface) else {
        return;
    };
    let idx = state.toplevels[ti].monitor;
    state.toplevels[ti].floating = false;
    relayout_monitor(state, idx);
    if let Some(pos) = live_position(state, ti) {
        state.monitors[idx].layout.focused = pos;
    }
    refocus_keyboard(state);
    mark_dirty_full(state);
}

impl GlobalDispatch<XdgToplevelDragManagerV1, (), State> for State {
    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<XdgToplevelDragManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<XdgToplevelDragManagerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        manager: &XdgToplevelDragManagerV1,
        request: xdg_toplevel_drag_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let xdg_toplevel_drag_manager_v1::Request::GetXdgToplevelDrag { id, data_source } =
            request
        {
            let resource = data_init.init(id, ());
            let ts = &mut state.toplevel_drag;
            ts.entries.retain(|e| e.resource.is_alive());
            if ts.entries.iter().any(|e| e.source == data_source) {
                manager.post_error(
                    xdg_toplevel_drag_manager_v1::Error::InvalidSource,
                    "data_source already used for a toplevel drag",
                );
                return;
            }
            ts.entries.push(Entry {
                resource,
                source: data_source,
                attached: None,
            });
        }
    }
}

impl Dispatch<XdgToplevelDragV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        drag: &XdgToplevelDragV1,
        request: xdg_toplevel_drag_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            xdg_toplevel_drag_v1::Request::Attach {
                toplevel,
                x_offset,
                y_offset,
            } => {
                let surface = state.toplevels.iter().find_map(|w| match &w.surface {
                    WindowSurface::Xdg(t) if *t.xdg_toplevel() == toplevel => {
                        Some(t.wl_surface().clone())
                    }
                    _ => None,
                });
                let ts = &mut state.toplevel_drag;
                let Some(entry) = ts.entries.iter_mut().find(|e| &e.resource == drag) else {
                    return;
                };
                entry.attached = surface.map(|s| (s, (x_offset, y_offset)));
                if ts.active.as_ref() == Some(&entry.source) {
                    prepare(state);
                }
            }
            xdg_toplevel_drag_v1::Request::Destroy => {
                state.toplevel_drag.entries.retain(|e| &e.resource != drag);
            }
            _ => {}
        }
    }
}
