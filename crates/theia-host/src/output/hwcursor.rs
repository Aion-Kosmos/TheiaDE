//! Hardware cursor plane.
//!
//! The pointer used to be painted into every composited frame, so it moved at
//! the frame rate plus a page flip behind, and stuttered whenever a frame ran
//! long. The display controller can instead overlay a small cursor image at a
//! position set with one cheap ioctl, independent of the frame in flight.
//!
//! The compositor thread owns the pointer, so it drives this directly: it
//! holds a `dup` of each card's DRM fd (same open file, so same master status
//! as the output thread) and calls [`HwCursor::update`] from the input
//! handler. Everything here is best effort. Any failure (no master during a
//! VT switch, a driver without a cursor plane) is reported to the caller as
//! `false`/"not applied", and the compositor falls back to drawing the
//! cursor in software, which is exactly the old behaviour.

use drm::buffer::DrmFourcc;
use drm::control::{crtc, dumbbuffer::DumbBuffer, Device as ControlDevice};
use drm::{Device as DrmDevice, DriverCapability};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Mutex;

struct Dup(OwnedFd);

impl AsFd for Dup {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}
impl DrmDevice for Dup {}
impl ControlDevice for Dup {}

struct CardCursor {
    dev: Dup,
    buf: DumbBuffer,
}

/// A cursor image: premultiplied RGBA (the compositor's surface format),
/// `w`x`h`, with its hotspot.
pub struct Sprite<'a> {
    pub rgba: &'a [u8],
    pub w: u32,
    pub h: u32,
    pub hot: (i32, i32),
}

struct Inner {
    cards: Vec<CardCursor>,
    /// Monitor the cursor plane is currently enabled on.
    shown_on: Option<usize>,
    hot: (i32, i32),
    has_image: bool,
    /// Something failed or the display was re-programmed: re-enable the plane
    /// before the next move.
    needs_apply: bool,
    /// Position last set by the input thread: (monitor, x, y) in that
    /// monitor's pixels, hotspot not yet subtracted. When present it is
    /// authoritative: the compositor thread may be busy (a window opening, a
    /// big repaint) and its own idea of the pointer lags behind.
    ext: Option<(usize, i32, i32)>,
}

pub struct HwCursor {
    /// Largest image the planes take (square side in pixels).
    size: u32,
    /// `(card index, crtc)` per compositor monitor index.
    heads: Vec<(usize, crtc::Handle)>,
    inner: Mutex<Inner>,
}

impl std::fmt::Debug for HwCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HwCursor")
            .field("size", &self.size)
            .field("heads", &self.heads.len())
            .finish()
    }
}

// The legacy cursor ioctls are marked deprecated by the drm crate, but every
// driver implements them (atomic drivers emulate them on the cursor plane),
// and unlike atomic commits they need no shared state with the output
// thread's page flips, which is what lets the compositor thread move the
// cursor on its own.
#[allow(deprecated)]
impl HwCursor {
    /// Build from one dup'd fd per card and the `(card, crtc)` of each monitor.
    /// `None` if any card cannot give us a cursor buffer.
    pub fn new(fds: Vec<OwnedFd>, heads: Vec<(usize, crtc::Handle)>) -> Option<Self> {
        if fds.is_empty() || heads.is_empty() {
            return None;
        }
        let devs: Vec<Dup> = fds.into_iter().map(Dup).collect();
        let size = devs
            .iter()
            .map(|d| {
                let w = d.get_driver_capability(DriverCapability::CursorWidth);
                let h = d.get_driver_capability(DriverCapability::CursorHeight);
                match (w, h) {
                    (Ok(w), Ok(h)) if w > 0 && h > 0 => w.min(h).min(256) as u32,
                    _ => 64,
                }
            })
            .min()
            .unwrap_or(64);
        let mut cards = Vec::new();
        for dev in devs {
            let buf = dev
                .create_dumb_buffer((size, size), DrmFourcc::Argb8888, 32)
                .map_err(|e| eprintln!("[theia-host] hw cursor: no dumb buffer: {e}"))
                .ok()?;
            cards.push(CardCursor { dev, buf });
        }
        Some(Self {
            size,
            heads,
            inner: Mutex::new(Inner {
                cards,
                shown_on: None,
                hot: (0, 0),
                has_image: false,
                needs_apply: true,
                ext: None,
            }),
        })
    }

    /// Largest cursor image (width and height) the hardware takes.
    pub fn max_size(&self) -> u32 {
        self.size
    }

    /// The display was re-programmed or DRM master came back: put the plane
    /// state back on the next [`update`](Self::update).
    pub fn invalidate(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.needs_apply = true;
        }
    }

    /// The plane must be re-enabled before the next move (after a display
    /// re-program, a VT switch, or a driver error).
    pub fn needs_apply(&self) -> bool {
        self.inner.lock().map_or(true, |g| g.needs_apply)
    }

    /// Replace the cursor image (`None` = no cursor). `false` if it could not
    /// be uploaded (too big, or a driver error); the caller then draws it in
    /// software.
    pub fn set_image(&self, sprite: Option<Sprite<'_>>) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let side = self.size as usize;
        let ok = match &sprite {
            None => true,
            Some(s) => s.w as usize <= side && s.h as usize <= side && s.w > 0 && s.h > 0,
        };
        if !ok {
            return false;
        }
        for c in &mut g.cards {
            let mapped = c.dev.map_dumb_buffer(&mut c.buf);
            let Ok(mut map) = mapped else {
                return false;
            };
            let dst: &mut [u8] = map.as_mut();
            dst.fill(0);
            if let Some(s) = &sprite {
                let pitch = side * 4;
                for y in 0..s.h as usize {
                    for x in 0..s.w as usize {
                        let i = (y * s.w as usize + x) * 4;
                        let Some(px) = s.rgba.get(i..i + 4) else {
                            continue;
                        };
                        // RGBA bytes in, ARGB8888 little-endian (B,G,R,A) out.
                        let o = y * pitch + x * 4;
                        dst[o] = px[2];
                        dst[o + 1] = px[1];
                        dst[o + 2] = px[0];
                        dst[o + 3] = px[3];
                    }
                }
            }
        }
        g.has_image = sprite.is_some();
        g.hot = sprite.as_ref().map_or((0, 0), |s| s.hot);
        g.needs_apply = true;
        true
    }

    /// Pointer moved, reported by the input thread (which never blocks on
    /// compositing). `(x, y)` are in `monitor`'s own pixels. This is what keeps
    /// the cursor smooth while the compositor thread is busy.
    pub fn set_position(&self, monitor: usize, x: i32, y: i32) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        g.ext = Some((monitor, x, y));
        self.apply(&mut g, Some(monitor), x, y)
    }

    /// Show the cursor on `monitor` with its hotspot at `(x, y)` in that
    /// monitor's own pixels, or hide it (`None`). If the input thread has
    /// reported a position it wins over `(monitor, x, y)`: this call then only
    /// brings the image and the enabled plane up to date. `false` on any
    /// driver error; the next call retries from scratch.
    pub fn update(&self, monitor: Option<usize>, x: i32, y: i32) -> bool {
        let Ok(mut g) = self.inner.lock() else {
            return false;
        };
        let (monitor, x, y) = match (monitor, g.ext) {
            (Some(_), Some((m, ex, ey))) => (Some(m), ex, ey),
            _ => (monitor, x, y),
        };
        self.apply(&mut g, monitor, x, y)
    }

    fn apply(&self, g: &mut Inner, monitor: Option<usize>, x: i32, y: i32) -> bool {
        let want = monitor.filter(|&m| m < self.heads.len() && g.has_image);
        if g.needs_apply || g.shown_on != want {
            let mut all_ok = true;
            // Disable it everywhere except where it should be, then enable
            // it there with the current image.
            for (i, &(card, crtc)) in self.heads.iter().enumerate() {
                let c = &g.cards[card];
                let r = if Some(i) == want {
                    c.dev.set_cursor2(crtc, Some(&c.buf), g.hot)
                } else if g.shown_on == Some(i) || g.needs_apply {
                    c.dev.set_cursor(crtc, Option::<&DumbBuffer>::None)
                } else {
                    Ok(())
                };
                all_ok &= r.is_ok();
            }
            if !all_ok {
                g.shown_on = None;
                g.needs_apply = true;
                return false;
            }
            g.shown_on = want;
            g.needs_apply = false;
        }
        if let Some(m) = want {
            let (card, crtc) = self.heads[m];
            let (hx, hy) = g.hot;
            if g.cards[card].dev.move_cursor(crtc, (x - hx, y - hy)).is_err() {
                g.needs_apply = true;
                return false;
            }
        }
        true
    }
}
