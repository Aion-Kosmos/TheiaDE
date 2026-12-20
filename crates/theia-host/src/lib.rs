//! theia-host — nested headless Wayland compositor.
//!
//! One client, fullscreen, no output backend. The hosted app commits
//! buffers; we hand them out as RGBA via `frames()`. Input flows the
//! other way: caller pushes `InputCmd`s, we route them through the seat.
//!
//! Runs alongside any other compositor by creating its own
//! `WAYLAND_DISPLAY` socket (default: `wayland-theia-0`).

use std::sync::mpsc;
use std::thread;

pub mod anim;
pub mod arrange;
pub mod background_effect;
pub mod blur;
pub mod cli;
pub mod config_set;
pub mod detile;
pub mod float;
pub mod font5x7;
pub mod idle_notify;
pub mod image_capture;
pub mod input;
pub mod input_backend;
pub mod ipc;
pub mod launcher;
pub mod layer_shell;
pub mod layout;
pub mod lockfile;
pub mod media;
pub mod output;
pub mod output_management;
pub mod palette;
pub mod power;
pub mod powermenu;
pub mod screencopy;
pub mod seat;
pub mod server;
pub mod session_env;
pub mod session_lock;
pub mod sink;
pub mod supervisor;
pub mod vt;
pub mod wallpaper;
pub mod wallpaper_chooser;

pub use input::InputCmd;
pub use input_backend::{InputBackend, InputCtx, InputGeometry};
pub use output::OutputBackend;
pub use sink::Frame;

/// Overrides for the shell plumbing. The defaults are what a real session
/// wants; tests and unusual setups set them instead of touching the process
/// environment.
#[derive(Clone, Default)]
pub struct ShellOptions {
    /// IPC socket path (default: `$XDG_RUNTIME_DIR/theia/ipc.sock`).
    pub ipc_socket: Option<std::path::PathBuf>,
    /// Binary the supervisor runs as `<exe> shell <name>` (default: this one).
    pub shell_exe: Option<std::path::PathBuf>,
    /// Layer-shell namespaces trusted without being supervisor children
    /// (`shell.trusted`): they may use the overlay layer and exclusive keyboard.
    pub trusted_namespaces: Vec<String>,
}

pub struct HostConfig {
    pub socket_name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Sync the host clipboard with clients (see `TheiaConfig::clipboard_sync`).
    pub clipboard_sync: bool,
    pub spawn: Option<Vec<String>>,
    pub wayland_debug: bool,
    pub keybinds: theia_config::Keybinds,
    pub background: [u8; 3],
    pub theme: theia_config::Theme,
    pub theme_name: theia_config::ThemeName,
    pub theme_mode: theia_config::ThemeMode,
    pub font: theia_config::FontSettings,
    pub bar: theia_config::BarConfig,
    pub notify: theia_config::NotifyConfig,
    pub osd: theia_config::OsdConfig,
    /// `[components]` — which on-demand shell pieces exist (lite mode).
    pub components: theia_config::ComponentsConfig,
    /// `[polkit]` — whether to run the supervised authentication agent.
    pub polkit: theia_config::PolkitConfig,
    /// `blur = { ... }` — see `theia_config::BlurConfig`.
    pub blur: theia_config::BlurConfig,
    /// `idle = { ... }` — see `theia_config::IdleConfig`.
    pub idle: theia_config::IdleConfig,
    /// `autostart = [...]`: commands run once at login (see `theia_config::TheiaConfig::autostart`).
    pub autostart: Vec<String>,
    /// Layout fresh workspaces start in (`default_layout` in config.toml).
    pub default_layout: theia_config::DefaultLayout,
    /// `[keyboard]` — XKB layout and key repeat.
    pub keyboard: theia_config::KeyboardConfig,
    pub shell: ShellOptions,
}

/// Signal handle returned by [`Host::spawn`]; flip via [`Host::stop`]
/// from any thread to request a clean shutdown of the compositor loop.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc as StdArc;

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            socket_name: "wayland-theia-0".to_string(),
            width: 1280,
            height: 720,
            fps: 60,
            clipboard_sync: true,
            spawn: None,
            wayland_debug: false,
            keybinds: theia_config::Keybinds::default(),
            background: [0x8c, 0x8c, 0x8c],
            theme: theia_config::Theme::for_name(theia_config::ThemeName::Default),
            theme_name: theia_config::ThemeName::Default,
            theme_mode: theia_config::ThemeMode::Dark,
            font: theia_config::FontSettings::default(),
            bar: theia_config::BarConfig::default(),
            notify: theia_config::NotifyConfig::default(),
            osd: theia_config::OsdConfig::default(),
            components: theia_config::ComponentsConfig::default(),
            polkit: theia_config::PolkitConfig::default(),
            blur: theia_config::BlurConfig::default(),
            idle: theia_config::IdleConfig::default(),
            autostart: Vec::new(),
            default_layout: theia_config::DefaultLayout::default(),
            keyboard: theia_config::KeyboardConfig::default(),
            shell: ShellOptions::default(),
        }
    }
}

pub struct Host {
    frames: mpsc::Receiver<Frame>,
    input: mpsc::Sender<InputCmd>,
    stop: StdArc<AtomicBool>,
    dpms: StdArc<AtomicBool>,
    _thread: thread::JoinHandle<()>,
}

impl Host {
    pub fn spawn(config: HostConfig) -> std::io::Result<Self> {
        let (frame_tx, frame_rx) = mpsc::channel::<Frame>();
        let (input_tx, input_rx) = mpsc::channel::<InputCmd>();
        let stop = StdArc::new(AtomicBool::new(false));
        let stop_t = stop.clone();
        let dpms = StdArc::new(AtomicBool::new(true));
        let dpms_t = dpms.clone();

        let handle = thread::Builder::new()
            .name("theia-host".into())
            .spawn(move || {
                if let Err(e) = server::run(
                    &config.socket_name,
                    config.width,
                    config.height,
                    config.fps,
                    config.clipboard_sync,
                    config.spawn,
                    config.wayland_debug,
                    frame_tx,
                    input_rx,
                    stop_t,
                    dpms_t,
                    config.keybinds,
                    config.background,
                    config.theme,
                    config.theme_name,
                    config.theme_mode,
                    config.font,
                    config.bar,
                    config.notify,
                    config.osd,
                    config.components,
                    config.polkit,
                    config.blur,
                    config.idle,
                    config.autostart,
                    config.default_layout,
                    config.keyboard,
                    config.shell,
                ) {
                    eprintln!("[theia-host] server exited: {e}");
                }
            })?;

        Ok(Self {
            frames: frame_rx,
            input: input_tx,
            stop,
            dpms,
            _thread: handle,
        })
    }

    pub fn frames(&self) -> &mpsc::Receiver<Frame> {
        &self.frames
    }

    pub fn send_input(&self, cmd: InputCmd) -> Result<(), mpsc::SendError<InputCmd>> {
        self.input.send(cmd)
    }

    /// Ask the compositor loop to exit on its next iteration.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Read/watch the DPMS display power state (true = on, false = powered down for idle).
    pub fn dpms_active(&self) -> StdArc<AtomicBool> {
        self.dpms.clone()
    }

    /// Clone the input sender for use on another thread.
    pub fn input_sender(&self) -> mpsc::Sender<InputCmd> {
        self.input.clone()
    }

    /// Clone the stop flag for use on another thread.
    pub fn stop_flag(&self) -> StdArc<AtomicBool> {
        self.stop.clone()
    }
}
