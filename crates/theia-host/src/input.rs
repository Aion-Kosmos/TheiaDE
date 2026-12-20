//! Input commands pushed into the host compositor.
//!
//! Mirrors `theia-compositor::InputCmd` shape so the CLI can swap
//! WaylandInput / UInputHandle / Host transparently. Kept independent
//! to avoid a cross-crate dep cycle.

/// One step of a touchpad swipe, pinch or hold. Deltas are in libinput's
/// unaccelerated unit (pixels at 1000 dpi); `scale` is relative to the start
/// of the pinch and `rotation` is cumulative clockwise degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GestureCmd {
    SwipeBegin {
        fingers: u32,
    },
    SwipeUpdate {
        dx: f64,
        dy: f64,
    },
    SwipeEnd {
        cancelled: bool,
    },
    PinchBegin {
        fingers: u32,
    },
    PinchUpdate {
        dx: f64,
        dy: f64,
        scale: f64,
        rotation: f64,
    },
    PinchEnd {
        cancelled: bool,
    },
    HoldBegin {
        fingers: u32,
    },
    HoldEnd {
        cancelled: bool,
    },
}

/// A `zwp_tablet_pad_v2` device or input event from the bare-TTY backend.
#[derive(Clone, Debug)]
pub enum TabletPadCmd {
    /// A tablet pad device was discovered.
    Added {
        id: String,
        path: String,
        buttons: u32,
        rings: u32,
        strips: u32,
        mode_groups: u32,
    },
    /// A tablet pad device was removed.
    Removed { id: String },
    /// A pad express-key button (0-indexed sequential number) changed state.
    Button {
        id: String,
        button: u32,
        pressed: bool,
    },
    /// A pad ring moved (`angle_deg` in `0.0..360.0`, or `< 0.0` to stop).
    Ring {
        id: String,
        ring: u32,
        angle_deg: f64,
        finger: bool,
    },
    /// A pad strip moved (`position` in `0.0..=1.0`, or `< 0.0` to stop).
    Strip {
        id: String,
        strip: u32,
        position: f64,
        finger: bool,
    },
}

#[derive(Clone, Debug)]
pub enum InputCmd {
    /// Raw evdev keycode + active modifier bitmask + press/release.
    Key {
        keycode: u32,
        mods: u32,
        pressed: bool,
    },

    /// Absolute pointer move in logical-output pixels.
    PointerMotionAbs {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },

    /// Pointer button: evdev BTN_* code + press/release.
    PointerButton { button: u32, pressed: bool },

    /// Vertical scroll in discrete notches (+ = down).
    Scroll { v120: i32 },

    /// Horizontal scroll in v120 units (+ = right, 120 = one notch).
    ScrollH { v120: i32 },

    /// A touchpad gesture for the pointer-focused client (wp_pointer_gestures).
    Gesture(GestureCmd),

    /// A tablet pad event forwarded via `zwp_tablet_pad_v2`.
    TabletPad(TabletPadCmd),

    /// Terminal window resized — new compositor output dimensions in pixels.
    Resize { width: u32, height: u32 },

    /// Real monitor layout from output detection (Phase 1's `monitor_count()`
    /// / `get_size()`), sent once shortly after startup once the output
    /// backend is known. Rebuilds `State.monitors` from scratch — side by
    /// side, left to right, in the given order (the "dumb" arrangement, see
    /// MULTI_MONITOR_SCOPE.md). `sizes.len() == 1` for terminal mode or a
    /// single DRM display; unremarkable in that case, same effect as the
    /// old single-output `Resize`-based retarget it replaces.
    SetMonitors {
        sizes: Vec<(u32, u32)>,
        /// Top-left of every monitor in the shared layout (same order as
        /// `sizes`, shifted so the layout starts at (0, 0); see
        /// `arrange::arrange`). Empty = the plain left-to-right row.
        positions: Vec<(i32, i32)>,
        /// Monitor 0's real refresh rate in millihertz (what the shared
        /// `wl_output` advertises and what `fps = 0` follows).
        refresh_mhz: u32,
        /// Every monitor's own refresh in millihertz (same order as
        /// `sizes`), so each `wl_output` advertises its real mode.
        refresh_per_monitor: Vec<u32>,
    },

    /// Output-management snapshot (one entry per head, same order as
    /// `SetMonitors.sizes`), sent right after `SetMonitors`. Empty/absent
    /// for the terminal backend, which then never advertises the
    /// wlr-output-management global.
    SetHeads {
        heads: Vec<crate::output_management::HeadInfo>,
    },

    /// The display's hardware cursor, driven by the compositor thread.
    SetHwCursor(std::sync::Arc<crate::output::hwcursor::HwCursor>),

    /// Display an On-Screen Display (OSD) popup overlay.
    Osd {
        title: String,
        body: String,
        progress: Option<u8>,
    },

    /// Laptop lid switch event (true = closed, false = opened).
    LidSwitch { closed: bool },
}

// TODO: routing layer that takes an InputCmd and calls into
//   smithay::input::Seat::keyboard()/pointer(). Modifier diffing
//   already proven in theia-compositor::uinput_input::dispatch —
//   port that logic here once the seat exists.
