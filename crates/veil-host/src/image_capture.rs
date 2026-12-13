//! `ext-image-capture-source-v1` + `ext-image-copy-capture-v1`: the standard
//! replacement for wlr-screencopy (xdg-desktop-portal-wlr, OBS, wf-recorder,
//! grim ≥ 1.5 pick it up when it is advertised). Smithay 0.7 has no server
//! side for these (it is on its master branch only), so this sits directly on
//! the `wayland-protocols` bindings, next to `screencopy.rs`, and shares its
//! pixel path.
//!
//! Source of pixels: the last frame `ship_frame` handed to the render thread
//! (`Monitor::prev_frame`), so a capture never re-renders.
//!
//! Scope, on purpose:
//! - Output sources only. A toplevel source needs `ext-foreign-toplevel-list`,
//!   which Veil does not offer yet.
//! - shm buffers, format `Xrgb8888` (mandatory for every `wl_shm`). No
//!   dmabuf constraints are sent.
//! - The first frame of a session completes at once from the last frame, so a
//!   screenshot of a static screen works. Every later frame waits for the next
//!   frame shipped for that output (the protocol's "only when something
//!   changed"), and reports the whole buffer as damaged.
//! - A resized output re-announces its constraints; frames captured against
//!   the old ones fail with `buffer_constraints`.
//! - The cursor is drawn by the render side, not part of the shipped frame, so
//!   `paint_cursors` is accepted and has no effect, and a pointer cursor
//!   session is created but stopped at once.
//!
//! Privileged: not offered to sandboxed (security-context) clients.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use smithay::output::Output;
use smithay::wayland::shm::{with_buffer_contents, with_buffer_contents_mut};
use wayland_protocols::ext::image_capture_source::v1::server::{
    ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
    ext_output_image_capture_source_manager_v1::{self, ExtOutputImageCaptureSourceManagerV1},
};
use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_server::{
    protocol::{wl_buffer::WlBuffer, wl_output, wl_shm},
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::screencopy::{copy_region_xrgb, Region};
use crate::server::State;

const FORMAT: wl_shm::Format = wl_shm::Format::Xrgb8888;

use ext_image_copy_capture_frame_v1::FailureReason;

/// User data of an output source. `None`: the `wl_output` was inert (its
/// output is gone), so any session made from it stops at once.
pub struct SourceData {
    output: Option<Output>,
}

struct SessionInner {
    /// Buffer size last announced to the client.
    size: (u32, u32),
    /// The frame object handed out and not yet ready, failed or destroyed.
    frame: Option<ExtImageCopyCaptureFrameV1>,
    /// A frame was delivered: from here on a capture waits for a new one.
    delivered: bool,
    stopped: bool,
}

pub struct SessionData {
    output: Option<Output>,
    inner: Mutex<SessionInner>,
}

struct FrameInner {
    buffer: Option<WlBuffer>,
    captured: bool,
}

pub struct FrameData {
    session: ExtImageCopyCaptureSessionV1,
    inner: Mutex<FrameInner>,
}

pub struct CursorSessionData {
    session_made: AtomicBool,
}

struct Pending {
    frame: ExtImageCopyCaptureFrameV1,
    session: ExtImageCopyCaptureSessionV1,
    buffer: WlBuffer,
    output: Output,
    /// Output size the buffer was validated against.
    size: (u32, u32),
}

pub struct ImageCapture {
    pending: Vec<Pending>,
}

impl ImageCapture {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, ExtOutputImageCaptureSourceManagerV1, ()>(1, ());
        dh.create_global::<State, ExtImageCopyCaptureManagerV1, ()>(1, ());
        Self {
            pending: Vec::new(),
        }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
}

fn monitor_for(state: &State, output: &Output) -> Option<usize> {
    state
        .layer_outputs
        .iter()
        .position(|x| x == output)
        .filter(|i| *i < state.monitors.len())
}

fn announce(session: &ExtImageCopyCaptureSessionV1, (w, h): (u32, u32)) {
    session.buffer_size(w, h);
    session.shm_format(FORMAT);
    session.done();
}

/// The frame is over (ready, failed or destroyed): the session may hand out
/// the next one.
fn release_slot(session: &ExtImageCopyCaptureSessionV1, frame: &ExtImageCopyCaptureFrameV1) {
    if let Some(sd) = session.data::<SessionData>() {
        let mut inner = sd.inner.lock().unwrap();
        if inner.frame.as_ref() == Some(frame) {
            inner.frame = None;
        }
    }
}

fn fail(p_session: &ExtImageCopyCaptureSessionV1, frame: &ExtImageCopyCaptureFrameV1, why: FailureReason) {
    frame.failed(why);
    release_slot(p_session, frame);
}

fn stop(session: &ExtImageCopyCaptureSessionV1) {
    if let Some(sd) = session.data::<SessionData>() {
        let mut inner = sd.inner.lock().unwrap();
        if inner.stopped {
            return;
        }
        inner.stopped = true;
    }
    session.stopped();
}

fn send_ready(frame: &ExtImageCopyCaptureFrameV1, (w, h): (u32, u32)) {
    frame.transform(wl_output::Transform::Normal);
    frame.damage(0, 0, w as i32, h as i32);
    // CLOCK_MONOTONIC: the clock `wp_presentation` advertises.
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    let secs = ts.tv_sec as u64;
    frame.presentation_time((secs >> 32) as u32, secs as u32, ts.tv_nsec as u32);
    frame.ready();
}

/// Write `src` (the output's RGBA frame, `sw`×`sh`) into `p`'s buffer, then
/// answer `ready` or `failed`.
fn complete(p: &Pending, src: &[u8], sw: u32, sh: u32) {
    let region = Region {
        x: 0,
        y: 0,
        w: sw,
        h: sh,
    };
    let ok = with_buffer_contents_mut(&p.buffer, |ptr, len, d| {
        let off = d.offset.max(0) as usize;
        if off >= len {
            return false;
        }
        // SAFETY: `ptr..ptr + len` is the mapped shm pool that smithay hands
        // us for exactly this call; `off < len` was just checked.
        let dst = unsafe { std::slice::from_raw_parts_mut(ptr.add(off), len - off) };
        copy_region_xrgb(src, sw, sh, &region, dst, d.stride.max(0) as usize)
    })
    .unwrap_or(false);
    if ok {
        if let Some(sd) = p.session.data::<SessionData>() {
            sd.inner.lock().unwrap().delivered = true;
        }
        send_ready(&p.frame, (sw, sh));
        release_slot(&p.session, &p.frame);
    } else {
        tracing::debug!("ext-image-copy-capture: could not fill the client buffer");
        fail(&p.session, &p.frame, FailureReason::Unknown);
    }
}

/// Called by `ship_frame` with each finished frame: completes the captures
/// waiting on that output.
pub fn on_frame_shipped(state: &mut State, idx: usize, frame: &Arc<Vec<u8>>, w: u32, h: u32) {
    let waiting = std::mem::take(&mut state.image_capture.pending);
    for p in waiting {
        if !p.frame.is_alive() {
            continue;
        }
        if !p.session.is_alive() {
            p.frame.failed(FailureReason::Stopped);
            continue;
        }
        if monitor_for(state, &p.output) != Some(idx) {
            state.image_capture.pending.push(p);
            continue;
        }
        if p.size != (w, h) {
            // The output was resized since the capture was asked for.
            if let Some(sd) = p.session.data::<SessionData>() {
                sd.inner.lock().unwrap().size = (w, h);
            }
            announce(&p.session, (w, h));
            fail(&p.session, &p.frame, FailureReason::BufferConstraints);
            continue;
        }
        complete(&p, frame, w, h);
    }
}

fn handle_capture(
    state: &mut State,
    frame: &ExtImageCopyCaptureFrameV1,
    data: &FrameData,
    buffer: WlBuffer,
) {
    let session = &data.session;
    let Some(sd) = session.data::<SessionData>() else {
        frame.failed(FailureReason::Unknown);
        return;
    };
    if sd.inner.lock().unwrap().stopped {
        fail(session, frame, FailureReason::Stopped);
        return;
    }
    let Some((output, idx)) = sd
        .output
        .clone()
        .and_then(|o| monitor_for(state, &o).map(|i| (o, i)))
    else {
        // The output is gone.
        fail(session, frame, FailureReason::Stopped);
        stop(session);
        return;
    };
    let (w, h) = (state.monitors[idx].output_w, state.monitors[idx].output_h);
    {
        let mut inner = sd.inner.lock().unwrap();
        if inner.size != (w, h) {
            inner.size = (w, h);
            drop(inner);
            announce(session, (w, h));
            fail(session, frame, FailureReason::BufferConstraints);
            return;
        }
    }
    let fits = with_buffer_contents(&buffer, |_, _, d| {
        d.format == FORMAT
            && d.width as u32 == w
            && d.height as u32 == h
            && d.stride >= (w * 4) as i32
            && d.offset >= 0
    })
    .unwrap_or(false);
    if !fits {
        fail(session, frame, FailureReason::BufferConstraints);
        return;
    }
    let p = Pending {
        frame: frame.clone(),
        session: session.clone(),
        buffer,
        output,
        size: (w, h),
    };
    let first = !sd.inner.lock().unwrap().delivered;
    if first {
        if let Some(src) = &state.monitors[idx].prev_frame {
            complete(&p, src, w, h);
            return;
        }
        // Nothing shipped yet: wait for the first frame, and make sure one is
        // coming.
        crate::server::mark_dirty_full(state);
    }
    state.image_capture.pending.push(p);
}

// ── globals ────────────────────────────────────────────────────────────────

impl GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, (), State> for State {
    fn can_view(client: Client, &(): &()) -> bool {
        crate::server::client_is_trusted(&client)
    }
    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }
}

impl GlobalDispatch<ExtImageCopyCaptureManagerV1, (), State> for State {
    fn can_view(client: Client, &(): &()) -> bool {
        crate::server::client_is_trusted(&client)
    }
    fn bind(
        _state: &mut State,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        (): &(),
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, ());
    }
}

// ── sources ────────────────────────────────────────────────────────────────

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, (), State> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        _manager: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let ext_output_image_capture_source_manager_v1::Request::CreateSource {
            source,
            output,
        } = request
        {
            data_init.init(
                source,
                SourceData {
                    output: Output::from_resource(&output),
                },
            );
        }
    }
}

impl Dispatch<ExtImageCaptureSourceV1, SourceData, State> for State {
    fn request(
        _state: &mut State,
        _client: &Client,
        _source: &ExtImageCaptureSourceV1,
        _request: ext_image_capture_source_v1::Request,
        _data: &SourceData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        // Only `destroy`.
    }
}

// ── sessions ───────────────────────────────────────────────────────────────

fn new_session(
    state: &State,
    data_init: &mut DataInit<'_, State>,
    id: New<ExtImageCopyCaptureSessionV1>,
    output: Option<Output>,
    stopped: bool,
) -> ExtImageCopyCaptureSessionV1 {
    let size = output
        .as_ref()
        .and_then(|o| monitor_for(state, o))
        .map(|i| (state.monitors[i].output_w, state.monitors[i].output_h))
        .filter(|&(w, h)| w > 0 && h > 0);
    let session = data_init.init(
        id,
        SessionData {
            output,
            inner: Mutex::new(SessionInner {
                size: size.unwrap_or((0, 0)),
                frame: None,
                delivered: false,
                stopped: stopped || size.is_none(),
            }),
        },
    );
    match size {
        Some(s) if !stopped => announce(&session, s),
        _ => session.stopped(),
    }
    session
}

impl Dispatch<ExtImageCopyCaptureManagerV1, (), State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        manager: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        (): &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            ext_image_copy_capture_manager_v1::Request::CreateSession {
                session,
                source,
                options,
            } => {
                let output = source.data::<SourceData>().and_then(|s| s.output.clone());
                let session = new_session(state, data_init, session, output, false);
                if matches!(options, WEnum::Unknown(_)) {
                    manager.post_error(
                        ext_image_copy_capture_manager_v1::Error::InvalidOption,
                        "unknown option bits",
                    );
                    stop(&session);
                }
            }
            ext_image_copy_capture_manager_v1::Request::CreatePointerCursorSession {
                session,
                ..
            } => {
                data_init.init(
                    session,
                    CursorSessionData {
                        session_made: AtomicBool::new(false),
                    },
                );
            }
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, CursorSessionData, State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        cursor: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        data: &CursorSessionData,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let ext_image_copy_capture_cursor_session_v1::Request::GetCaptureSession { session } =
            request
        {
            // The cursor never enters a capture (see the module docs), so
            // there is nothing to capture: stopped at once.
            new_session(state, data_init, session, None, true);
            if data.session_made.swap(true, Ordering::Relaxed) {
                cursor.post_error(
                    ext_image_copy_capture_cursor_session_v1::Error::DuplicateSession,
                    "the cursor session already has a capture session",
                );
            }
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, SessionData, State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        session: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        data: &SessionData,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            ext_image_copy_capture_session_v1::Request::CreateFrame { frame } => {
                // A new_id must always be initialised, even when the request
                // is a protocol error.
                let frame = data_init.init(
                    frame,
                    FrameData {
                        session: session.clone(),
                        inner: Mutex::new(FrameInner {
                            buffer: None,
                            captured: false,
                        }),
                    },
                );
                let mut inner = data.inner.lock().unwrap();
                if inner.frame.as_ref().is_some_and(Resource::is_alive) {
                    drop(inner);
                    session.post_error(
                        ext_image_copy_capture_session_v1::Error::DuplicateFrame,
                        "the previous frame of this session is still in flight",
                    );
                    return;
                }
                inner.frame = Some(frame);
            }
            ext_image_copy_capture_session_v1::Request::Destroy => {
                // Frames still waiting on this session can never be served.
                let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut state.image_capture.pending)
                    .into_iter()
                    .partition(|p| &p.session == session);
                state.image_capture.pending = keep;
                for p in gone {
                    p.frame.failed(FailureReason::Stopped);
                }
            }
            _ => {}
        }
    }
}

// ── frames ─────────────────────────────────────────────────────────────────

impl Dispatch<ExtImageCopyCaptureFrameV1, FrameData, State> for State {
    fn request(
        state: &mut State,
        _client: &Client,
        frame: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        data: &FrameData,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use ext_image_copy_capture_frame_v1::{Error, Request};
        let already = |frame: &ExtImageCopyCaptureFrameV1| {
            frame.post_error(Error::AlreadyCaptured, "the frame was already captured");
        };
        match request {
            Request::AttachBuffer { buffer } => {
                let mut inner = data.inner.lock().unwrap();
                if inner.captured {
                    drop(inner);
                    already(frame);
                } else {
                    inner.buffer = Some(buffer);
                }
            }
            Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if data.inner.lock().unwrap().captured {
                    already(frame);
                } else if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    frame.post_error(Error::InvalidBufferDamage, "invalid buffer damage");
                }
                // The whole buffer is rewritten every time, so the damage the
                // client names is only a hint we never need.
            }
            Request::Capture => {
                let mut inner = data.inner.lock().unwrap();
                if inner.captured {
                    drop(inner);
                    already(frame);
                    return;
                }
                let Some(buffer) = inner.buffer.clone() else {
                    drop(inner);
                    frame.post_error(Error::NoBuffer, "capture without an attached buffer");
                    return;
                };
                inner.captured = true;
                drop(inner);
                handle_capture(state, frame, data, buffer);
            }
            Request::Destroy => {
                state.image_capture.pending.retain(|p| &p.frame != frame);
                release_slot(&data.session, frame);
            }
            _ => {}
        }
    }
}
