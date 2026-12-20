//! `wlr-input-inhibitor-unstable-v1`: the older way (before `ext-session-lock`)
//! for a screen locker or other modal tool to take all input. swaylock < 1.5,
//! some custom lockers and kiosk tools still use it.
//!
//! While an inhibitor is alive:
//! - the keyboard goes to the inhibitor client's surfaces only; Theia's
//!   keybinds, launcher and menus do not run (the same rule as a locked
//!   session);
//! - pointer motion, buttons and scrolling are held back from everyone, as on
//!   the lock screen. The protocol would let the inhibitor client have the
//!   pointer; Theia does not hand it out, so the safe side wins.
//!
//! A second `get_inhibitor` is a protocol error (`already_inhibited`). When the
//! inhibitor is destroyed, or its client dies, input comes back and the
//! keyboard returns to the focused window.
//!
//! Privileged: not offered to sandboxed (security-context) clients.

use super::*;
use wayland_protocols_wlr::input_inhibitor::v1::server::{
    zwlr_input_inhibit_manager_v1::{self, ZwlrInputInhibitManagerV1},
    zwlr_input_inhibitor_v1::{self, ZwlrInputInhibitorV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub struct InputInhibitorState {
    inhibitor: Option<ZwlrInputInhibitorV1>,
    /// Was inhibiting at the last `sync`, to notice the end.
    was_active: bool,
}

impl InputInhibitorState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, ZwlrInputInhibitManagerV1, ()>(1, ());
        Self {
            inhibitor: None,
            was_active: false,
        }
    }

    fn client(&self) -> Option<Client> {
        self.inhibitor
            .as_ref()
            .filter(|i| i.is_alive())
            .and_then(Resource::client)
    }
}

/// Is an input inhibitor holding the session's input?
pub(super) fn active(state: &State) -> bool {
    state.input_inhibitor.client().is_some()
}

/// Every tick: keep the keyboard on the inhibitor client, and give it back
/// once the inhibitor is gone. Cheap when nothing is inhibited.
pub(super) fn sync(state: &mut State) {
    let Some(client) = state.input_inhibitor.client() else {
        if state.input_inhibitor.was_active {
            state.input_inhibitor.was_active = false;
            state.input_inhibitor.inhibitor = None;
            refocus_keyboard(state);
        }
        return;
    };
    state.input_inhibitor.was_active = true;
    let owned = |s: &WlSurface| s.client().is_some_and(|c| c.id() == client.id());
    if state.keyboard.current_focus().as_ref().is_some_and(owned) {
        return;
    }
    let target = exclusive_grab_surface(state)
        .filter(|s| owned(s))
        .or_else(|| compose::frame_surfaces(state).into_iter().find(owned));
    let serial = state.next_serial();
    let kb = state.keyboard.clone();
    kb.set_focus(state, target, serial);
}

impl GlobalDispatch<ZwlrInputInhibitManagerV1, (), State> for State {
    fn can_view(client: Client, &(): &()) -> bool {
        client_is_trusted(&client)
    }

    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrInputInhibitManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrInputInhibitManagerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        manager: &ZwlrInputInhibitManagerV1,
        request: zwlr_input_inhibit_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let zwlr_input_inhibit_manager_v1::Request::GetInhibitor { id } = request else {
            return;
        };
        let inhibitor = data_init.init(id, ());
        if active(state) {
            manager.post_error(
                zwlr_input_inhibit_manager_v1::Error::AlreadyInhibited,
                "another client already holds the input inhibitor",
            );
            return;
        }
        tracing::info!("[input-inhibitor] input inhibited");
        state.input_inhibitor.inhibitor = Some(inhibitor);
    }
}

impl Dispatch<ZwlrInputInhibitorV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        inhibitor: &ZwlrInputInhibitorV1,
        request: zwlr_input_inhibitor_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if matches!(request, zwlr_input_inhibitor_v1::Request::Destroy)
            && state.input_inhibitor.inhibitor.as_ref() == Some(inhibitor)
        {
            state.input_inhibitor.inhibitor = None;
        }
    }
}
