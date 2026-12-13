//! `xdg_toplevel_icon_v1`: windows hand us an icon, by theme name and/or as
//! shm pixels. Smithay keeps the double-buffered state on the surface; this
//! snapshots it into `State::toplevel_icons` when the commit that set it is
//! applied, so the shell side can read an icon without touching protocol
//! objects, and the pixels outlive the client's `wl_buffer`.

use super::*;
use smithay::wayland::shm::with_buffer_contents;
use smithay::wayland::xdg_toplevel_icon::{
    ToplevelIconCachedState, XdgToplevelIconHandler, XdgToplevelIconManager,
};
use std::collections::HashSet;

/// Edge sizes (px) announced to clients as the ones we would like.
const ICON_SIZES: [i32; 5] = [16, 24, 32, 48, 64];
/// A client buffer wider or taller than this is not worth keeping.
const MAX_ICON_SIDE: i32 = 512;

/// Straight RGBA8, row-major, as every other cache entry here.
pub struct IconPixels {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

/// What a toplevel last set. Either part may be absent.
pub struct ToplevelIcon {
    /// Icon-theme name (`xdg_toplevel_icon_v1.set_name`).
    pub name: Option<String>,
    /// The largest shm buffer the client added.
    pub pixels: Option<IconPixels>,
}

pub struct ToplevelIcons {
    _manager: XdgToplevelIconManager,
    pub icons: HashMap<ObjectId, ToplevelIcon>,
    /// Surfaces with a `set_icon` that has not been committed yet.
    pending: HashSet<ObjectId>,
}

impl ToplevelIcons {
    pub fn new(dh: &DisplayHandle) -> Self {
        let mut manager = XdgToplevelIconManager::new::<State>(dh);
        for size in ICON_SIZES {
            manager.add_icon_size(size);
        }
        Self {
            _manager: manager,
            icons: HashMap::new(),
            pending: HashSet::new(),
        }
    }

    /// The window is gone: forget its icon.
    pub fn forget(&mut self, id: &ObjectId) {
        self.icons.remove(id);
        self.pending.remove(id);
    }
}

smithay::delegate_xdg_toplevel_icon!(State);

impl XdgToplevelIconHandler for State {
    fn set_icon(
        &mut self,
        _toplevel: xdg_toplevel::XdgToplevel,
        wl_surface: WlSurface,
    ) {
        self.toplevel_icons.pending.insert(wl_surface.id());
    }
}

/// The largest usable shm buffer among `buffers`.
fn largest_pixels(buffers: &[(wl_buffer::WlBuffer, i32)]) -> Option<IconPixels> {
    let mut best: Option<IconPixels> = None;
    for (buffer, _scale) in buffers {
        let mut rgba = Vec::new();
        let dims = with_buffer_contents(buffer, |ptr, len, data| {
            if !(1..=MAX_ICON_SIDE).contains(&data.width)
                || !(1..=MAX_ICON_SIDE).contains(&data.height)
            {
                return None;
            }
            // SAFETY: `ptr..ptr + len` is the mapped shm pool smithay hands
            // us for exactly this call.
            let raw = unsafe { std::slice::from_raw_parts(ptr, len) };
            shm_to_rgba_into(raw, &data, &mut rgba)
        })
        .ok()
        .flatten();
        if let Some((w, h)) = dims {
            if best.as_ref().is_none_or(|b| w * h > b.w * b.h) {
                best = Some(IconPixels { w, h, rgba });
            }
        }
    }
    best
}

/// Called from `CompositorHandler::commit` for every commit. Cheap unless the
/// surface had a `set_icon` since its last commit.
pub(super) fn on_commit(state: &mut State, surface: &WlSurface) {
    let id = surface.id();
    if !state.toplevel_icons.pending.remove(&id) {
        return;
    }
    let (name, buffers) = with_states(surface, |states| {
        let mut cached = states.cached_state.get::<ToplevelIconCachedState>();
        let current = cached.current();
        (
            current.icon_name().map(str::to_owned),
            current.buffers().to_vec(),
        )
    });
    let pixels = largest_pixels(&buffers);
    if name.is_none() && pixels.is_none() {
        state.toplevel_icons.icons.remove(&id);
    } else {
        state
            .toplevel_icons
            .icons
            .insert(id, ToplevelIcon { name, pixels });
    }
}
