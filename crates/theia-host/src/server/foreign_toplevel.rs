//! `wlr-foreign-toplevel-management-unstable-v1`: the window list that
//! taskbars and docks (DankMaterialShell, waybar's `wlr/taskbar`, ...) read.
//!
//! No hooks in the window lifecycle: `sync` runs from the main loop
//! (throttled, and a no-op while no client has the manager bound), snapshots
//! every live toplevel and diffs it against what each bound client was last
//! told. New windows, closed windows, title / app-id changes, focus and
//! fullscreen/maximized state, and monitor moves all fall out of that diff.
//!
//! Scope, on purpose:
//! - Requests honoured: `activate` and `close`.
//! - Ignored: `set_maximized`, `set_minimized`, `set_fullscreen` and their
//!   unset forms, and `set_rectangle`. This is a tiling compositor with no
//!   minimize; the state array never reports minimized.
//! - `activate` only acts on windows on the monitor under the pointer (the
//!   same "active monitor" every keybind uses); it switches to the window's
//!   workspace first when needed.
//! - The `parent` event (v3) is not sent.
//!
//! Not gated: any client that can reach the socket may bind this global,
//! same as screencopy. Privileged globals need a trust policy first.

use super::*;
use smithay::wayland::foreign_toplevel_list::{
    ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
};
use wayland_protocols_wlr::foreign_toplevel::v1::server::{
    zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

/// Highest protocol version we speak.
const VERSION: u32 = 3;
/// Minimum gap between diffs. Titles and focus change at human speed.
const SYNC_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// What a client was last told about one window.
#[derive(Clone, PartialEq)]
struct Snap {
    title: String,
    app_id: String,
    activated: bool,
    fullscreen: bool,
    maximized: bool,
    monitor: usize,
}

struct Entry {
    surface: WlSurface,
    snap: Snap,
    /// One handle per bound client.
    resources: Vec<ZwlrForeignToplevelHandleV1>,
    /// The same window in `ext-foreign-toplevel-list-v1` (one handle, Smithay
    /// fans it out to every bound client).
    ext: ForeignToplevelHandle,
}

pub struct ForeignToplevelState {
    managers: Vec<ZwlrForeignToplevelManagerV1>,
    entries: Vec<Entry>,
    last_sync: Option<std::time::Instant>,
    /// `ext-foreign-toplevel-list-v1`, fed by the same diff as the wlr one.
    list: ForeignToplevelListState,
}

impl ForeignToplevelState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, ZwlrForeignToplevelManagerV1, ()>(VERSION, ());
        Self {
            managers: Vec::new(),
            entries: Vec::new(),
            last_sync: None,
            // Same trust rule as the wlr list: not for sandboxed clients.
            list: ForeignToplevelListState::new_with_filter::<State>(dh, |c| {
                crate::server::client_is_trusted(c)
            }),
        }
    }
}

smithay::delegate_foreign_toplevel_list!(State);

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.foreign_toplevel.list
    }
}

/// The surface of the window whose `ext-foreign-toplevel-list` identifier is
/// `identifier`, if it is still open.
pub(crate) fn surface_for_identifier(state: &State, identifier: &str) -> Option<WlSurface> {
    state
        .foreign_toplevel
        .entries
        .iter()
        .find(|e| e.ext.identifier() == identifier)
        .map(|e| e.surface.clone())
}

/// The window's capture rectangle inside its buffer: the geometry the client
/// set, else the whole buffer. `None` until the window has a buffer.
pub(crate) fn window_rect(state: &State, surface: &WlSurface) -> Option<(i32, i32, u32, u32)> {
    let buf = state.surface_buffers.get(&surface.id())?;
    let (x, y, w, h) = with_states(surface, |s| {
        s.cached_state
            .get::<SurfaceCachedState>()
            .current()
            .geometry
            .map(|g| (g.loc.x, g.loc.y, g.size.w, g.size.h))
    })
    .filter(|&(_, _, w, h)| w > 0 && h > 0)
    .unwrap_or((0, 0, buf.w as i32, buf.h as i32));
    let (w, h) = (w as u32, h as u32);
    (w > 0 && h > 0 && surface_size_ok(w as usize, h as usize)).then_some((x, y, w, h))
}

/// Draw `surface`'s window (its surface tree, cropped to `window_rect`) into a
/// fresh transparent RGBA buffer. Popups are not part of it.
pub(crate) fn render_window(state: &State, surface: &WlSurface) -> Option<(Vec<u8>, u32, u32)> {
    let (gx, gy, w, h) = window_rect(state, surface)?;
    let mut out = vec![0u8; w as usize * h as usize * 4];
    let clip = Rect { x: 0, y: 0, w, h };
    blit_subtree(
        &mut out,
        w,
        h,
        &state.surface_buffers,
        surface,
        (-gx, -gy),
        clip,
    );
    Some((out, w, h))
}

/// `state` array: a list of native-endian u32 (maximized = 0, minimized = 1,
/// activated = 2, fullscreen = 3).
fn state_bytes(s: &Snap) -> Vec<u8> {
    let mut v = Vec::new();
    for (on, code) in [(s.maximized, 0u32), (s.activated, 2), (s.fullscreen, 3)] {
        if on {
            v.extend_from_slice(&code.to_ne_bytes());
        }
    }
    v
}

fn snap_of(w: &Window, wl: &WlSurface, focus: Option<&WlSurface>) -> Snap {
    let (title, app_id, fullscreen, maximized) = match &w.surface {
        WindowSurface::Xdg(t) => {
            let (app_id, title) = with_states(wl, |s| {
                s.data_map
                    .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
                    .map(|d| {
                        let d = d.lock().unwrap();
                        (
                            d.app_id.clone().unwrap_or_default(),
                            d.title.clone().unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default()
            });
            let st = t.current_state().states;
            use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as S;
            (
                title,
                app_id,
                st.contains(S::Fullscreen),
                st.contains(S::Maximized),
            )
        }
        WindowSurface::X11(x) => (x.title(), x.class(), x.is_fullscreen(), x.is_maximized()),
    };
    Snap {
        title,
        app_id,
        activated: focus == Some(wl),
        fullscreen,
        maximized,
        monitor: w.monitor,
    }
}

/// `wl_output.enter`/`leave`-style events for the handle's client.
fn output_events(h: &ZwlrForeignToplevelHandleV1, leave: Option<&Output>, enter: Option<&Output>) {
    let Some(client) = h.client() else { return };
    if let Some(o) = leave {
        for wo in o.client_outputs(&client) {
            h.output_leave(&wo);
        }
    }
    if let Some(o) = enter {
        for wo in o.client_outputs(&client) {
            h.output_enter(&wo);
        }
    }
}

/// First sight of a window by one client: everything, then `done`.
fn announce(h: &ZwlrForeignToplevelHandleV1, snap: &Snap, outputs: &[Output]) {
    h.title(snap.title.clone());
    h.app_id(snap.app_id.clone());
    output_events(h, None, outputs.get(snap.monitor));
    h.state(state_bytes(snap));
    h.done();
}

fn new_handle(
    dh: &DisplayHandle,
    manager: &ZwlrForeignToplevelManagerV1,
    wl: &WlSurface,
) -> Option<ZwlrForeignToplevelHandleV1> {
    let client = manager.client()?;
    let h = client
        .create_resource::<ZwlrForeignToplevelHandleV1, WlSurface, State>(
            dh,
            manager.version(),
            wl.clone(),
        )
        .ok()?;
    manager.toplevel(&h);
    Some(h)
}

/// Send only what changed, then `done`.
fn update(e: &mut Entry, new: &Snap, outputs: &[Output]) {
    let old = &e.snap;
    let flags_changed = old.activated != new.activated
        || old.fullscreen != new.fullscreen
        || old.maximized != new.maximized;
    for h in &e.resources {
        if old.title != new.title {
            h.title(new.title.clone());
        }
        if old.app_id != new.app_id {
            h.app_id(new.app_id.clone());
        }
        if old.monitor != new.monitor {
            output_events(h, outputs.get(old.monitor), outputs.get(new.monitor));
        }
        if flags_changed {
            h.state(state_bytes(new));
        }
        h.done();
    }
}

/// Diff the live windows against what bound clients know. Call every loop
/// tick; it rate-limits itself and does nothing while nobody is bound.
pub(super) fn sync(state: &mut State) {
    state
        .foreign_toplevel
        .managers
        .retain(wayland_server::Resource::is_alive);
    let now = std::time::Instant::now();
    if state
        .foreign_toplevel
        .last_sync
        .is_some_and(|t| now.duration_since(t) < SYNC_INTERVAL)
    {
        return;
    }
    state.foreign_toplevel.last_sync = Some(now);

    let focus = state.keyboard.current_focus();
    let live: Vec<(WlSurface, Snap)> = state
        .toplevels
        .iter()
        .filter(|t| t.alive())
        .filter_map(|t| {
            let wl = t.wl_surface()?;
            let snap = snap_of(t, &wl, focus.as_ref());
            Some((wl, snap))
        })
        .collect();

    let outputs = &state.layer_outputs;
    let dh = &state.display_handle;
    let ft = &mut state.foreign_toplevel;
    let ForeignToplevelState {
        managers,
        entries,
        list,
        ..
    } = ft;
    let mut closed = false;

    // Windows that are gone.
    entries.retain(|e| {
        if live.iter().any(|(wl, _)| *wl == e.surface) {
            return true;
        }
        for r in e.resources.iter().filter(|r| r.is_alive()) {
            r.closed();
        }
        list.remove_toplevel(&e.ext);
        closed = true;
        false
    });
    for (wl, snap) in live {
        if let Some(i) = entries.iter().position(|e| e.surface == wl) {
            let e = &mut entries[i];
            e.resources.retain(wayland_server::Resource::is_alive);
            if e.snap != snap {
                let text_changed = e.snap.title != snap.title || e.snap.app_id != snap.app_id;
                update(e, &snap, outputs);
                if e.snap.title != snap.title {
                    e.ext.send_title(&snap.title);
                }
                if e.snap.app_id != snap.app_id {
                    e.ext.send_app_id(&snap.app_id);
                }
                if text_changed {
                    e.ext.send_done();
                }
                e.snap = snap;
            }
        } else {
            let mut resources = Vec::new();
            for m in managers.iter() {
                if let Some(h) = new_handle(dh, m, &wl) {
                    announce(&h, &snap, outputs);
                    resources.push(h);
                }
            }
            let ext = list.new_toplevel::<State>(snap.title.clone(), snap.app_id.clone());
            ext.send_done();
            entries.push(Entry {
                surface: wl,
                snap,
                resources,
                ext,
            });
        }
    }
    // Window capture frames waiting on a window that just closed.
    if closed {
        crate::image_capture::sweep_closed_toplevels(state);
    }
}

/// Focus `surface`'s window, switching workspace first when it is on another
/// one. Windows on a monitor other than the active one are left alone.
fn activate(state: &mut State, surface: &WlSurface) {
    if state.lock.is_active() {
        return;
    }
    let Some((mon, ws)) = state
        .toplevels
        .iter()
        .find(|t| t.alive() && t.wl_surface().as_ref() == Some(surface))
        .map(|t| (t.monitor, t.workspace))
    else {
        return;
    };
    if mon != active_monitor_idx(state) {
        return;
    }
    if ws != state.monitors[mon].active_workspace {
        dispatch_action(state, theia_config::Action::SwitchWorkspace(ws + 1));
    }
    let pos = state
        .toplevels
        .iter()
        .filter(|t| t.alive() && t.monitor == mon && t.workspace == ws)
        .position(|t| t.wl_surface().as_ref() == Some(surface));
    if let Some(p) = pos {
        state.monitors[mon].layout.focused = p;
    }
    relayout(state);
    refocus_keyboard(state);
}

impl GlobalDispatch<ZwlrForeignToplevelManagerV1, (), State> for State {
    /// Privileged: not offered to sandboxed (security-context) clients.
    fn can_view(client: smithay::reexports::wayland_server::Client, &(): &()) -> bool {
        client_is_trusted(&client)
    }

    fn bind(
        state: &mut State,
        dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrForeignToplevelManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        let manager = data_init.init(resource, ());
        let outputs = &state.layer_outputs;
        let ft = &mut state.foreign_toplevel;
        // Tell the new client about every window we already know.
        for e in &mut ft.entries {
            if let Some(h) = new_handle(dh, &manager, &e.surface) {
                announce(&h, &e.snap, outputs);
                e.resources.push(h);
            }
        }
        ft.managers.push(manager);
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        manager: &ZwlrForeignToplevelManagerV1,
        request: zwlr_foreign_toplevel_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if matches!(request, zwlr_foreign_toplevel_manager_v1::Request::Stop) {
            manager.finished();
            state.foreign_toplevel.managers.retain(|m| m != manager);
        }
    }
}

impl Dispatch<ZwlrForeignToplevelHandleV1, WlSurface, State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        _handle: &ZwlrForeignToplevelHandleV1,
        request: zwlr_foreign_toplevel_handle_v1::Request,
        surface: &WlSurface,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            zwlr_foreign_toplevel_handle_v1::Request::Activate { .. } => {
                activate(state, surface);
            }
            zwlr_foreign_toplevel_handle_v1::Request::Close => {
                if let Some(w) = state
                    .toplevels
                    .iter()
                    .find(|t| t.alive() && t.wl_surface().as_ref() == Some(surface))
                {
                    w.close_window();
                }
            }
            // Destroy is handled by the library; the rest is out of scope.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(activated: bool, fullscreen: bool, maximized: bool) -> Snap {
        Snap {
            title: String::new(),
            app_id: String::new(),
            activated,
            fullscreen,
            maximized,
            monitor: 0,
        }
    }

    fn words(b: &[u8]) -> Vec<u32> {
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_ne_bytes(*c))
            .collect()
    }

    #[test]
    fn state_array_uses_protocol_codes() {
        assert!(state_bytes(&snap(false, false, false)).is_empty());
        assert_eq!(words(&state_bytes(&snap(true, false, false))), vec![2]);
        // maximized = 0, activated = 2, fullscreen = 3; minimized (1) never reported.
        assert_eq!(words(&state_bytes(&snap(true, true, true))), vec![0, 2, 3]);
    }
}
