use std::path::{Path, PathBuf};
use toml::{Table, Value};

pub mod schema;
mod types;
pub mod wire;
pub mod writer;
pub mod xdg_autostart;
#[allow(unused_imports)]
pub use types::*;
mod keybinds;
#[allow(unused_imports)]
pub use keybinds::*;
mod theme;
#[allow(unused_imports)]
pub use theme::*;
mod sections;
#[allow(unused_imports)]
pub use sections::*;
mod parse;
#[allow(unused_imports)]
pub use parse::*;
mod lint;
#[allow(unused_imports)]
pub use lint::*;
#[cfg(test)]
mod tests;

#[derive(Debug, Clone)]
pub struct TheiaConfig {
    pub quality: Quality,
    /// Compositor frame-rate cap. `0` = match the display's refresh rate.
    pub fps: u32,
    /// Offer the host compositor's clipboard to clients inside Theia, and push
    /// their copies back out (`clipboard_sync` in config.toml). Turn off for privacy.
    pub clipboard_sync: bool,
    /// `lite_mode` in config.toml: the master switch for modular components.
    /// Off (the default) every shell component runs and the per-component
    /// switches (`bar.shell`, `notify.shell`, `osd.shell`, `polkit.shell`) are
    /// ignored, so a half-edited file cannot leave a user without a bar. On,
    /// each switch decides. `parse_config` applies this: the component
    /// fields of a loaded `TheiaConfig` already hold the effective values.
    pub lite_mode: bool,
    /// Commands to run once at login, in order, each through `sh -c`
    /// (`autostart = ["nm-applet", "foot"]` in config.toml). Changes apply at
    /// the next login; a reload does not start anything.
    pub autostart: Vec<String>,
    /// Also run the apps in the XDG autostart directories (`autostart_xdg`).
    /// Off by default: existing installs would suddenly start apps.
    pub autostart_xdg: bool,
    /// DRM display-mode refresh selection (`refresh` in config.toml).
    pub refresh: RefreshPref,
    pub cage_timeout_secs: u32,
    pub input: bool,
    /// Whether to use GPU compute shaders for frame encoding (halfblock/luma).
    /// Defaults to true. Set `gpu_render = false` in config.toml to disable.
    pub gpu_render: bool,
    /// Which GPU to prefer when `gpu_render` is on: "high" (default) or "low".
    pub gpu_power: GpuPower,
    /// Layout every workspace starts in (`default_layout = "dwindle" |
    /// "scroller"` in config.toml). Default `Dwindle`.
    pub default_layout: DefaultLayout,
    pub keybinds: Keybinds,
    pub output: OutputPref,
    /// Bare background color (RGB), shown wherever no window covers —
    /// otherwise it's plain black, an actual void with zero windows open
    /// (which now happens on purpose, since the configured launcher shortcut
    /// lets you get there).
    /// `background = "#RRGGBB"`in config.toml. Defaults to a cement grey.
    pub background: [u8; 3],
    /// Resolved color set for launcher/help/sidebar chrome. `theme = "..."`
    /// in config.toml selects the preset; `background` above already carries
    /// the resolved override precedence (preset default, unless overridden).
    pub theme: Theme,
    /// Which preset `theme` came from — kept alongside the resolved colors
    /// purely for round-tripping to things like `theia-host probe`, which
    /// wants to display the name, not the raw color bytes.
    pub theme_name: ThemeName,
    /// `theme_mode` — only meaningful for `theme = "wallpaper"`.
    pub theme_mode: ThemeMode,
    /// The `[font]` table — see [`FontSettings`].
    pub font: FontSettings,
    /// The `[bar]` table — see `BarConfig`.
    pub bar: BarConfig,
    /// The `[notify]` table — see `NotifyConfig`.
    pub notify: NotifyConfig,
    /// The `[windows]` table — see `WindowsConfig`.
    pub windows: WindowsConfig,
    /// The `[osd]` table — see `OsdConfig`.
    pub osd: OsdConfig,
    /// The `[components]` table — see `ComponentsConfig`.
    pub components: ComponentsConfig,
    /// The `[polkit]` table — see `PolkitConfig`.
    pub polkit: PolkitConfig,
    /// The `[blur]` table — see `BlurConfig`.
    pub blur: BlurConfig,
    /// The `[idle]` table — see `IdleConfig`.
    pub idle: IdleConfig,
    /// The `[keyboard]` table — see `KeyboardConfig`.
    pub keyboard: KeyboardConfig,
    /// The `[touchpad]` table — see `TouchpadConfig`.
    pub touchpad: TouchpadConfig,
    /// The `[display."NAME"]` tables, by connector name — see `DisplayConfig`.
    pub displays: std::collections::BTreeMap<String, DisplayConfig>,
    pub screenshot: ScreenshotConfig,
    /// Static wallpaper, if configured.
    pub wallpaper: Option<WallpaperConfig>,
}

impl Default for TheiaConfig {
    /// The defaults. In the bare build the compositor's own extras start OFF
    /// and only the launcher is on: a user opts in to the bar, the power menu
    /// and the OSD (`[bar] enabled`, `[components] power`, `[osd] enabled`).
    fn default() -> Self {
        let mut cfg = Self::full_defaults();
        if is_bare() {
            cfg.bar.enabled = false;
            cfg.components.power = false;
            cfg.osd.enabled = false;
        }
        cfg
    }
}

impl TheiaConfig {
    fn full_defaults() -> Self {
        Self {
            quality: Quality::Auto,
            // 0 = match the display (so a 180 Hz panel is not capped to 60).
            fps: 0,
            clipboard_sync: true,
            lite_mode: false,
            autostart: Vec::new(),
            autostart_xdg: false,
            refresh: RefreshPref::Preferred,
            cage_timeout_secs: 8,
            input: true,
            gpu_render: true,
            gpu_power: GpuPower::High,
            default_layout: DefaultLayout::Dwindle,
            keybinds: Keybinds::default(),
            output: OutputPref::Auto,
            background: [0x8c, 0x8c, 0x8c],
            theme: Theme::for_name(ThemeName::Default),
            theme_name: ThemeName::Default,
            theme_mode: ThemeMode::Dark,
            font: FontSettings::default(),
            bar: BarConfig::default(),
            notify: NotifyConfig::default(),
            windows: WindowsConfig::default(),
            osd: OsdConfig::default(),
            components: ComponentsConfig::default(),
            polkit: PolkitConfig::default(),
            blur: BlurConfig::default(),
            idle: IdleConfig::default(),
            keyboard: KeyboardConfig::default(),
            touchpad: TouchpadConfig::default(),
            displays: Default::default(),
            screenshot: ScreenshotConfig::default(),
            wallpaper: None,
        }
    }
}

// ---- unknown-key warnings --------------------------------------------------
// The parsers read what they know and ignore the rest, so a typo (or a key the
// code never read, like the old `bar.apps`) used to fail silently. These
// tables mirror what the parsers above read; extend them with the parsers.

/// Parse `"#RRGGBB"` or `"RRGGBB"` into RGB bytes. `None` on anything else —
/// callers fall back to the default rather than erroring the whole config.
pub fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

impl TheiaConfig {
    /// Resolve the configured quality to a concrete mode. `Auto` runs the
    /// detector; `Sixel` (unimplemented) is treated like `Auto` with a warning.
    pub fn resolved_quality(&self) -> Quality {
        match self.quality {
            Quality::Auto => detect_quality(),
            Quality::Sixel => {
                eprintln!("[theia-config] quality = \"sixel\" is not implemented; auto-detecting");
                detect_quality()
            }
            ref q => q.clone(),
        }
    }
}

static BARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Mark this process as the `theia-bare` build (compositor only, no shell
/// components). Call once, first thing in `main`. It changes three things:
/// the config lives in `theia-bare` directories instead of `theia`, every
/// shell component is off whatever the file says, and `lite_mode` means
/// nothing (there is no shell to modularise).
pub fn set_bare(on: bool) {
    BARE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Is this the `theia-bare` build? See `set_bare`.
pub fn is_bare() -> bool {
    BARE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The directory name config lives under: `theia`, or `theia-bare`.
fn app_dir() -> &'static str {
    if is_bare() {
        "theia-bare"
    } else {
        "theia"
    }
}

/// Canonical config directory `$XDG_CONFIG_HOME/theia` or `~/.config/theia`
/// (`theia-bare` in the bare build).
///
/// The first time it is asked for, a config left by the compositor's former
/// name (`veil`, `veil-bare`) is copied across; see [`migrate_legacy_config`].
fn dirs_config() -> std::path::PathBuf {
    let dir = std::env::var("XDG_CONFIG_HOME")
        .map_or_else(
            |_| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                std::path::PathBuf::from(home).join(".config")
            },
            std::path::PathBuf::from,
        )
        .join(app_dir());
    migrate_legacy_config(&dir);
    dir
}

/// One-time carry-over from the compositor's old name. If `new` does not exist
/// but its `veil` (or `veil-bare`) sibling does, copy that directory to `new`.
/// The old directory is left alone, so rolling back loses nothing. Every
/// component calls this at startup and several start together, so the copy is
/// built beside `new` and renamed into place: a loser of that race finds `new`
/// already there and discards its own copy.
fn migrate_legacy_config(new: &Path) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let old = new.with_file_name(if is_bare() { "veil-bare" } else { "veil" });
        if migrate_dir(&old, new) {
            eprintln!(
                "theia: copied your config from {} to {} (the old folder is untouched)",
                old.display(),
                new.display()
            );
        }
    });
}

/// Copy `old` to `new` unless `new` exists or `old` is not a directory.
/// Returns whether a copy was made. Never touches `old`, never overwrites.
fn migrate_dir(old: &Path, new: &Path) -> bool {
    if new.exists() || !old.is_dir() {
        return false;
    }
    let Some(name) = new.file_name() else {
        return false;
    };
    let tmp = new.with_file_name(format!(
        ".{}.migrating-{}",
        name.to_string_lossy(),
        std::process::id()
    ));
    if copy_tree(old, &tmp).is_ok() && std::fs::rename(&tmp, new).is_ok() {
        return true;
    }
    let _ = std::fs::remove_dir_all(&tmp);
    false
}

/// Recursive copy. An absolute symlink (a dotfile manager's `config.toml`
/// pointing into its repo) stays a link to the same target; a relative one
/// would dangle from the new place, so it is copied as the file it points at.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let ty = entry.file_type()?;
        if ty.is_symlink() {
            let target = std::fs::read_link(&src)?;
            if target.is_absolute() {
                std::os::unix::fs::symlink(&target, &dst)?;
            } else if src.is_dir() {
                copy_tree(&src, &dst)?;
            } else {
                std::fs::copy(&src, &dst)?;
            }
        } else if ty.is_dir() {
            copy_tree(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

/// Resolve the canonical config file path. Precedence:
/// 1. Current working directory `./config.toml`
/// 2. User personal `$XDG_CONFIG_HOME/theia/config.toml` (or `~/.config/theia/config.toml`)
/// 3. System-wide `/etc/theia/config.toml`
/// 4. Distro/package fallback `/usr/share/theia-host/config.toml`
pub fn config_path() -> Option<std::path::PathBuf> {
    [
        std::path::PathBuf::from("config.toml"),
        dirs_config().join("config.toml"),
        std::path::PathBuf::from(format!("/etc/{}/config.toml", app_dir())),
        std::path::PathBuf::from(if is_bare() {
            "/usr/share/theia-bare/config.toml"
        } else {
            "/usr/share/theia-host/config.toml"
        }),
    ]
    .into_iter()
    .find(|p| p.exists())
}

/// Load config from default locations (`config_path()`). Falls back to defaults.
pub fn load_user_config() -> TheiaConfig {
    config_path().map(|p| load(&p)).unwrap_or_default()
}

/// Load config from `path`. Returns `Err(error_msg)` on read or parse failure.
pub fn try_load(path: &Path) -> Result<TheiaConfig, String> {
    if !path.exists() {
        return Ok(TheiaConfig::default());
    }

    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => return Err(format!("Read error: {e}")),
    };
    parse_config(&src)
}

/// Warnings `parse_config` would print for `src` (unknown keys, ignored
/// switches, ...), as strings. Empty for a clean file; a syntax error is
/// returned as the only entry.
pub fn lint_source(src: &str) -> Vec<String> {
    match src.parse::<Table>() {
        Ok(root) => lint_config(&root),
        Err(e) => vec![format!("{e}")],
    }
}

/// Parse config text. A syntax error is an `Err` (with line and column from
/// the TOML parser); everything else is lenient, key by key.
pub fn parse_config(src: &str) -> Result<TheiaConfig, String> {
    let root: Table = src.parse().map_err(|e| format!("{e}"))?;
    for w in lint_config(&root) {
        eprintln!("{w}");
    }

    let d = TheiaConfig::default();

    // Theme resolves first: it supplies the *default* background, which an
    // explicit `background = "#RRGGBB"` key then overrides — same
    // precedence `background` always had, theme or not.
    let theme_name = string(&root, "theme").map_or(d.theme_name, |s| ThemeName::from_str(&s));
    let theme = Theme::for_name(theme_name);

    let screenshot = parse_screenshot(&root, &d.screenshot);
    let mut keybinds = parse_keybinds(&root);
    // Opt-in: no `[screenshot]` table, no keys grabbed. With one, every kind
    // gets its default chord unless the table unbinds or replaces it.
    if tbl(&root, "screenshot").is_some() {
        keybinds.chords = screenshot.chords();
    }
    let mut cfg = TheiaConfig {
        quality: string(&root, "quality")
            .map(|s| Quality::parse_str(&s))
            .unwrap_or(d.quality),
        fps: uint32(&root, "fps").unwrap_or(d.fps),
        clipboard_sync: get_bool(&root, "clipboard_sync", d.clipboard_sync),
        lite_mode: get_bool(&root, "lite_mode", d.lite_mode),
        autostart_xdg: get_bool(&root, "autostart_xdg", d.autostart_xdg),
        autostart: strings(&root, "autostart").map_or_else(
            || d.autostart.clone(),
            |v| {
                v.into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            },
        ),
        // The documented forms are "max", "preferred" and a bare number
        // (`refresh = 144`); a number is not a string, so ask for it too.
        refresh: string(&root, "refresh")
            .map(|s| RefreshPref::parse_str(&s))
            .or_else(|| {
                uint32(&root, "refresh")
                    .filter(|hz| *hz > 0)
                    .map(RefreshPref::Hz)
            })
            .unwrap_or(d.refresh),
        cage_timeout_secs: uint32(&root, "cage_timeout_secs").unwrap_or(d.cage_timeout_secs),
        input: get_bool(&root, "input", d.input),
        gpu_render: get_bool(&root, "gpu_render", d.gpu_render),
        gpu_power: string(&root, "gpu_power").map_or(d.gpu_power, |s| GpuPower::parse_str(&s)),
        default_layout: string(&root, "default_layout")
            .map_or(d.default_layout, |s| DefaultLayout::parse_str(&s)),
        keybinds,
        output: string(&root, "output").map_or(d.output, |s| OutputPref::from_str(&s)),
        background: string(&root, "background")
            .and_then(|s| parse_hex_color(&s))
            .unwrap_or(theme.background),
        theme,
        theme_name,
        theme_mode: string(&root, "theme_mode").map_or(d.theme_mode, |s| ThemeMode::from_str(&s)),
        bar: parse_bar(&root, &d.bar),
        notify: parse_notify(&root, &d.notify),
        windows: parse_windows(&root, &d.windows),
        osd: parse_osd(&root, &d.osd),
        components: parse_components(&root, &d.components),
        polkit: parse_polkit(&root, &d.polkit),
        blur: parse_blur(&root, &d.blur),
        idle: parse_idle(&root, &d.idle),
        keyboard: parse_keyboard(&root, &d.keyboard),
        touchpad: parse_touchpad(&root, &d.touchpad),
        displays: parse_displays(&root),
        screenshot,
        font: parse_font(&root, &d.font),
        wallpaper: parse_wallpaper(&root),
    };
    cfg.apply_lite_gate();
    Ok(cfg)
}

impl TheiaConfig {
    /// Outside lite mode every component runs: the per-component switches
    /// only count when `lite_mode` is on.
    fn apply_lite_gate(&mut self) {
        if is_bare() {
            // No shell in this build: nothing to run, and `lite_mode` has no
            // meaning. The launcher and power menu stay (the compositor draws
            // them itself); the settings app and lock screen are shell parts.
            self.bar.shell = false;
            self.notify.shell = false;
            self.osd.shell = false;
            self.polkit.shell = false;
            self.components.settings = false;
            self.components.lock = false;
        } else if !self.lite_mode {
            self.bar.shell = true;
            self.notify.shell = true;
            self.osd.shell = true;
            self.osd.enabled = true;
            self.polkit.shell = true;
            self.components = ComponentsConfig::default();
        } else if !self.osd.enabled {
            // No OSD at all: do not even start the component.
            self.osd.shell = false;
        }
    }
}

/// Load config from `path`. Falls back to defaults on any error or missing file.
pub fn load(path: &Path) -> TheiaConfig {
    match try_load(path) {
        Ok(cfg) => cfg,
        Err(e) => {
            eprintln!("[config] failed to parse {path:?}: {e}, using defaults");
            TheiaConfig::default()
        }
    }
}
