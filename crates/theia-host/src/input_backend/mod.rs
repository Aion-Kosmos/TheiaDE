//! Input abstraction — Combo 2.
//!
//! theia-host runs in two worlds:
//!   * under a window manager / over SSH, reading the host terminal's
//!     escape-sequence input via crossterm;
//!   * on a bare TTY, reading raw `/dev/input/event*` devices via evdev.
//!
//! Both produce [`InputCmd`]s pushed into the same host channel, so the
//! compositor side never knows which backend is driving it. A backend owns
//! its own blocking loop on a dedicated thread — call [`detect`] to pick one,
//! then [`InputBackend::run`] it with an [`InputCtx`].

use crate::input::InputCmd;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

mod crossterm_input;
mod dwt;
mod evdev_input;
mod libinput_input;
mod sysrq;
mod tablet;
mod touchpad;
mod touchscreen;

pub use crossterm_input::CrosstermInput;
pub use dwt::set_config as set_dwt_config;
pub use evdev_input::EvdevInput;
pub use libinput_input::{set_click_method, LibinputInput};
pub use touchpad::set_config as set_touchpad_config;

/// Shared, mutable view geometry used to map pointer coordinates.
///
/// Terminal mode tracks both cell grid and pixel size (cells → pixels);
/// evdev mode only cares about the pixel extent for cursor clamping.
pub struct InputGeometry {
    pub cols: AtomicU16,
    pub rows: AtomicU16,
    pub comp_w: AtomicU32,
    pub comp_h: AtomicU32,
    /// Where the monitors are inside the `comp_w` x `comp_h` box. Empty until
    /// output detection finishes (and for the terminal backend), which means
    /// "the whole box is usable".
    rects: std::sync::RwLock<Vec<crate::layout::Rect>>,
    /// The display's cursor plane, once known. The input thread moves it
    /// itself so the pointer never waits on the compositor thread.
    hw_cursor: std::sync::RwLock<Option<Arc<crate::output::hwcursor::HwCursor>>>,
}

impl InputGeometry {
    pub fn new(cols: u16, rows: u16, comp_w: u32, comp_h: u32) -> Arc<Self> {
        Arc::new(Self {
            cols: AtomicU16::new(cols),
            rows: AtomicU16::new(rows),
            comp_w: AtomicU32::new(comp_w),
            comp_h: AtomicU32::new(comp_h),
            rects: std::sync::RwLock::new(Vec::new()),
            hw_cursor: std::sync::RwLock::new(None),
        })
    }

    /// Publish the monitor rectangles for [`Self::step`].
    pub fn set_monitor_rects(&self, rects: Vec<crate::layout::Rect>) {
        if let Ok(mut r) = self.rects.write() {
            *r = rects;
        }
    }

    /// Hand over the hardware cursor (see [`Self::move_hw_cursor`]).
    pub fn set_hw_cursor(&self, hw: Arc<crate::output::hwcursor::HwCursor>) {
        if let Ok(mut g) = self.hw_cursor.write() {
            *g = Some(hw);
        }
    }

    /// Move the hardware cursor to the pointer at layout position `(x, y)`.
    /// A no-op without a hardware cursor or known monitors.
    pub fn move_hw_cursor(&self, x: i32, y: i32) {
        let Ok(hw) = self.hw_cursor.read() else {
            return;
        };
        let Some(hw) = hw.as_ref() else {
            return;
        };
        let Ok(rects) = self.rects.read() else {
            return;
        };
        let idx = rects
            .iter()
            .position(|r| r.contains(x, y))
            .or_else(|| crate::arrange::nearest_index(&rects, x, y));
        if let Some(i) = idx {
            let r = &rects[i];
            let lx = (x - r.x).clamp(0, r.w.saturating_sub(1) as i32);
            let ly = (y - r.y).clamp(0, r.h.saturating_sub(1) as i32);
            hw.set_position(i, lx, ly);
        }
    }

    /// One pointer step from `from` to `to`: inside the `comp_w` x `comp_h`
    /// box, and (once monitors are known) on a real screen, sliding along
    /// edges instead of sticking. See `arrange::constrain`.
    pub fn step(&self, from: (i32, i32), to: (i32, i32)) -> (i32, i32) {
        let w = self.comp_w.load(Ordering::Relaxed) as i32;
        let h = self.comp_h.load(Ordering::Relaxed) as i32;
        let to = (to.0.clamp(0, w.max(1) - 1), to.1.clamp(0, h.max(1) - 1));
        match self.rects.read() {
            Ok(r) => crate::arrange::constrain(&r, from, to),
            Err(_) => to,
        }
    }
}

/// Everything a backend needs to run its loop.
pub struct InputCtx {
    /// Push translated events into the host compositor.
    pub tx: Sender<InputCmd>,
    /// Cleared to request CLI shutdown (ctrl-c, device gone).
    pub running: Arc<AtomicBool>,
    /// Mirror of `running` that also stops the compositor thread.
    pub host_stop: Arc<AtomicBool>,
    /// Live geometry for pointer mapping.
    pub geom: Arc<InputGeometry>,
}

/// A pluggable source of [`InputCmd`]s.
pub trait InputBackend: Send {
    /// Blocking event loop; returns when `ctx.running` is cleared. Consumes
    /// `self` so backends can move their device handles into the loop.
    fn run(self: Box<Self>, ctx: InputCtx);

    /// Human-readable backend name for logging.
    fn name(&self) -> &'static str;
}

/// Pick an input backend for the current environment.
///
/// Bare TTY (no `WAYLAND_DISPLAY`/`DISPLAY`, not SSH, and `/dev/input`
/// readable) → libinput, or evdev with `THEIA_INPUT=evdev` (the old reader,
/// kept as a fallback while libinput proves itself). Anything else →
/// crossterm. Construction can fail (permissions, no devices); libinput then
/// falls back to evdev, and evdev falls back to crossterm.
pub fn detect() -> Box<dyn InputBackend> {
    let ssh = std::env::var("SSH_CLIENT").is_ok() || std::env::var("SSH_TTY").is_ok();
    let wayland = std::env::var("WAYLAND_DISPLAY").is_ok();
    let x11 = std::env::var("DISPLAY").is_ok();
    let bare_tty = !ssh && !wayland && !x11;

    if bare_tty {
        let want_evdev =
            std::env::var("THEIA_INPUT").is_ok_and(|v| v.trim().eq_ignore_ascii_case("evdev"));
        if !want_evdev {
            match LibinputInput::open() {
                Ok(li) => {
                    eprintln!("[theia-host] input: libinput (bare TTY)");
                    return Box::new(li);
                }
                Err(e) => {
                    eprintln!("[theia-host] !! input: libinput unavailable: {e}");
                    eprintln!("[theia-host] !! falling back to evdev");
                }
            }
        }
        match EvdevInput::open() {
            Ok(ev) => {
                eprintln!("[theia-host] input: evdev (bare TTY)");
                return Box::new(ev);
            }
            Err(e) => {
                // On a bare TTY crossterm reads stdin, which gets nothing once
                // we're in graphics mode — so this fallback means NO input.
                // Make the cause and fix loud rather than silently dead.
                eprintln!("[theia-host] !! input: evdev unavailable: {e}");
                eprintln!("[theia-host] !! keyboard/mouse will NOT work on this TTY.");
                eprintln!("[theia-host] !! fix: add yourself to the 'input' group:");
                eprintln!("[theia-host] !!      sudo usermod -aG input $USER   (then re-login)");
            }
        }
    }

    eprintln!("[theia-host] input: crossterm (terminal)");
    Box::new(CrosstermInput::new())
}

/// Compositor pixel extent from the controlling terminal, via TIOCGWINSZ.
pub(crate) fn term_pixel_size() -> Option<(u32, u32)> {
    let mut winsz: libc::winsize = unsafe { std::mem::zeroed() };
    let ret = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut winsz) };
    if ret == 0 && winsz.ws_xpixel > 0 && winsz.ws_ypixel > 0 {
        Some((winsz.ws_xpixel as u32, winsz.ws_ypixel as u32))
    } else {
        None
    }
}
