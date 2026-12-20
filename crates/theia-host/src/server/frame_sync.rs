//! `wp_fifo_v1` and `wp_commit_timing_v1`.
//!
//! Both are *managed* by Smithay: a commit that asks to wait (on the previous
//! barrier, or for a timestamp) gets a `Blocker` and is held back. Smithay
//! never releases those on its own, so releasing them is this file's whole
//! job, and getting it wrong freezes clients:
//!
//! - fifo: a barrier set by a commit is signalled once that content has been
//!   composited, i.e. right after the frame callbacks of the tick that drew
//!   it (`release_after_present`). A barrier that outlives its frame (nothing
//!   to draw, so nothing will ever present it) is signalled by `tick` once
//!   the compositor is idle, so a client can never wait on a frame that is
//!   not coming.
//! - commit timing: a commit stamped for time T is released once the next
//!   frame is due at or after T (`now + composite_interval`, on
//!   CLOCK_MONOTONIC, which is the clock `wp_presentation` advertises).
//!
//! Releasing a blocker only flips its state: the held commits are applied by
//! `CompositorClientState::blocker_cleared`, called once per affected client.

use super::*;
use smithay::utils::{Monotonic, Time};
use smithay::wayland::commit_timing::{CommitTimerBarrierStateUserData, CommitTimingManagerState};
use smithay::wayland::fifo::{FifoBarrierCachedState, FifoManagerState};

pub struct FrameSync {
    _fifo: Option<FifoManagerState>,
    _commit_timing: Option<CommitTimingManagerState>,
    /// Last idle sweep, so the 8 ms tick does not walk every surface each time.
    last_sweep: Instant,
}

impl FrameSync {
    /// `THEIA_NO_FIFO=1` / `THEIA_NO_COMMIT_TIMING=1` leave the matching global
    /// out. Both change how clients pace their commits, so these are the
    /// switches for an A/B when frame rate or CPU use looks off.
    pub fn new(dh: &DisplayHandle) -> Self {
        let off = |var: &str| std::env::var_os(var).is_some_and(|v| v != "0");
        Self {
            _fifo: (!off("THEIA_NO_FIFO")).then(|| FifoManagerState::new::<State>(dh)),
            _commit_timing: (!off("THEIA_NO_COMMIT_TIMING"))
                .then(|| CommitTimingManagerState::new::<State>(dh)),
            last_sweep: Instant::now(),
        }
    }
}

smithay::delegate_fifo!(State);
smithay::delegate_commit_timing!(State);

/// What one sweep over the surface trees released.
#[derive(Default)]
struct Released {
    clients: Vec<Client>,
    /// A commit timer is still waiting for a later frame.
    timers_pending: bool,
}

impl Released {
    fn note(&mut self, surface: &WlSurface) {
        if let Some(c) = surface.client() {
            if !self.clients.iter().any(|x| x.id() == c.id()) {
                self.clients.push(c);
            }
        }
    }
}

/// Signal what is due on `surface`'s tree (the surface, its subsurfaces).
fn sweep_tree(surface: &WlSurface, fifo: bool, deadline: Time<Monotonic>, out: &mut Released) {
    with_surface_tree_downward(
        surface,
        (),
        |_, _, &()| TraversalAction::DoChildren(()),
        |surf, states, &()| {
            let mut released = false;
            if fifo {
                let barrier = states
                    .cached_state
                    .get::<FifoBarrierCachedState>()
                    .current()
                    .barrier
                    .take();
                if let Some(b) = barrier.filter(|b| !b.is_signaled()) {
                    b.signal();
                    released = true;
                }
            }
            if let Some(timers) = states.data_map.get::<CommitTimerBarrierStateUserData>() {
                let mut t = timers.lock().unwrap();
                released |= t.signal_until(deadline);
                out.timers_pending |= t.next_deadline().is_some();
            }
            if released {
                out.note(surf);
            }
        },
        |_, _, &()| true,
    );
}

fn sweep(state: &mut State, surfaces: &[WlSurface], fifo: bool) -> bool {
    // The next frame is due one composite period from now: commits stamped up
    // to then are allowed into it.
    let deadline =
        Time::<Monotonic>::from(super::compose::monotonic_now() + state.composite_interval);
    let mut out = Released::default();
    for s in surfaces {
        sweep_tree(s, fifo, deadline, &mut out);
        for (popup, _) in PopupManager::popups_for_surface(s) {
            sweep_tree(popup.wl_surface(), fifo, deadline, &mut out);
        }
    }
    let dh = state.display_handle.clone();
    for client in &out.clients {
        let cs = state.client_compositor_state(client);
        cs.blocker_cleared(state, &dh);
    }
    out.timers_pending
}

/// After a frame was composited and its callbacks sent: that content is out,
/// so its fifo barriers clear and due commit timers fire.
pub(super) fn release_after_present(state: &mut State, surfaces: &[WlSurface]) {
    sweep(state, surfaces, true);
    state.frame_sync.last_sweep = Instant::now();
}

/// Every tick, before compositing. Returns `true` while a commit timer is
/// waiting, so the tick stays fast enough to hit its timestamp.
///
/// Commit timers are checked every period. fifo barriers are only released
/// here when nothing is waiting to be drawn (`!dirty`): then every committed
/// frame is already on screen and no later composite will present them.
pub(super) fn tick(state: &mut State) -> bool {
    if state.frame_sync.last_sweep.elapsed() < state.composite_interval {
        return false;
    }
    state.frame_sync.last_sweep = Instant::now();
    let surfaces = super::compose::frame_surfaces(state);
    let idle = !state.dirty;
    sweep(state, &surfaces, idle)
}
