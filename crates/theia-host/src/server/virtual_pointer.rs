//! `wlr-virtual-pointer-unstable-v1`: synthetic pointer input from clients
//! (`wlrctl`, `ydotool`-style tools, wayvnc and other remote-desktop servers).
//!
//! Every request is turned into the same `InputCmd` the evdev reader sends and
//! run through `apply_input`, so a virtual pointer behaves exactly like a real
//! one: idle and DPMS wake, the lock-screen gate, focus, window drags.
//!
//! - `motion` (relative) moves from the current pointer position.
//! - `motion_absolute` maps `x / x_extent` over the whole monitor layout (the
//!   same scaling `PointerMotionAbs` uses); the `_with_output` variant is
//!   treated the same, the output hint is not used.
//! - Scrolling is vertical only, like the rest of Theia. `axis` and
//!   `axis_discrete` of one `frame` are one scroll: the discrete step wins,
//!   else the pixel value is converted (about 15 px per notch).
//!
//! Privileged: not offered to sandboxed (security-context) clients.

use super::*;
use std::sync::Mutex;
use wayland_protocols_wlr::virtual_pointer::v1::server::{
    zwlr_virtual_pointer_manager_v1::{self, ZwlrVirtualPointerManagerV1},
    zwlr_virtual_pointer_v1::{self, ZwlrVirtualPointerV1},
};
use wayland_server::protocol::wl_pointer::{Axis, ButtonState};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, WEnum};

/// Pixels of continuous scroll that count as one 120-unit notch.
const PX_PER_NOTCH: f64 = 15.0;

pub fn create_global(dh: &DisplayHandle) {
    dh.create_global::<State, ZwlrVirtualPointerManagerV1, ()>(2, ());
}

/// Vertical scroll collected until `frame`.
#[derive(Default)]
pub struct Pending {
    px: f64,
    discrete: i32,
}

pub struct PointerData {
    pending: Mutex<Pending>,
}

impl GlobalDispatch<ZwlrVirtualPointerManagerV1, (), State> for State {
    fn can_view(client: Client, &(): &()) -> bool {
        client_is_trusted(&client)
    }

    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrVirtualPointerManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrVirtualPointerManagerV1, (), State> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        _manager: &ZwlrVirtualPointerManagerV1,
        request: zwlr_virtual_pointer_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let id = match request {
            zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointer { id, .. }
            | zwlr_virtual_pointer_manager_v1::Request::CreateVirtualPointerWithOutput {
                id, ..
            } => id,
            _ => return,
        };
        data_init.init(
            id,
            PointerData {
                pending: Mutex::new(Pending::default()),
            },
        );
    }
}

impl Dispatch<ZwlrVirtualPointerV1, PointerData, State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        _pointer: &ZwlrVirtualPointerV1,
        request: zwlr_virtual_pointer_v1::Request,
        data: &PointerData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use zwlr_virtual_pointer_v1::Request;
        match request {
            Request::Motion { dx, dy, .. } => {
                let (gx, gy) = state.pointer_global;
                apply_input(
                    state,
                    InputCmd::PointerMotionAbs {
                        x: (gx + dx).round() as i32,
                        y: (gy + dy).round() as i32,
                        // 0: raw layout coordinates, no scaling.
                        width: 0,
                        height: 0,
                    },
                );
            }
            Request::MotionAbsolute {
                x,
                y,
                x_extent,
                y_extent,
                ..
            } => {
                if x_extent > 0 && y_extent > 0 {
                    apply_input(
                        state,
                        InputCmd::PointerMotionAbs {
                            x: x.min(i32::MAX as u32) as i32,
                            y: y.min(i32::MAX as u32) as i32,
                            width: x_extent,
                            height: y_extent,
                        },
                    );
                }
            }
            Request::Button {
                button,
                state: btn_state,
                ..
            } => {
                let pressed = match btn_state {
                    WEnum::Value(ButtonState::Pressed) => true,
                    WEnum::Value(ButtonState::Released) => false,
                    _ => return,
                };
                apply_input(state, InputCmd::PointerButton { button, pressed });
            }
            Request::Axis { axis, value, .. } => {
                if matches!(axis, WEnum::Value(Axis::VerticalScroll)) {
                    data.pending.lock().unwrap().px += value;
                }
            }
            Request::AxisDiscrete {
                axis,
                value,
                discrete,
                ..
            } => {
                if matches!(axis, WEnum::Value(Axis::VerticalScroll)) {
                    let mut p = data.pending.lock().unwrap();
                    p.discrete += discrete;
                    p.px += value;
                }
            }
            Request::Frame => {
                let p = std::mem::take(&mut *data.pending.lock().unwrap());
                let v120 = if p.discrete != 0 {
                    p.discrete.saturating_mul(120)
                } else {
                    (p.px / PX_PER_NOTCH * 120.0).round() as i32
                };
                if v120 != 0 {
                    apply_input(state, InputCmd::Scroll { v120 });
                }
            }
            // `axis_source`, `axis_stop`, `destroy`: nothing to do.
            _ => {}
        }
    }
}
