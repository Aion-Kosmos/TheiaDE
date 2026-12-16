//! `zwp_tablet_manager_v2` / `zwp_tablet_pad_v2` server implementation.
//!
//! Smithay 0.7 only implements `zwp_tablet_v2` and `zwp_tablet_tool_v2` and
//! keeps `TabletSeat.instances` private, so this module owns the
//! `ZwpTabletManagerV2` global and `ZwpTabletSeatV2` instances directly to
//! advertise and dispatch tablet pad devices (buttons, rings, strips).

use super::State;
use crate::input::TabletPadCmd;
use std::collections::HashMap;
use wayland_protocols::wp::tablet::zv2::server::{
    zwp_tablet_manager_v2::{self, ZwpTabletManagerV2},
    zwp_tablet_pad_group_v2::{self, ZwpTabletPadGroupV2},
    zwp_tablet_pad_ring_v2::{self, ZwpTabletPadRingV2},
    zwp_tablet_pad_strip_v2::{self, ZwpTabletPadStripV2},
    zwp_tablet_pad_v2::{self, ZwpTabletPadV2},
    zwp_tablet_seat_v2::{self, ZwpTabletSeatV2},
    zwp_tablet_v2::{self, ZwpTabletV2},
};
use wayland_server::{
    backend::ClientId, protocol::wl_surface::WlSurface, Client, DataInit, Dispatch, DisplayHandle,
    GlobalDispatch, New, Resource, Weak,
};

const MANAGER_VERSION: u32 = 1;

/// Static description of one connected tablet pad device.
#[derive(Clone, Debug)]
struct PadDesc {
    id: String,
    path: String,
    buttons: u32,
    rings: u32,
    strips: u32,
    mode_groups: u32,
}

/// Live Wayland objects created for one `(client seat, pad)` pair.
struct PadInstance {
    tablet: Weak<ZwpTabletV2>,
    pad: Weak<ZwpTabletPadV2>,
    _group: Weak<ZwpTabletPadGroupV2>,
    rings: Vec<Weak<ZwpTabletPadRingV2>>,
    strips: Vec<Weak<ZwpTabletPadStripV2>>,
    /// Currently focused surface for this pad instance, if any.
    focused: Option<Weak<WlSurface>>,
}

/// Per-`ZwpTabletSeatV2` state.
struct SeatInstance {
    seat: Weak<ZwpTabletSeatV2>,
    client_id: ClientId,
    pads: HashMap<String, PadInstance>,
}

/// Compositor-wide state for `zwp_tablet_manager_v2` / `zwp_tablet_pad_v2`.
#[derive(Default)]
pub(super) struct TabletPadState {
    seats: Vec<SeatInstance>,
    descs: HashMap<String, PadDesc>,
}

impl TabletPadState {
    pub(super) fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, ZwpTabletManagerV2, _>(MANAGER_VERSION, ());
        Self::default()
    }

    pub(super) fn handle_cmd(
        state: &mut State,
        cmd: TabletPadCmd,
        time: u32,
        serial: u32,
        focused: Option<&WlSurface>,
    ) {
        match cmd {
            TabletPadCmd::Added {
                id,
                path,
                buttons,
                rings,
                strips,
                mode_groups,
            } => {
                let desc = PadDesc {
                    id: id.clone(),
                    path,
                    buttons,
                    rings,
                    strips,
                    mode_groups: mode_groups.max(1),
                };
                state.tablet_pad.descs.insert(id, desc.clone());
                let dh = state.display_handle.clone();
                for s in &mut state.tablet_pad.seats {
                    let Ok(seat) = s.seat.upgrade() else {
                        continue;
                    };
                    let Ok(client) = dh.get_client(seat.id()) else {
                        continue;
                    };
                    if let Some(inst) = create_pad_instance(&client, &dh, &seat, &desc) {
                        s.pads.insert(desc.id.clone(), inst);
                    }
                }
            }
            TabletPadCmd::Removed { id } => {
                state.tablet_pad.descs.remove(&id);
                for s in &mut state.tablet_pad.seats {
                    if let Some(inst) = s.pads.remove(&id) {
                        if let Ok(pad) = inst.pad.upgrade() {
                            if let Some(surf) = inst.focused.and_then(|w| w.upgrade().ok()) {
                                pad.leave(serial, &surf);
                            }
                            pad.removed();
                        }
                        if let Ok(tablet) = inst.tablet.upgrade() {
                            tablet.removed();
                        }
                    }
                }
            }
            TabletPadCmd::Button {
                id,
                button,
                pressed,
            } => {
                let st = if pressed {
                    zwp_tablet_pad_v2::ButtonState::Pressed
                } else {
                    zwp_tablet_pad_v2::ButtonState::Released
                };
                Self::with_focused_pad(state, &id, focused, serial, |inst| {
                    if let Ok(pad) = inst.pad.upgrade() {
                        pad.button(time, button, st);
                    }
                });
            }
            TabletPadCmd::Ring {
                id,
                ring,
                angle_deg,
                finger,
            } => {
                Self::with_focused_pad(state, &id, focused, serial, |inst| {
                    let Some(r) = inst.rings.get(ring as usize).and_then(|w| w.upgrade().ok())
                    else {
                        return;
                    };
                    if finger {
                        r.source(zwp_tablet_pad_ring_v2::Source::Finger);
                    }
                    if angle_deg < 0.0 {
                        r.stop();
                    } else {
                        r.angle(angle_deg);
                    }
                    r.frame(time);
                });
            }
            TabletPadCmd::Strip {
                id,
                strip,
                position,
                finger,
            } => {
                Self::with_focused_pad(state, &id, focused, serial, |inst| {
                    let Some(st) = inst
                        .strips
                        .get(strip as usize)
                        .and_then(|w| w.upgrade().ok())
                    else {
                        return;
                    };
                    if finger {
                        st.source(zwp_tablet_pad_strip_v2::Source::Finger);
                    }
                    if position < 0.0 {
                        st.stop();
                    } else {
                        let fixed = (position.clamp(0.0, 1.0) * 65535.0).round() as u32;
                        st.position(fixed);
                    }
                    st.frame(time);
                });
            }
        }
    }

    /// Sync pad `enter`/`leave` focus to `focused` and run `emit` on the
    /// matching client's pad instance.
    fn with_focused_pad(
        state: &mut State,
        id: &str,
        focused: Option<&WlSurface>,
        serial: u32,
        mut emit: impl FnMut(&PadInstance),
    ) {
        let target_client = focused.and_then(|s| s.client().map(|c| c.id()));
        for s in &mut state.tablet_pad.seats {
            let Some(inst) = s.pads.get_mut(id) else {
                continue;
            };
            let Ok(pad) = inst.pad.upgrade() else {
                continue;
            };
            let want_focus = if target_client.as_ref() == Some(&s.client_id) {
                focused
            } else {
                None
            };
            let prev = inst.focused.as_ref().and_then(|w| w.upgrade().ok());
            if prev.as_ref() != want_focus {
                if let Some(old) = prev {
                    pad.leave(serial, &old);
                }
                if let Some(new_surf) = want_focus {
                    if let Ok(tablet) = inst.tablet.upgrade() {
                        pad.enter(serial, &tablet, new_surf);
                        inst.focused = Some(new_surf.downgrade());
                    } else {
                        inst.focused = None;
                    }
                } else {
                    inst.focused = None;
                }
            }
            if want_focus.is_some() {
                emit(inst);
            }
        }
    }
}

fn create_pad_instance(
    client: &Client,
    dh: &DisplayHandle,
    seat: &ZwpTabletSeatV2,
    desc: &PadDesc,
) -> Option<PadInstance> {
    let ver = seat.version();
    let tablet: ZwpTabletV2 = client
        .create_resource::<ZwpTabletV2, (), State>(dh, ver, ())
        .ok()?;
    seat.tablet_added(&tablet);
    tablet.name(desc.id.clone());
    if !desc.path.is_empty() {
        tablet.path(desc.path.clone());
    }
    tablet.done();

    let pad: ZwpTabletPadV2 = client
        .create_resource::<ZwpTabletPadV2, (), State>(dh, ver, ())
        .ok()?;
    seat.pad_added(&pad);

    if !desc.path.is_empty() {
        pad.path(desc.path.clone());
    }
    if desc.buttons > 0 {
        pad.buttons(desc.buttons);
    }

    let group: ZwpTabletPadGroupV2 = client
        .create_resource::<ZwpTabletPadGroupV2, (), State>(dh, ver, ())
        .ok()?;
    pad.group(&group);

    if desc.buttons > 0 {
        let mut bytes = Vec::with_capacity(desc.buttons as usize * 4);
        for i in 0..desc.buttons {
            bytes.extend_from_slice(&i.to_ne_bytes());
        }
        group.buttons(bytes);
    }

    let mut rings = Vec::with_capacity(desc.rings as usize);
    for _ in 0..desc.rings {
        if let Ok(ring) = client.create_resource::<ZwpTabletPadRingV2, (), State>(dh, ver, ()) {
            group.ring(&ring);
            rings.push(ring.downgrade());
        }
    }

    let mut strips = Vec::with_capacity(desc.strips as usize);
    for _ in 0..desc.strips {
        if let Ok(strip) = client.create_resource::<ZwpTabletPadStripV2, (), State>(dh, ver, ()) {
            group.strip(&strip);
            strips.push(strip.downgrade());
        }
    }

    group.modes(desc.mode_groups.max(1));
    group.done();
    pad.done();

    Some(PadInstance {
        tablet: tablet.downgrade(),
        pad: pad.downgrade(),
        _group: group.downgrade(),
        rings,
        strips,
        focused: None,
    })
}

// --- Wayland protocol dispatch impls ----------------------------------------

impl GlobalDispatch<ZwpTabletManagerV2, ()> for State {
    fn bind(
        _state: &mut Self,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpTabletManagerV2>,
        _global_data: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpTabletManagerV2, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _resource: &ZwpTabletManagerV2,
        request: zwp_tablet_manager_v2::Request,
        _data: &(),
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_tablet_manager_v2::Request::GetTabletSeat { tablet_seat, .. } = request {
            let seat = data_init.init(tablet_seat, ());
            let mut pads = HashMap::new();
            for desc in state.tablet_pad.descs.values() {
                if let Some(inst) = create_pad_instance(client, dh, &seat, desc) {
                    pads.insert(desc.id.clone(), inst);
                }
            }
            state.tablet_pad.seats.push(SeatInstance {
                seat: seat.downgrade(),
                client_id: client.id(),
                pads,
            });
        }
    }
}

impl Dispatch<ZwpTabletSeatV2, ()> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpTabletSeatV2,
        _request: zwp_tablet_seat_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _client: ClientId, resource: &ZwpTabletSeatV2, _data: &()) {
        state
            .tablet_pad
            .seats
            .retain(|s| s.seat.id() != resource.id());
    }
}

impl Dispatch<ZwpTabletV2, ()> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpTabletV2,
        _request: zwp_tablet_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletPadV2, ()> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpTabletPadV2,
        _request: zwp_tablet_pad_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletPadGroupV2, ()> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpTabletPadGroupV2,
        _request: zwp_tablet_pad_group_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletPadRingV2, ()> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpTabletPadRingV2,
        _request: zwp_tablet_pad_ring_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwpTabletPadStripV2, ()> for State {
    fn request(
        _state: &mut Self,
        _client: &Client,
        _resource: &ZwpTabletPadStripV2,
        _request: zwp_tablet_pad_strip_v2::Request,
        _data: &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
    }
}
