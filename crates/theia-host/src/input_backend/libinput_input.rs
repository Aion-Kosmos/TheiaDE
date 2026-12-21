//! Bare-TTY input backend on libinput.
//!
//! Replaces the hand-rolled evdev readers: libinput does device discovery and
//! hotplug (udev), pointer acceleration, touchpad gestures, scrolling, tap,
//! click methods (clickfinger / button areas) and its own quirks database.
//! This module only translates its events into [`InputCmd`]s, keeping
//! everything above the device layer (keybinds, VT chord, kill chord, the
//! cursor clamp in `InputGeometry`) exactly as the evdev backend had it.
//!
//! Two things stay Theia's own:
//!
//! * **Disable-while-typing.** libinput's DWT is switched off on every
//!   touchpad and [`Dwt`] (with its gaming refinement) filters touchpad
//!   motion, scroll and gestures instead. Tapping is switched off while
//!   typing is detected; the physical click always works.
//! * **The touchscreen.** libinput reports raw touches; the existing
//!   [`Touchscreen`] state machine (long-press right click, glide) is fed
//!   from them, one finger at a time.
//!
//! Devices are opened directly (same `input`-group permission model as the
//! evdev backend) and are never grabbed: the VT is kept out of text input by
//! libseat (K_OFF), which is also why `sysrq` needs no bridge here.
//!
//! libinput's context is `!Send`, so it is created on the input thread in
//! [`InputBackend::run`]; [`LibinputInput::open`] only probes that it works.

use super::dwt::Dwt;
use super::evdev_input::{
    emit_touch, send_motion, vt_for_fkey, KEY_HOME, KEY_LEFTALT, KEY_LEFTCTRL, KEY_LEFTSHIFT,
    KEY_RIGHTALT, KEY_RIGHTCTRL, KEY_RIGHTSHIFT,
};
use super::touchpad;
use super::touchscreen::{self, Touchscreen};
use super::{InputBackend, InputCtx, InputGeometry};
use crate::input::{GestureCmd, InputCmd, TabletPadCmd};
use input::event::device::DeviceEvent;
use input::event::gesture::{
    GestureEndEvent, GestureEvent, GestureEventCoordinates, GestureEventTrait, GestureHoldEvent,
    GesturePinchEvent, GesturePinchEventTrait, GestureSwipeEvent,
};
use input::event::keyboard::{KeyState, KeyboardEvent, KeyboardEventTrait};
use input::event::pointer::{Axis, ButtonState, PointerEvent, PointerScrollEvent};
use input::event::switch::{Switch, SwitchEvent, SwitchState};
use input::event::tablet_pad::{RingAxisSource, StripAxisSource, TabletPadEvent};
use input::event::tablet_tool::{ProximityState, TabletToolEvent, TabletToolEventTrait, TipState};
use input::event::touch::{TouchEvent, TouchEventPosition, TouchEventSlot};
use input::event::{Event, EventTrait};
use input::{ClickMethod, Device, DeviceCapability, Libinput, LibinputInterface};
use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_TOUCH: u16 = 0x14a;
const BTN_STYLUS: u32 = 0x14b;
const BTN_STYLUS2: u32 = 0x14c;

/// Map stylus barrel buttons to right/middle click, matching `tablet.rs`.
fn map_tablet_button(button: u32) -> u32 {
    match button {
        BTN_STYLUS => BTN_RIGHT,
        BTN_STYLUS2 => BTN_MIDDLE,
        other => other,
    }
}

/// Touchscreen coordinates are fed to [`Touchscreen`] as 0..=TOUCH_MAX.
const TOUCH_MAX: i32 = 65535;

/// libinput's scroll unit: one wheel notch is 15 of them, a notch is 120 in
/// the `v120` the compositor takes.
const V120_PER_UNIT: f64 = 120.0 / 15.0;

// --- config published by the compositor ------------------------------------

/// 0 = auto (libinput's own default for the pad), 1 = clickfinger, 2 = areas.
static CLICK_METHOD: AtomicU32 = AtomicU32::new(0);
static LI_GEN: AtomicU32 = AtomicU32::new(0);

/// Publish `[touchpad] click_method` (`"clickfinger"` or `"areas"`; anything
/// else means auto: libinput's default for that pad) for the input thread. The other touchpad settings
/// come from [`touchpad::config`].
pub fn set_click_method(method: &str) {
    let m = if method.eq_ignore_ascii_case("areas") {
        2
    } else if method.eq_ignore_ascii_case("clickfinger") {
        1
    } else {
        0
    };
    CLICK_METHOD.store(m, Ordering::Relaxed);
    LI_GEN.fetch_add(1, Ordering::Relaxed);
}

/// One consistent read of everything applied to touchpads.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cfg {
    natural_scroll: bool,
    tap: bool,
    /// libinput acceleration speed, -1.0 ..= 1.0.
    speed: f64,
    /// 0 auto, 1 clickfinger, 2 areas.
    click: u32,
}

impl Cfg {
    fn load() -> Self {
        let (natural_scroll, tap, pct) = touchpad::config();
        Self {
            natural_scroll,
            tap,
            speed: speed_from_pct(pct),
            click: CLICK_METHOD.load(Ordering::Relaxed),
        }
    }
}

fn cfg_gen() -> (u32, u32) {
    (touchpad::config_gen(), LI_GEN.load(Ordering::Relaxed))
}

/// `[touchpad] pointer_speed` is a percentage (25..=300, 100 = unchanged);
/// libinput's speed is -1.0..=1.0 with 0.0 as the default. 100 -> 0.0,
/// 25 -> -0.75, 300 -> +1.0.
fn speed_from_pct(pct: u32) -> f64 {
    let p = f64::from(pct.clamp(25, 300));
    let s = if p >= 100.0 {
        (p - 100.0) / 200.0
    } else {
        (p - 100.0) / 100.0
    };
    s.clamp(-1.0, 1.0)
}

/// A touchpad: a pointer device that can tap. (libinput exposes no direct
/// "is a touchpad"; this is the same test its own tooling uses.)
fn is_touchpad(dev: &Device) -> bool {
    dev.has_capability(DeviceCapability::Pointer) && dev.config_tap_finger_count() > 0
}

/// Apply the user's settings to one device. Only touchpads are configured;
/// mice keep libinput's defaults.
fn configure(dev: &mut Device, cfg: &Cfg) {
    if !is_touchpad(dev) {
        return;
    }
    let _ = dev.config_tap_set_enabled(cfg.tap);
    if dev.config_scroll_has_natural_scroll() {
        let _ = dev.config_scroll_set_natural_scroll_enabled(cfg.natural_scroll);
    }
    if dev.config_accel_is_available() {
        let _ = dev.config_accel_set_speed(cfg.speed);
    }
    // Auto leaves the choice to libinput (button areas on most clickpads, as
    // every other compositor gets); an explicit setting overrides it.
    let method = match cfg.click {
        1 => Some(ClickMethod::Clickfinger),
        2 => Some(ClickMethod::ButtonAreas),
        _ => dev.config_click_default_method(),
    };
    if let Some(method) = method {
        if dev.config_click_methods().contains(&method) {
            let _ = dev.config_click_set_method(method);
        }
    }
    // Theia's own `Dwt` filters the pad (see the module docs).
    if dev.config_dwt_is_available() {
        let _ = dev.config_dwt_set_enabled(false);
    }
}

// --- device access ----------------------------------------------------------

/// Opens `/dev/input/event*` directly, falling back to the seat when denied.
/// Maps each seat-opened fd to its broker id so it can be released.
#[derive(Default)]
struct Iface {
    seat_fds: HashMap<RawFd, u64>,
}

impl LibinputInterface for Iface {
    fn open_restricted(&mut self, path: &Path, flags: i32) -> Result<OwnedFd, i32> {
        let acc = flags & libc::O_ACCMODE;
        let direct = OpenOptions::new()
            .custom_flags(flags)
            .read(acc == libc::O_RDONLY || acc == libc::O_RDWR)
            .write(acc == libc::O_WRONLY || acc == libc::O_RDWR)
            .open(path)
            .map(OwnedFd::from)
            .map_err(|e| e.raw_os_error().unwrap_or(libc::EIO));
        match direct {
            Err(libc::EACCES | libc::EPERM) => {
                let (id, fd) = crate::seat::request_device(path)?;
                self.seat_fds.insert(fd.as_raw_fd(), id);
                Ok(fd)
            }
            other => other,
        }
    }

    fn close_restricted(&mut self, fd: OwnedFd) {
        let id = self.seat_fds.remove(&fd.as_raw_fd());
        drop(fd);
        if let Some(id) = id {
            crate::seat::release_device(id);
        }
    }
}

fn new_context() -> std::io::Result<Libinput> {
    let mut li = Libinput::new_with_udev(Iface::default());
    li.udev_assign_seat("seat0")
        .map_err(|()| std::io::Error::other("libinput: cannot assign seat0"))?;
    Ok(li)
}

pub struct LibinputInput;

impl LibinputInput {
    /// Check that libinput can be brought up and sees at least one device.
    /// The context itself is dropped again: it is `!Send` and the input
    /// thread builds its own.
    pub fn open() -> std::io::Result<Self> {
        let mut li = new_context()?;
        li.dispatch()?;
        let mut devices = 0;
        for ev in &mut li {
            if let Event::Device(DeviceEvent::Added(_)) = ev {
                devices += 1;
            }
        }
        if devices == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "libinput sees no input devices (seat denied access? check for a logind or seatd session)",
            ));
        }
        eprintln!("[theia-host] libinput: {devices} device(s) on seat0");
        Ok(Self)
    }
}

impl InputBackend for LibinputInput {
    fn name(&self) -> &'static str {
        "libinput"
    }

    fn run(self: Box<Self>, ctx: InputCtx) {
        let mut li = match new_context() {
            Ok(li) => li,
            Err(e) => {
                eprintln!("[theia-host] libinput: {e}");
                return;
            }
        };
        let fd = li.as_raw_fd();
        let InputCtx {
            tx,
            running,
            host_stop,
            geom,
        } = ctx;
        let mut st = State::new(tx, geom, Arc::clone(&running), host_stop);
        eprintln!("[theia-host] input thread started (libinput, event-driven)");

        let mut was_active = true;
        let mut seen_gen = cfg_gen();
        while running.load(Ordering::Relaxed) {
            st.dwt.refresh();
            let now_gen = cfg_gen();
            if now_gen != seen_gen {
                seen_gen = now_gen;
                st.reconfigure();
            }

            let active = crate::seat::session_active();
            if !active && was_active {
                eprintln!("[theia-host] libinput: session inactive -> suspending for VT switch");
                li.suspend();
                // Suspending closes every device; libinput releases whatever
                // was held. Let those releases through before going quiet.
                let _ = li.dispatch();
                st.drain(&mut li);
                st.on_suspend();
                was_active = false;
            } else if active && !was_active {
                eprintln!("[theia-host] libinput: session active -> resuming");
                if li.resume().is_err() {
                    eprintln!("[theia-host] libinput: resume failed");
                }
                st.on_resume();
                was_active = true;
            }
            if !active {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }

            // 200 ms cap so we still notice `running` being cleared; shorter
            // while a touchscreen timer is pending or the pad is held off, so
            // both are re-evaluated on time.
            let now = Instant::now();
            let mut timeout_ms: i32 = 200;
            if let Some(d) = st.ts.next_deadline(now) {
                timeout_ms = timeout_ms.min((d.as_millis() as i32).max(1));
            }
            if st.pad_blocked {
                timeout_ms = timeout_ms.min(50);
            }
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd for the lifetime of the call.
            let n = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };

            st.tick_touchscreen();
            st.sync_pad_block();
            if n <= 0 {
                continue;
            }
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                eprintln!("[theia-host] libinput: fd error, stopping input");
                break;
            }
            if let Err(e) = li.dispatch() {
                eprintln!("[theia-host] libinput dispatch: {e}");
                continue;
            }
            st.drain(&mut li);
        }
        eprintln!("[theia-host] input thread exited (libinput)");
    }
}

// --- translation -------------------------------------------------------------

struct State {
    tx: Sender<InputCmd>,
    geom: Arc<InputGeometry>,
    running: Arc<AtomicBool>,
    host_stop: Arc<AtomicBool>,
    /// Virtual cursor in compositor pixels, plus the sub-pixel remainder.
    cx: i32,
    cy: i32,
    fx: f64,
    fy: f64,
    moved: bool,
    scroll_rem: f64,
    scroll_h_rem: f64,
    ctrl: bool,
    alt: bool,
    shift: bool,
    cfg: Cfg,
    devices: Vec<Device>,
    dwt: Dwt,
    /// Typing is currently being detected (pad held off).
    pad_blocked: bool,
    /// Gesture / hold started while the pad was held off: swallow the rest.
    swallow_gesture: bool,
    /// A hold (3+ fingers) was forwarded and is still open.
    hold_open: bool,
    pinch_rotation: f64,
    ts: Touchscreen,
    /// The finger driving the touchscreen state machine (others are ignored).
    primary: Option<i64>,
    touch_dirty: bool,
    /// Whether the tablet tool tip is currently pressed (`BTN_LEFT`).
    tip_down: bool,
    /// Mapped tablet tool buttons currently held (for safe release on out/suspend).
    tablet_buttons: Vec<u32>,
}

impl State {
    fn new(
        tx: Sender<InputCmd>,
        geom: Arc<InputGeometry>,
        running: Arc<AtomicBool>,
        host_stop: Arc<AtomicBool>,
    ) -> Self {
        let cx = (geom.comp_w.load(Ordering::Relaxed) / 2) as i32;
        let cy = (geom.comp_h.load(Ordering::Relaxed) / 2) as i32;
        Self {
            tx,
            geom,
            running,
            host_stop,
            cx,
            cy,
            fx: 0.0,
            fy: 0.0,
            moved: false,
            scroll_rem: 0.0,
            scroll_h_rem: 0.0,
            ctrl: false,
            alt: false,
            shift: false,
            cfg: Cfg::load(),
            devices: Vec::new(),
            dwt: Dwt::configured(),
            pad_blocked: false,
            swallow_gesture: false,
            hold_open: false,
            pinch_rotation: 0.0,
            ts: Touchscreen::new((0, TOUCH_MAX), (0, TOUCH_MAX)),
            primary: None,
            touch_dirty: false,
            tip_down: false,
            tablet_buttons: Vec::new(),
        }
    }

    fn comp_size(&self) -> (i32, i32) {
        (
            self.geom.comp_w.load(Ordering::Relaxed) as i32,
            self.geom.comp_h.load(Ordering::Relaxed) as i32,
        )
    }

    fn send(&self, cmd: InputCmd) {
        let _ = self.tx.send(cmd);
    }

    /// Tell the compositor where the pointer is, if it moved.
    fn flush_motion(&mut self) {
        if self.moved {
            self.moved = false;
            let (w, h) = self.comp_size();
            // Straight to the cursor plane first, then to the compositor.
            self.geom.move_hw_cursor(self.cx, self.cy);
            send_motion(&self.tx, self.cx, self.cy, w, h);
        }
    }

    fn drain(&mut self, li: &mut Libinput) {
        for ev in li {
            self.event(ev);
        }
        self.flush_motion();
    }

    fn reconfigure(&mut self) {
        self.cfg = Cfg::load();
        let cfg = self.cfg;
        for dev in &mut self.devices {
            configure(dev, &cfg);
        }
        eprintln!("[theia-host] libinput: settings re-applied");
    }

    fn event(&mut self, ev: Event) {
        match ev {
            Event::Device(d) => self.device_event(d),
            Event::Keyboard(KeyboardEvent::Key(k)) => {
                self.key(k.key() as u16, k.key_state() == KeyState::Pressed);
            }
            Event::Keyboard(_) => {}
            Event::Pointer(p) => self.pointer(p),
            Event::Gesture(g) => self.gesture(g),
            Event::Touch(t) => self.touch(t),
            Event::Tablet(t) => self.tablet(t),
            Event::TabletPad(p) => self.tablet_pad(p),
            Event::Switch(SwitchEvent::Toggle(s)) if s.switch() == Some(Switch::Lid) => {
                self.send(InputCmd::LidSwitch {
                    closed: s.switch_state() == SwitchState::On,
                });
            }
            _ => {}
        }
    }

    fn device_event(&mut self, d: DeviceEvent) {
        match d {
            DeviceEvent::Added(a) => {
                let mut dev = a.device();
                let mut kinds = Vec::new();
                if dev.has_capability(DeviceCapability::Keyboard) {
                    kinds.push("keyboard");
                }
                if is_touchpad(&dev) {
                    kinds.push("touchpad");
                } else if dev.has_capability(DeviceCapability::Pointer) {
                    kinds.push("pointer");
                }
                if dev.has_capability(DeviceCapability::Touch) {
                    kinds.push("touchscreen");
                }
                if dev.has_capability(DeviceCapability::TabletTool) {
                    kinds.push("tablet");
                }
                if dev.has_capability(DeviceCapability::TabletPad) {
                    kinds.push("tablet pad");
                    let id = dev.sysname().to_owned();
                    let path = format!("/dev/input/{id}");
                    let buttons = dev.tablet_pad_number_of_buttons().max(0) as u32;
                    let rings = dev.tablet_pad_number_of_rings().max(0) as u32;
                    let strips = dev.tablet_pad_number_of_strips().max(0) as u32;
                    let mode_groups = dev.tablet_pad_number_of_mode_groups().max(0) as u32;
                    self.send(InputCmd::TabletPad(TabletPadCmd::Added {
                        id,
                        path,
                        buttons,
                        rings,
                        strips,
                        mode_groups,
                    }));
                }
                eprintln!(
                    "[theia-host] libinput: + {} [{}]",
                    dev.name(),
                    kinds.join(", ")
                );
                configure(&mut dev, &self.cfg);
                self.devices.push(dev);
            }
            DeviceEvent::Removed(r) => {
                let gone = r.device();
                eprintln!("[theia-host] libinput: - {}", gone.name());
                if gone.has_capability(DeviceCapability::TabletPad) {
                    self.send(InputCmd::TabletPad(TabletPadCmd::Removed {
                        id: gone.sysname().to_owned(),
                    }));
                }
                self.devices.retain(|d| d.sysname() != gone.sysname());
            }
            _ => {}
        }
    }

    // --- keyboard ------------------------------------------------------------

    fn key(&mut self, code: u16, pressed: bool) {
        // Typing detector for the pad's palm rejection (ignores non-keys).
        self.dwt.key(code, pressed, Instant::now());

        if code == KEY_LEFTCTRL || code == KEY_RIGHTCTRL {
            self.ctrl = pressed;
        }
        if code == KEY_LEFTALT || code == KEY_RIGHTALT {
            self.alt = pressed;
        }
        if code == KEY_LEFTSHIFT || code == KEY_RIGHTSHIFT {
            self.shift = pressed;
        }

        // Ctrl+Alt+Fn: the VT is in K_OFF, so the kernel does not switch for
        // us; hand the request to the seat (consumed on the main thread).
        if self.ctrl && self.alt && pressed {
            if let Some(vt) = vt_for_fkey(code) {
                crate::seat::request_vt_switch(vt);
                return;
            }
        }

        // Compositor kill chord: Ctrl+Alt+Shift+Home.
        if code == KEY_HOME && pressed && self.ctrl && self.alt && self.shift {
            eprintln!("[theia-host] Ctrl+Alt+Shift+Home → shutdown");
            crate::vt::emergency_restore();
            self.running.store(false, Ordering::Relaxed);
            self.host_stop.store(true, Ordering::Relaxed);
            return;
        }

        self.send(InputCmd::Key {
            keycode: u32::from(code),
            mods: 0,
            pressed,
        });
    }

    // --- pointer ---------------------------------------------------------------

    /// Re-evaluate typing; tap is only offered to libinput while the user is
    /// not typing. Called before touchpad events and on every wakeup.
    fn sync_pad_block(&mut self) {
        let blocked = self.dwt.blocks(Instant::now());
        if blocked == self.pad_blocked {
            return;
        }
        self.pad_blocked = blocked;
        let tap = self.cfg.tap && !blocked;
        for dev in &mut self.devices {
            if is_touchpad(dev) {
                let _ = dev.config_tap_set_enabled(tap);
            }
        }
    }

    fn move_rel(&mut self, dx: f64, dy: f64) {
        self.fx += dx;
        self.fy += dy;
        let (ix, iy) = (self.fx.trunc() as i32, self.fy.trunc() as i32);
        self.fx -= f64::from(ix);
        self.fy -= f64::from(iy);
        if ix != 0 || iy != 0 {
            let to = self
                .geom
                .step((self.cx, self.cy), (self.cx + ix, self.cy + iy));
            if to != (self.cx, self.cy) {
                self.moved = true;
            }
            (self.cx, self.cy) = to;
        }
    }

    fn scroll(&mut self, v120: f64) {
        self.scroll_rem += v120;
        let whole = self.scroll_rem.trunc();
        if whole != 0.0 {
            self.scroll_rem -= whole;
            self.flush_motion();
            self.send(InputCmd::Scroll { v120: whole as i32 });
        }
    }

    fn scroll_h(&mut self, v120: f64) {
        self.scroll_h_rem += v120;
        let whole = self.scroll_h_rem.trunc();
        if whole != 0.0 {
            self.scroll_h_rem -= whole;
            self.flush_motion();
            self.send(InputCmd::ScrollH { v120: whole as i32 });
        }
    }

    fn move_abs_transformed(&mut self, x: f64, y: f64) {
        let (w, h) = self.comp_size();
        let ix = x.round() as i32;
        let iy = y.round() as i32;
        self.cx = ix.clamp(0, (w - 1).max(0));
        self.cy = iy.clamp(0, (h - 1).max(0));
        self.moved = true;
    }

    fn pointer(&mut self, p: PointerEvent) {
        let from_pad = is_touchpad(&p.device());
        if from_pad {
            self.sync_pad_block();
        }
        let held_off = from_pad && self.pad_blocked;
        match p {
            PointerEvent::Motion(m) => {
                if !held_off {
                    self.move_rel(m.dx(), m.dy());
                }
            }
            PointerEvent::MotionAbsolute(m) => {
                let (w, h) = self.comp_size();
                let x = m.absolute_x_transformed(w.max(1) as u32);
                let y = m.absolute_y_transformed(h.max(1) as u32);
                self.move_abs_transformed(x, y);
            }
            PointerEvent::Button(b) => {
                self.flush_motion();
                self.send(InputCmd::PointerButton {
                    button: b.button(),
                    pressed: b.button_state() == ButtonState::Pressed,
                });
            }
            PointerEvent::ScrollWheel(s) => {
                if s.has_axis(Axis::Vertical) {
                    self.scroll(s.scroll_value_v120(Axis::Vertical));
                }
                if s.has_axis(Axis::Horizontal) {
                    self.scroll_h(s.scroll_value_v120(Axis::Horizontal));
                }
            }
            PointerEvent::ScrollFinger(s) => {
                if !held_off {
                    if s.has_axis(Axis::Vertical) {
                        self.scroll(s.scroll_value(Axis::Vertical) * V120_PER_UNIT);
                    }
                    if s.has_axis(Axis::Horizontal) {
                        self.scroll_h(s.scroll_value(Axis::Horizontal) * V120_PER_UNIT);
                    }
                }
            }
            PointerEvent::ScrollContinuous(s) => {
                if s.has_axis(Axis::Vertical) {
                    self.scroll(s.scroll_value(Axis::Vertical) * V120_PER_UNIT);
                }
                if s.has_axis(Axis::Horizontal) {
                    self.scroll_h(s.scroll_value(Axis::Horizontal) * V120_PER_UNIT);
                }
            }
            // The legacy axis event is superseded by the three above.
            _ => {}
        }
    }

    // --- touchpad gestures -------------------------------------------------------

    fn gesture(&mut self, g: GestureEvent) {
        self.sync_pad_block();
        let held_off = self.pad_blocked;
        self.flush_motion();
        match g {
            GestureEvent::Swipe(GestureSwipeEvent::Begin(e)) => {
                self.swallow_gesture = held_off;
                if !held_off {
                    self.send(InputCmd::Gesture(GestureCmd::SwipeBegin {
                        fingers: e.finger_count() as u32,
                    }));
                }
            }
            GestureEvent::Swipe(GestureSwipeEvent::Update(e)) => {
                if !self.swallow_gesture {
                    self.send(InputCmd::Gesture(GestureCmd::SwipeUpdate {
                        dx: e.dx(),
                        dy: e.dy(),
                    }));
                }
            }
            GestureEvent::Swipe(GestureSwipeEvent::End(e)) => {
                if !self.swallow_gesture {
                    self.send(InputCmd::Gesture(GestureCmd::SwipeEnd {
                        cancelled: e.cancelled(),
                    }));
                }
                self.swallow_gesture = false;
            }
            GestureEvent::Pinch(GesturePinchEvent::Begin(e)) => {
                self.pinch_rotation = 0.0;
                self.swallow_gesture = held_off;
                if !held_off {
                    self.send(InputCmd::Gesture(GestureCmd::PinchBegin {
                        fingers: e.finger_count() as u32,
                    }));
                }
            }
            GestureEvent::Pinch(GesturePinchEvent::Update(e)) => {
                // libinput reports rotation per step; the protocol wants the
                // total since the pinch began.
                self.pinch_rotation += e.angle_delta();
                if !self.swallow_gesture {
                    self.send(InputCmd::Gesture(GestureCmd::PinchUpdate {
                        dx: e.dx(),
                        dy: e.dy(),
                        scale: e.scale(),
                        rotation: self.pinch_rotation,
                    }));
                }
            }
            GestureEvent::Pinch(GesturePinchEvent::End(e)) => {
                if !self.swallow_gesture {
                    self.send(InputCmd::Gesture(GestureCmd::PinchEnd {
                        cancelled: e.cancelled(),
                    }));
                }
                self.swallow_gesture = false;
            }
            GestureEvent::Hold(GestureHoldEvent::Begin(e)) => {
                // One and two finger "holds" are just resting fingers.
                let fingers = e.finger_count() as u32;
                if fingers >= 3 && !held_off {
                    self.hold_open = true;
                    self.send(InputCmd::Gesture(GestureCmd::HoldBegin { fingers }));
                }
            }
            GestureEvent::Hold(GestureHoldEvent::End(e)) if self.hold_open => {
                self.hold_open = false;
                self.send(InputCmd::Gesture(GestureCmd::HoldEnd {
                    cancelled: e.cancelled(),
                }));
            }
            _ => {}
        }
    }

    // --- touchscreen -----------------------------------------------------------------

    fn touch(&mut self, t: TouchEvent) {
        match t {
            TouchEvent::Down(d) => {
                let slot = d.slot().map_or(-1, i64::from);
                if self.primary.is_none() {
                    self.primary = Some(slot);
                    self.ts_pos(
                        d.x_transformed(TOUCH_MAX as u32 + 1),
                        d.y_transformed(TOUCH_MAX as u32 + 1),
                    );
                    self.ts.key(BTN_TOUCH, true);
                    self.touch_dirty = true;
                }
            }
            TouchEvent::Motion(m) => {
                let slot = m.slot().map_or(-1, i64::from);
                if self.primary == Some(slot) {
                    self.ts_pos(
                        m.x_transformed(TOUCH_MAX as u32 + 1),
                        m.y_transformed(TOUCH_MAX as u32 + 1),
                    );
                    self.touch_dirty = true;
                }
            }
            TouchEvent::Up(u) => {
                let slot = u.slot().map_or(-1, i64::from);
                if self.primary == Some(slot) {
                    self.ts.key(BTN_TOUCH, false);
                    self.primary = None;
                    self.touch_dirty = true;
                }
            }
            TouchEvent::Cancel(_) => {
                if self.primary.take().is_some() {
                    self.ts.key(BTN_TOUCH, false);
                    self.touch_dirty = true;
                }
            }
            TouchEvent::Frame(_) if self.touch_dirty => {
                self.touch_dirty = false;
                let size = (
                    self.geom.comp_w.load(Ordering::Relaxed),
                    self.geom.comp_h.load(Ordering::Relaxed),
                );
                let mut out: Vec<touchscreen::Out> = Vec::new();
                self.ts.sync(Instant::now(), size, &mut out);
                self.emit_touch_out(out);
            }
            _ => {}
        }
    }

    fn ts_pos(&mut self, x: f64, y: f64) {
        self.ts
            .abs(touchscreen::ABS_X, (x as i32).clamp(0, TOUCH_MAX));
        self.ts
            .abs(touchscreen::ABS_Y, (y as i32).clamp(0, TOUCH_MAX));
    }

    fn emit_touch_out(&mut self, out: Vec<touchscreen::Out>) {
        if out.is_empty() {
            return;
        }
        let (w, h) = self.comp_size();
        emit_touch(&self.tx, out, &mut self.cx, &mut self.cy, w, h);
        self.geom.move_hw_cursor(self.cx, self.cy);
    }

    /// Fire touchscreen timers (long press, glide) that came due.
    fn tick_touchscreen(&mut self) {
        let mut out: Vec<touchscreen::Out> = Vec::new();
        self.ts.tick(Instant::now(), &mut out);
        self.emit_touch_out(out);
    }

    // --- tablet tool ------------------------------------------------------------

    fn move_tablet(&mut self, e: &impl TabletToolEventTrait) {
        let (w, h) = self.comp_size();
        let x = e.x_transformed(w.max(1) as u32);
        let y = e.y_transformed(h.max(1) as u32);
        self.move_abs_transformed(x, y);
    }

    fn release_tablet(&mut self) {
        if self.tip_down {
            self.tip_down = false;
            self.send(InputCmd::PointerButton {
                button: BTN_LEFT,
                pressed: false,
            });
        }
        for button in std::mem::take(&mut self.tablet_buttons) {
            self.send(InputCmd::PointerButton {
                button,
                pressed: false,
            });
        }
    }

    fn tablet(&mut self, t: TabletToolEvent) {
        match t {
            TabletToolEvent::Proximity(e) => match e.proximity_state() {
                ProximityState::In => self.move_tablet(&e),
                ProximityState::Out => self.release_tablet(),
            },
            TabletToolEvent::Axis(e) => self.move_tablet(&e),
            TabletToolEvent::Tip(e) => {
                self.move_tablet(&e);
                // Put the pointer under the tip before emitting the button edge.
                self.flush_motion();
                let down = e.tip_state() == TipState::Down;
                if down != self.tip_down {
                    self.tip_down = down;
                    self.send(InputCmd::PointerButton {
                        button: BTN_LEFT,
                        pressed: down,
                    });
                }
            }
            TabletToolEvent::Button(e) => {
                self.flush_motion();
                let button = map_tablet_button(e.button());
                let pressed = e.button_state() == ButtonState::Pressed;
                if pressed {
                    if !self.tablet_buttons.contains(&button) {
                        self.tablet_buttons.push(button);
                    }
                } else {
                    self.tablet_buttons.retain(|&b| b != button);
                }
                self.send(InputCmd::PointerButton { button, pressed });
            }
            _ => {}
        }
    }

    // --- tablet pad -------------------------------------------------------------

    fn tablet_pad(&mut self, p: TabletPadEvent) {
        let id = p.device().sysname().to_owned();
        match p {
            TabletPadEvent::Button(b) => {
                self.send(InputCmd::TabletPad(TabletPadCmd::Button {
                    id,
                    button: b.button_number(),
                    pressed: b.button_state() == ButtonState::Pressed,
                }));
            }
            TabletPadEvent::Ring(r) => {
                self.send(InputCmd::TabletPad(TabletPadCmd::Ring {
                    id,
                    ring: r.number(),
                    angle_deg: r.position(),
                    finger: r.source() == RingAxisSource::Finger,
                }));
            }
            TabletPadEvent::Strip(s) => {
                self.send(InputCmd::TabletPad(TabletPadCmd::Strip {
                    id,
                    strip: s.number(),
                    position: s.position(),
                    finger: s.source() == StripAxisSource::Finger,
                }));
            }
            _ => {}
        }
    }

    // --- session ------------------------------------------------------------------

    /// Never leave anything held across a VT switch.
    fn on_suspend(&mut self) {
        self.flush_motion();
        self.dwt.reset();
        self.pad_blocked = false;
        self.swallow_gesture = false;
        self.hold_open = false;
        self.release_tablet();
        if self.ts.is_down() {
            self.send(InputCmd::PointerButton {
                button: BTN_LEFT,
                pressed: false,
            });
        }
        self.ts.reset();
        self.primary = None;
        self.touch_dirty = false;
        // A modifier released on the other VT is never seen here.
        for (held, codes) in [
            (self.ctrl, [KEY_LEFTCTRL, KEY_RIGHTCTRL]),
            (self.alt, [KEY_LEFTALT, KEY_RIGHTALT]),
            (self.shift, [KEY_LEFTSHIFT, KEY_RIGHTSHIFT]),
        ] {
            if held {
                for code in codes {
                    self.send(InputCmd::Key {
                        keycode: u32::from(code),
                        mods: 0,
                        pressed: false,
                    });
                }
            }
        }
        self.ctrl = false;
        self.alt = false;
        self.shift = false;
    }

    fn on_resume(&mut self) {
        self.dwt.reset();
        self.pad_blocked = false;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        map_tablet_button, speed_from_pct, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_STYLUS, BTN_STYLUS2,
    };

    #[test]
    fn speed_maps_percent_onto_libinput_range() {
        assert_eq!(speed_from_pct(100), 0.0);
        assert_eq!(speed_from_pct(25), -0.75);
        assert_eq!(speed_from_pct(200), 0.5);
        assert_eq!(speed_from_pct(300), 1.0);
        // Out-of-range input is clamped like the config parser does.
        assert_eq!(speed_from_pct(0), -0.75);
        assert_eq!(speed_from_pct(9999), 1.0);
    }

    #[test]
    fn tablet_barrel_buttons_map_to_right_and_middle() {
        assert_eq!(map_tablet_button(BTN_STYLUS), BTN_RIGHT);
        assert_eq!(map_tablet_button(BTN_STYLUS2), BTN_MIDDLE);
        assert_eq!(map_tablet_button(BTN_LEFT), BTN_LEFT);
    }

    /// Opens the real libinput context on this machine (read-only: no grab,
    /// nothing is sent anywhere). Run by hand with
    /// `cargo test -p theia-host libinput_sees_real_devices -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs /dev/input access (input group) and a udev seat"]
    fn libinput_sees_real_devices() {
        super::LibinputInput::open().expect("libinput should see devices");
    }
}
