# Recommended packages (Arch / CachyOS)

Theia provides the session: compositor, bar, launcher, power menu, clipboard
and wallpaper. It does not ship its own apps; install whatever fits. The
ones below are what the author runs and binds in `config.toml`.

| Role | Package | Default bind |
|---|---|---|
| Terminal | `kitty` | Alt+Enter |
| Browser | `helium-browser` (AUR) | Alt+B |
| Files | `dolphin` | Alt+E |

Also useful on a bare session: `pipewire` + `wireplumber` (audio),
`polkit` (privilege prompts), and a font package such as `ttf-dejavu`.

Bind your own apps in `~/.config/theia/config.toml`; each launch bind also
gets a bar tile:

```toml
[keybinds]
apps = [
  ["enter", "kitty"],
  ["b",     "helium-browser"],
  ["e",     "dolphin"],
]
```


## Authentication prompts (polkit)

Theia runs its own PolicyKit agent for password prompts. If you use another
agent (DankMaterialShell, `polkit-gnome`), turn Theia's off in
`~/.config/theia/config.toml` (or Settings, Components). Components can only
be switched off while modular mode is on, so both keys are needed:

```toml
lite_mode = true

[polkit]
shell = false
```

With it on, Theia's agent stays idle on its own when another agent already
serves the session or when Theia was not started from a login session.

## Portals (file chooser, screen sharing)

Browsers and most GTK/Qt apps open "Open/Save" dialogs through
`xdg-desktop-portal`. Theia publishes its session environment to D-Bus at
startup and ships `theia-portals.conf` (installed by `install-session.sh`) so
the right backends are picked:

| Role | Package |
|---|---|
| Portal frontend | `xdg-desktop-portal` |
| File chooser, app chooser, print, settings | `xdg-desktop-portal-gtk` |
| Screen capture / screenshot | `xdg-desktop-portal-wlr` |
| Secrets (browser passwords) | `gnome-keyring` |

A theia nested under another compositor leaves the activation environment
alone; set `THEIA_NO_ENV_EXPORT=1` to opt out in a real session too.


## theia-bare: the compositor without the shell

`theia-bare` is the same compositor built without the shell (no bar,
notifications, settings app or lock screen), for people who bring their own
(waybar, mako, DankMaterialShell, hyprlock, ...). About a third smaller.

```
cargo build --release -p theia --no-default-features --bin theia-bare
sudo dist/install-bare.sh
```

Pick "Theia (bare)" at login. Its config is `~/.config/theia-bare/config.toml`,
written on first run with a terminal bind (Super+Enter), and the keybind list
opens once by itself (Super+/ shows it again). The keys are the same as in
the full `theia` config. Only the compositor's own launcher (Super+D) starts
on; the built-in bar, power menu (Super+P) and OSD are opt-in in the starter
config (`[bar] enabled`, `[components] power`, `[osd] enabled`). Autostart
your own bar with `autostart = ["waybar"]`.

On Arch: `theia-de-bin` / `theia-de-git` (the full desktop) and `theia-de-bare-bin` / `theia-de-bare-git` (compositor only), plus `cerberus-login-bin` for the login manager
have PKGBUILDs in `dist/aur/`. Both can be installed; each adds its own
session entry.
