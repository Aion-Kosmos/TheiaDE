//! `xdg_toplevel_icon_v1`: windows hand us an icon, by theme name and/or as
//! shm pixels, kept in `State::toplevel_icons` for the shell side to read
//! without touching protocol objects.
//!
//! Hand-written on the `wayland-protocols` bindings instead of Smithay's
//! `xdg_toplevel_icon`: Smithay holds the client's `wl_buffer` for the life of
//! the icon object and kills the client (`no_buffer`) if the buffer is
//! destroyed first. Chromium, Electron and Qt destroy it first, so with
//! Smithay's version every one of them was disconnected at startup ("Fatal
//! wayland communication error: Broken pipe"). Here the pixels are copied the
//! moment `add_buffer` arrives, so buffer and icon objects can go in either
//! order.
//!
//! The icon applies at `set_icon`, not at the next commit; nothing here draws
//! it, so the difference is invisible.

use super::*;
use smithay::wayland::shm::with_buffer_contents;
use std::sync::Mutex;
use wayland_protocols::xdg::toplevel_icon::v1::server::{
    xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
    xdg_toplevel_icon_v1::{self, XdgToplevelIconV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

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
    /// The largest buffer the client added.
    pub pixels: Option<IconPixels>,
}

pub struct ToplevelIcons {
    pub icons: HashMap<ObjectId, ToplevelIcon>,
}

impl ToplevelIcons {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, XdgToplevelIconManagerV1, ()>(1, ());
        Self {
            icons: HashMap::new(),
        }
    }

    /// The window is gone: forget its icon.
    pub fn forget(&mut self, id: &ObjectId) {
        self.icons.remove(id);
    }
}

/// Per `xdg_toplevel_icon_v1` object: collected until `set_icon`.
#[derive(Default)]
pub struct IconData {
    inner: Mutex<IconInner>,
}

#[derive(Default)]
struct IconInner {
    name: Option<String>,
    /// Copy of the largest buffer added so far.
    best: Option<IconPixels>,
    /// Assigned to a toplevel: no more changes allowed.
    immutable: bool,
}

impl GlobalDispatch<XdgToplevelIconManagerV1, (), State> for State {
    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<XdgToplevelIconManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        let manager = data_init.init(resource, ());
        for size in ICON_SIZES {
            manager.icon_size(size);
        }
        manager.done();
    }
}

impl Dispatch<XdgToplevelIconManagerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        _manager: &XdgToplevelIconManagerV1,
        request: xdg_toplevel_icon_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            xdg_toplevel_icon_manager_v1::Request::CreateIcon { id } => {
                data_init.init(id, IconData::default());
            }
            xdg_toplevel_icon_manager_v1::Request::SetIcon { toplevel, icon } => {
                let Some(surface) = state.toplevels.iter().find_map(|w| match &w.surface {
                    WindowSurface::Xdg(t) if *t.xdg_toplevel() == toplevel => {
                        Some(t.wl_surface().clone())
                    }
                    _ => None,
                }) else {
                    return;
                };
                let id = surface.id();
                let Some(icon) = icon else {
                    state.toplevel_icons.icons.remove(&id);
                    return;
                };
                let Some(data) = icon.data::<IconData>() else {
                    return;
                };
                let mut inner = data.inner.lock().unwrap();
                inner.immutable = true;
                if inner.name.is_none() && inner.best.is_none() {
                    state.toplevel_icons.icons.remove(&id);
                } else {
                    let icon = ToplevelIcon {
                        name: inner.name.clone(),
                        pixels: inner.best.as_ref().map(|p| IconPixels {
                            w: p.w,
                            h: p.h,
                            rgba: p.rgba.clone(),
                        }),
                    };
                    state.toplevel_icons.icons.insert(id, icon);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevelIconV1, IconData, State> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        icon: &XdgToplevelIconV1,
        request: xdg_toplevel_icon_v1::Request,
        data: &IconData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let immutable = || {
            icon.post_error(
                xdg_toplevel_icon_v1::Error::Immutable,
                "the icon was already assigned to a toplevel",
            );
        };
        match request {
            xdg_toplevel_icon_v1::Request::SetName { icon_name } => {
                let mut inner = data.inner.lock().unwrap();
                if inner.immutable {
                    drop(inner);
                    immutable();
                } else {
                    inner.name = Some(icon_name);
                }
            }
            xdg_toplevel_icon_v1::Request::AddBuffer { buffer, .. } => {
                if data.inner.lock().unwrap().immutable {
                    immutable();
                    return;
                }
                let mut rgba = Vec::new();
                // Copy now: the client may destroy the buffer at any point.
                let read = with_buffer_contents(&buffer, |ptr, len, d| {
                    if d.width != d.height {
                        return Err("the wl_buffer must be a square");
                    }
                    if !(1..=MAX_ICON_SIDE).contains(&d.width) {
                        // Not an error, just not worth keeping.
                        return Ok(None);
                    }
                    // SAFETY: `ptr..ptr + len` is the mapped shm pool that
                    // smithay hands us for exactly this call.
                    let raw = unsafe { std::slice::from_raw_parts(ptr, len) };
                    Ok(shm_to_rgba_into(raw, &d, &mut rgba))
                });
                match read {
                    Err(_) => icon.post_error(
                        xdg_toplevel_icon_v1::Error::InvalidBuffer,
                        "the wl_buffer must be backed by wl_shm",
                    ),
                    Ok(Err(why)) => {
                        icon.post_error(xdg_toplevel_icon_v1::Error::InvalidBuffer, why);
                    }
                    Ok(Ok(Some((w, h)))) => {
                        let mut inner = data.inner.lock().unwrap();
                        if inner.best.as_ref().is_none_or(|b| w * h > b.w * b.h) {
                            inner.best = Some(IconPixels { w, h, rgba });
                        }
                    }
                    Ok(Ok(None)) => {}
                }
            }
            _ => {}
        }
    }
}
