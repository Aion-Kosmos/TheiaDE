//! theia-bare: the compositor without the shell. Same code, built without the
//! `shell` feature for a small install:
//!
//!   cargo build --release -p theia --no-default-features --bin theia-bare
//!
//! Its config is `~/.config/theia-bare/config.toml` (same format and keys as
//! `theia`'s, minus the shell parts). A starter is written on first run, and
//! the keybind help opens by itself that once.

#[path = "app.rs"]
mod app;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The config a new user starts from.
const STARTER: &str = include_str!("../bare-config.toml");

/// The first terminal emulator on `PATH`, so Super+Enter does something on a
/// fresh install. `xterm` is the last resort whether or not it is installed.
fn pick_terminal() -> String {
    const TERMINALS: [&str; 9] = [
        "foot",
        "kitty",
        "alacritty",
        "ghostty",
        "wezterm",
        "konsole",
        "gnome-terminal",
        "xfce4-terminal",
        "xterm",
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    TERMINALS
        .iter()
        .find(|t| std::env::split_paths(&path).any(|d| d.join(t).is_file()))
        .unwrap_or(&"xterm")
        .to_string()
}

/// Write the starter config if there is none yet, and ask for the help overlay
/// on that first run. Returns whether it was written.
fn ensure_starter_config() -> bool {
    theia_config::set_bare(true);
    if theia_config::config_path().is_some() {
        return false;
    }
    let path = theia_config::writer::user_config_path();
    if let Some(dir) = path.parent() {
        if std::fs::create_dir_all(dir).is_err() {
            return false;
        }
    }
    match std::fs::write(&path, STARTER.replace("@TERMINAL@", &pick_terminal())) {
        Ok(()) => {
            eprintln!("[theia-bare] wrote a starter config to {}", path.display());
            true
        }
        Err(e) => {
            eprintln!("[theia-bare] could not write {}: {e}", path.display());
            false
        }
    }
}

fn main() -> std::io::Result<()> {
    // Only a session start needs a config; `ctl` and friends must not create one.
    let args: Vec<String> = std::env::args().collect();
    let is_ctl = args.get(1).is_some_and(|a| a == "ctl" || a == "shell");
    if !is_ctl && ensure_starter_config() {
        std::env::set_var("THEIA_SHOW_HELP", "1");
    }
    app::run(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_starter_config_is_clean_and_ready_to_use() {
        theia_config::set_bare(true);
        let src = STARTER.replace("@TERMINAL@", "foot");
        let warnings = theia_config::lint_source(&src);
        assert!(
            warnings.is_empty(),
            "starter has config warnings: {warnings:?}"
        );
        let cfg = theia_config::parse_config(&src).unwrap();
        // The terminal bind, and nothing left to fill in.
        assert!(!src.contains('@'));
        assert!(
            cfg.keybinds.binds.iter().any(|(key, action)| *key == '\r'
                && matches!(action, theia_config::Action::Launch(cmd) if cmd == "foot")),
            "Super+Enter must start the terminal: {:?}",
            cfg.keybinds.binds
        );
        // No shell in this build, whatever a user writes.
        assert!(!cfg.bar.shell && !cfg.notify.shell && !cfg.osd.shell && !cfg.polkit.shell);
        assert!(!cfg.components.settings && !cfg.components.lock);
        // The compositor's own launcher is the one extra that starts on.
        assert!(cfg.components.launch && !cfg.components.power);
    }

    #[test]
    fn only_the_launcher_is_on_until_the_user_opts_in() {
        theia_config::set_bare(true);
        let starter = STARTER.replace("@TERMINAL@", "foot");
        // The starter says so explicitly...
        let cfg = theia_config::parse_config(&starter).unwrap();
        assert!(cfg.components.launch);
        assert!(!cfg.bar.enabled && !cfg.components.power && !cfg.osd.enabled);
        // ...and so do the built-in defaults (no file, or the keys deleted).
        let bare_default = theia_config::TheiaConfig::default();
        assert!(bare_default.components.launch);
        assert!(!bare_default.bar.enabled);
        assert!(!bare_default.components.power && !bare_default.osd.enabled);
        // Opting in works, with no `lite_mode` and no warning.
        let on = starter
            .replace(
                "enabled = false             # built-in",
                "enabled = true              # built-in",
            )
            .replace("power = false", "power = true")
            .replace(
                "enabled = false             # on-screen",
                "enabled = true              # on-screen",
            );
        assert!(theia_config::lint_source(&on).is_empty());
        let cfg = theia_config::parse_config(&on).unwrap();
        assert!(cfg.bar.enabled && cfg.components.power && cfg.osd.enabled);
        // And the launcher can still be switched off.
        let off = starter.replace("launch = true ", "launch = false");
        assert!(!theia_config::parse_config(&off).unwrap().components.launch);
    }

    #[test]
    fn a_terminal_is_always_picked() {
        assert!(!pick_terminal().is_empty());
    }
}
