//! `wlr-output-power-management-unstable-v1`: `wlopm`, and the "screen off"
//! action of idle daemons and shells (DankMaterialShell, swayidle's
//! `dpms off`) that do not use Theia's own `idle = {}` config.
//!
//! Theia has one DPMS switch for the whole session (`State::set_dpms`, the same
//! one the idle timeout and wake-on-input use), not one per output. So:
//! - `set_mode` on any output switches every output, and the `mode` event goes
//!   to every live control, so all clients see the same truth;
//! - input wakes the screens as it always has, and clients are told.
//!
//! Per the protocol: one control per output (a second one gets `failed`), and
//! destroying a control does not change the mode.
//!
//! Privileged: not offered to sandboxed (security-context) clients.

use super::*;
use wayland_protocols_wlr::output_power_management::v1::server::{
    zwlr_output_power_manager_v1::{self, ZwlrOutputPowerManagerV1},
    zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

const VERSION: u32 = 1;

pub struct OutputPowerState {
    controls: Vec<(Output, ZwlrOutputPowerV1)>,
    /// The mode last sent to clients.
    announced: bool,
}

impl OutputPowerState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, ZwlrOutputPowerManagerV1, ()>(VERSION, ());
        Self {
            controls: Vec::new(),
            announced: true,
        }
    }
}

fn mode_of(on: bool) -> Mode {
    if on {
        Mode::On
    } else {
        Mode::Off
    }
}

/// Tell every control when the session's DPMS state changed behind their back
/// (idle timeout, wake on input, another client). Cheap: one atomic load.
pub(super) fn sync(state: &mut State) {
    let on = state.dpms_active.load(Ordering::Relaxed);
    let ps = &mut state.output_power;
    if ps.announced == on {
        return;
    }
    ps.announced = on;
    ps.controls.retain(|(_, c)| c.is_alive());
    for (_, c) in &ps.controls {
        c.mode(mode_of(on));
    }
}

impl GlobalDispatch<ZwlrOutputPowerManagerV1, (), State> for State {
    fn can_view(client: Client, &(): &()) -> bool {
        client_is_trusted(&client)
    }

    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrOutputPowerManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwlrOutputPowerManagerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        _manager: &ZwlrOutputPowerManagerV1,
        request: zwlr_output_power_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let zwlr_output_power_manager_v1::Request::GetOutputPower { output, id } = request else {
            return;
        };
        let control = data_init.init(id, ());
        let known = Output::from_resource(&output).filter(|o| state.layer_outputs.contains(o));
        let Some(out) = known else {
            control.failed();
            return;
        };
        state.output_power.controls.retain(|(_, c)| c.is_alive());
        if state.output_power.controls.iter().any(|(o, _)| *o == out) {
            control.failed();
            return;
        }
        control.mode(mode_of(state.dpms_active.load(Ordering::Relaxed)));
        state.output_power.controls.push((out, control));
    }
}

impl Dispatch<ZwlrOutputPowerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        control: &ZwlrOutputPowerV1,
        request: zwlr_output_power_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            zwlr_output_power_v1::Request::SetMode { mode } => match mode {
                WEnum::Value(Mode::On) => state.set_dpms(true),
                WEnum::Value(Mode::Off) => state.set_dpms(false),
                _ => control.post_error(zwlr_output_power_v1::Error::InvalidMode, "invalid mode"),
            },
            zwlr_output_power_v1::Request::Destroy => {
                state.output_power.controls.retain(|(_, c)| c != control);
            }
            _ => {}
        }
    }
}
