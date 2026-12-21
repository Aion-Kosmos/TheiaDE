# Theia

<sub>Formerly Veil. See [Coming from Veil](#coming-from-veil).</sub>

<!-- TODO: screenshot or short GIF here (docs/screenshot.png). Nothing sells a compositor like seeing it. -->

## About

Theia is a Wayland compositor **and** the desktop around it, written in Rust on top of [Smithay](https://github.com/Smithay/smithay): tiling window management, a status bar, launcher, notifications, volume/brightness overlay, power menu, settings app, lock screen and PolicyKit agent. One project, one config file, one theme, no assembling a desktop out of six unrelated programs.

It is built for people who like tiling window managers but don't want a weekend of gluing parts together, and who don't want a heavy desktop environment either. You get a complete, themed session after one install. Every piece beyond the compositor is optional, so you can keep what you like and swap out the rest.

https://github.com/user-attachments/assets/9d17f54b-a278-426c-b4b3-5cdc728420e8

> Active development. The core desktop is daily-drivable; the polish is still catching up (see [Where it stands](#where-it-stands)).

## Why use it

- **It's a whole desktop, already working together.** The bar, launcher, notifications, lock screen and settings all read the same `config.toml` and the same theme. Pick `theme = "wallpaper"` and the whole session recolours itself from your wallpaper.
- **It doesn't fall over when a part does.** The shell components are supervised, and the compositor has built-in fallbacks. If the bar crashes, a built-in bar takes over and the session keeps running.
- **You opt out, not in.** Run the full desktop, switch individual components off (`lite_mode`) to use your own bar, launcher or lock screen, or run `theia-bare`, the compositor alone. Same compositor in all three.
- **It runs places most compositors don't.** On a bare TTY it drives the GPU directly (DRM/KMS). It can also run *inside a terminal*, drawing with kitty graphics, pixel or ASCII modes, so you can use it over SSH or on a machine with no display server at all.
- **Windows move like they mean it.** New windows grow and fade in, closing ones shrink and fade out, and everything the layout moves (splits, resizes, swaps, layout toggles) glides to its place, redirecting smoothly if you change your mind mid-move. Rounded corners, borders and shadows are configurable, and so are the speed and easing of all of it (`animation_speed`, `animation_curve`).
- **Three ways to tile.** Dwindle (binary split), scroll (an endless strip with no window cap) or monocle (one window fills the screen), switchable on the fly. Individual windows can also float. Each workspace remembers its own layout, focus and split ratios. Dialogs and fixed-size windows float on their own.
- **Made for laptops too.** Per-power-source idle, lock, suspend and lid rules, power profile switching, touchpad options (natural scroll, tap, speed, click method), per-output display modes and positions, and a settings app with WiFi, audio and battery pages.
- **Config you can read.** One commented TOML file, hot-reloaded with `Mod + ;`, and a small config is a fine config: anything you leave out uses a built-in default.
- **Open and hackable.** All Rust, GPL-3.0, each component its own crate. If you want to change how something works, it is a small codebase you can read.

## First five minutes

1. Install it and pick **Theia** in your login manager (see [Installation](#installation)).
2. `Alt + Enter` opens a terminal, `Alt + d` opens the launcher, `Alt + b` your browser (all configurable).
3. Open a few windows; they tile automatically. `Alt + h / j / k / l` moves focus, `Alt + w` cycles dwindle, scroll and monocle (`Alt + o` jumps straight to monocle), `Alt + 1..9` switches workspace.
4. `Alt + ,` opens Settings (WiFi, audio, battery), `Alt + y` picks a wallpaper, and `Alt + /` shows every keybind.
5. Make it yours: edit `~/.config/theia/config.toml` and press `Alt + ;`. A complete personal config can be this short:

```toml
theme = "wallpaper"
wallpaper = "~/Pictures/walls"

[keybinds]
mod_key = "super"
apps = [["enter", "kitty"], ["b", "firefox"]]

[bar]
position = "bottom"
```

## Where it stands

Honest status, so you know what you're getting:

- **Daily-drivable:** tiling, workspaces, floating, multi-monitor, clipboard, XWayland, screenshots, screen sharing and window capture through the portals, lock screen, idle and lid handling, notifications.
- **In progress:** input feel on some hardware, and more visual polish on top of the window animations.
- **Young and single-developer.** Expect rough edges. There is no plugin API or scripting layer yet; configuration is TOML plus the `theia ctl` command.
- **Linux only**, x86_64 and aarch64.

If you want the largest ecosystem of third-party plugins today, a more established compositor will serve you better. If you want something small, complete, and yours to take apart, Theia is for that.

## Coming from Veil

Theia is Veil under a new name; nothing about how it works has been thrown away.

- **Your config carries over.** The first time Theia starts and finds no `~/.config/theia`, it copies `~/.config/veil` (or `veil-bare` to `theia-bare`) across. The old folder is left untouched.
- **Names changed.** `veil-host` is now `theia-host`, `veil-bare` is `theia-bare`, `veil ctl` is `theia ctl`, the `velogin` login manager is `cerberus`, and every `VEIL_*` environment variable is `THEIA_*`.
- **Re-pick the session.** Log in through the new "Theia" entry, and remove the old Veil packages first (`veil-host-bin` on the AUR, or the `veil-host` `.deb`).
- **Miss old veil?** Go here for the legacy releases *https://drive.google.com/drive/folders/1BNcDA6J07-hhOF-N6xbRgDE2nOQiuvbE?usp=sharing*

---

## Sessions: full, modular, bare

| Mode | What you get | How |
|---|---|---|
| **Full** | Compositor + the whole shell | default |
| **Modular** | Full, with chosen components switched off (run your own bar, launcher, lock...) | `lite_mode = true` plus `[components]` / per-component `shell = false` |
| **Bare** | The compositor alone: no bar, notifications or lock screen | the `theia-bare` binary and session |

Full and bare install side by side and show up as two separate sessions in your login manager. Bare writes `~/.config/theia-bare/config.toml` on first run and shows its keybind list.

---

## Installation

### Installer script

```bash
# Full desktop (installs theia-host)
curl -fsSL https://raw.githubusercontent.com/Aion-Kosmos/TheiaDE/main/install.sh | bash

# Compositor only (installs theia-bare)
curl -fsSL https://raw.githubusercontent.com/Aion-Kosmos/TheiaDE/main/install.sh | FLAVOR=bare bash
```

`wget -qO- ... | bash` works too. It detects x86_64 / aarch64, downloads the release binary, **verifies it against the release's `SHA256SUMS`**, and optionally installs the login-manager session, the portals config, and a starter `config.toml`.

| Variable | Default | Meaning |
|---|---|---|
| `FLAVOR` | `full` | `full` or `bare` |
| `INSTALL_DIR` | `/usr/local/bin` | e.g. `~/.local/bin` for a non-root install of the binary |
| `VERSION` | latest | pin a release tag |
| `THEIA_SKIP_VERIFY` | `0` | `1` skips the checksum check (only for releases that predate `SHA256SUMS`) |

The session `.desktop` file and portals config always go system-wide (`/usr/share/...`) and use `sudo` when needed.

### Release packages

Each release also ships raw binaries, `.tar.gz` files, `config.toml`, and `.deb` packages (`theia-host`, `theia-bare`) for x86_64/amd64 and aarch64/arm64, plus `SHA256SUMS`. The `.deb`s are built on Ubuntu 24.04, so they need glibc 2.39 or newer.

### Arch / CachyOS (AUR)

| Package | What |
|---|---|
| `theia-de-bin` | full desktop, prebuilt release binary |
| `theia-de-bare-bin` | compositor only, prebuilt |
| `cerberus-login-bin` | the Cerberus login manager, prebuilt (not enabled for you) |
| `theia-de-git`, `theia-de-bare-git` | the same, built from source |

```bash
yay -S theia-de-bin        # or paru, or: git clone the AUR repo and makepkg -si
```

The packages are named `theia-de-*` because `theia` and `theia-bin` already belong to the unrelated Eclipse Theia IDE on the AUR. The PKGBUILDs also live in [`dist/aur/`](dist/aur).

### From source

Rust (stable) and the dev packages for: libdrm, mesa (gbm/EGL), libinput, libseat, libxkbcommon, PAM, udev, fontconfig, freetype.

```bash
cargo build --release -p theia                                  # full: target/release/theia
cargo build --release -p theia --no-default-features --bin theia-bare   # bare

cd dist && sudo ./install-session.sh        # full session (theia-host, theia-session, .desktop, portals)
cd dist && sudo ./install-bare.sh           # bare session
```

### Login manager (`cerberus`)

`cerberus` is a graphical TTY login manager for Theia: PAM authentication, session selection, avatar and wallpaper support, DRM/KMS output. It is optional; any Wayland-aware display manager can start the Theia session.

```bash
curl -fsSL https://raw.githubusercontent.com/Aion-Kosmos/TheiaDE/main/crates/cerberus/dist/install.sh | sudo bash
sudo systemctl disable getty@tty1.service
sudo systemctl enable cerberus.service
sudo reboot
```

### Recommended packages

Theia ships no apps. [`dist/PACKAGES.md`](dist/PACKAGES.md) lists what the author runs: a terminal, browser, file manager, audio (`pipewire` + `wireplumber`), `polkit`, and the portal stack that file choosers and screen sharing need (`xdg-desktop-portal`, `-gtk`, `-wlr`).

---

## Usage

`theia-host` is the `theia` binary installed under that name; `theia` and `theia-host` behave the same.

```bash
theia-host start                       # empty desktop, launcher open (what a session runs)
theia-host run kitty                   # launch an app inside Theia
theia-host run -a dolphin              # add an app to an already-running instance (works cross-VT)
theia-host run -d thunar               # log to $XDG_STATE_HOME/theia/theia.log
theia-host stop                        # graceful stop of the running instance
theia-host probe                       # resolved config + terminal capabilities
theia-host list-modes                  # render modes, and which one would be chosen
```

Control a running session:

```bash
theia ctl ping
theia ctl reload                       # reload config.toml
theia ctl workspace 3
theia ctl wallpaper ~/Pictures/wall.png   # until the next config reload
theia ctl restart <component>          # restart a supervised component
theia ctl palette                      # current palette as JSON
```

Shell components can also be run by hand: `theia shell <bar|notify|power|osd|launch|settings|lock|screenshot|polkit>`.

**Logs:** `~/.local/state/theia/theia-host.log` (the previous run is `theia-host.log.1`). If a session drops straight back to the greeter, read that file first.

---

## Keybindings

The shipped `config.toml` sets `mod_key = "alt"`, so the table below reads `Alt + ...`. Without a `mod_key` line the built-in default is `Super`. Under a parent compositor or over SSH, terminals never see Super, so use `alt` or `ctrl` there.

Every key in the first table is remappable under `[keybinds]`.

| Action | Default | Key |
|---|---|---|
| Launcher | `Mod + d` | `launcher` |
| Power menu | `Mod + p` | `power_menu` |
| Settings | `Mod + ,` | `settings` |
| Focus left / right / up / down | `Mod + h / l / k / j` | `focus_*` |
| Swap with neighbour | `Mod + s` | `swap` |
| Rotate split axis | `Mod + r` | `rotate` |
| Cycle layout (dwindle / scroll / monocle) | `Mod + w` | `toggle_layout` |
| Toggle monocle | `Mod + o` | `monocle` |
| Grow / shrink primary pane | `Mod + =` / `Mod + -` | `resize_grow` / `resize_shrink` |
| Fullscreen (covers the bar) | `Mod + g` | `fullscreen` |
| Fake fullscreen (keeps the bar) | `Mod + f` | `fake_fullscreen` |
| Float / tile focused window | `Mod + v` | `toggle_floating` |
| Close window | `Mod + q` | `close` |
| Reload config | `Mod + ;` | `reload_config` |
| Wallpaper chooser | `Mod + y` | `wallpaper_chooser` |
| Volume up / down | `Mod + [` / `Mod + ]` | `volume_up` / `volume_down` |
| Volume mute, brightness up / down | unbound | `volume_mute`, `brightness_up`, `brightness_down` |

Fixed (not remappable as a single key):

| Action | Keys |
|---|---|
| Help overlay (live keybind list) | `Mod + /` |
| Switch to workspace 1 to 9 | `Mod + 1` to `9` |
| Move window to workspace 1 to 9 and follow | `Mod + Shift + 1` to `9` |
| Graceful quit | `Shift + Alt + E` (or `theia-host stop`) |
| Move / resize a window | `Mod` + left-drag / right-drag |

Launch binds: `apps = [["enter", "kitty"], ["b", "firefox"]]` under `[keybinds]` binds `Mod + key` to a command, and each one gets a clickable tile on the bar. Screenshot keys are opt-in via `[screenshot]` (see below).

---

## Configuration

Config lives at `~/.config/theia/config.toml` (or `./config.toml`) and hot-reloads (`Mod + ;` or `theia ctl reload`). Top-level keys must come **before** the first `[table]` header. Anything omitted uses a built-in default, so a config can be three lines long. The commented [`config.toml`](config.toml) in this repo is the full reference; the shipped one is installed to `/usr/share/theia-host/config.toml` by the `.deb`.

### Top level

| Key | Values | Notes |
|---|---|---|
| `quality` | `auto`, `kitty`, `pixel`, `pixel256`, `pixel16`, `ascii`, `ascii_edge` | terminal render mode |
| `output` | `auto`, `drm`, `terminal` | `auto` = terminal under a WM/SSH, DRM on a bare TTY. `THEIA_OUTPUT` overrides |
| `fps` | `0` or a number | `0` matches the display |
| `refresh` | `preferred`, `max`, or Hz | DRM mode at the native size |
| `gpu_render`, `gpu_power` | bool; `high` / `low` | `low` prefers the integrated GPU |
| `theme`, `theme_mode` | see below; `dark` / `light` / `auto` | `theme_mode` only affects `theme = "wallpaper"` |
| `background` | `"#RRGGBB"` | overrides the theme background |
| `wallpaper` | path | or a `[wallpaper]` table |
| `font` | family name | or a `[font]` table |
| `clipboard_sync` | bool | share the clipboard with Theia apps; `false` isolates |
| `lite_mode` | bool | master switch for modular components |

Themes: `default`, `nord`, `dracula`, `catppuccin`, `gruvbox`, `everforest`, `tokyonight`, `solarized`, `rosepine`, `monokai`, `onedark`, `deepsage`, and `wallpaper` (colours derived from the current wallpaper).

### Tables

| Table | Purpose |
|---|---|
| `[bar]` | `enabled`, `position` (`top`/`bottom`), `height`, `shell`, and `left` / `center` / `right` widget lists. Widgets: `workspaces window_title clock battery cpu memory disk temp network audio media weather systray notifications control_center activities custom:<name>`. Per-widget options in `[bar.widgets]` |
| `[keybinds]` | `mod_key`, every remappable key above, and `apps` |
| `[windows]` | `float = [...]` app ids (exact, `prefix*`, `*suffix`, `*contains*`) or `title:text`; `float_defaults`; look: `corner_radius`, `border_width`, `shadow`; motion: `animations`, `animation_speed` (percent), `animation_curve` (`quint` / `cubic` / `expo` / `linear`) |
| `[notify]` | `shell`, `timeout`, `max_visible`, `dnd_critical` |
| `[osd]` | `shell`, `enabled` |
| `[polkit]` | `shell`: turn off if you run another auth agent |
| `[components]` | `launch`, `power`, `settings`, `lock`; only honoured with `lite_mode = true` |
| `[idle]` | `enabled`, `lock_timeout`, `dpms_timeout`, `suspend_timeout`, `lid_action`; per power source in `[idle.ac]` / `[idle.battery]` (these can also set `power_profile`) |
| `[keyboard]` | XKB `layout`, `variant`, `options`; `repeat_delay_ms`, `repeat_rate` |
| `[touchpad]` | `natural_scroll`, `tap_to_click`, `pointer_speed`, `click_method` (`clickfinger` / `areas`), `dwt`, `dwt_timeout_ms` |
| `[display."DP-1"]` | per-output `x`, `y`, `mode` (e.g. `"1920x1080@60"`), keyed by connector name |
| `[blur]` | background blur for surfaces that ask for it |
| `[font]` | `family`, `mono`, `icons`, `fallback`, `size`, `weight` |
| `[wallpaper]` | `engine`, `paths`, `interval`, `shuffle`, `fit` |
| `[screenshot]` | opt-in. Its presence enables `Print` (screen), `Shift+Print` (area), `Ctrl+Print` (window) |

Example: a modular session that keeps Theia's bar and launcher but runs its own lock screen and polkit agent:

```toml
lite_mode = true

[components]
lock = false

[polkit]
shell = false
```

Components can only be switched off while `lite_mode = true`; with it off, everything is on.

---

## Wayland support

| Global | Notes |
|---|---|
| `wl_compositor`, `wl_subcompositor`, `xdg_shell` (toplevel + popup), `wl_shm`, `wl_seat` (keyboard, pointer, touch) | core |
| `wl_data_device_manager`, `primary_selection` | clipboard and selection |
| `wl_output`, `xdg_output` | multi-monitor |
| `zwp_linux_dmabuf_v1`, `linux-drm-syncobj-v1` | GBM/EGL GPU import with SHM fallback; explicit sync |
| `xdg_decoration`, `xdg_activation`, `wp_viewporter`, `wp_fractional_scale`, `wp_presentation_time` | |
| `tablet`, `idle_inhibit`, `cursor_shape`, `pointer_constraints` | |
| `zwlr_screencopy`, `ext_image_copy_capture` (output + toplevel sources), `zwlr_foreign_toplevel_management`, `ext_workspace` | screenshots, screen sharing, taskbars |
| `zwlr_output_management`, `zwlr_output_power_management`, `zwlr_gamma_control`, `ext_idle_notifier`, `ext_background_effect` | display control, night light, idle, blur |
| `zwlr_virtual_pointer`, `zwlr_input_inhibitor`, `xdg_toplevel_icon`, `xdg_toplevel_drag` | |
| layer-shell, `ext-session-lock-v1` | the shell's own bar, launcher, OSD and lock screen are clients of these |
| XWayland | spawned automatically for X11 apps |

---

## The stack

Theia is the desktop layer of a larger, layered stack. Each layer is separate, optional, and independent of the others.

| Layer | Name | Status |
|---|---|---|
| Compositor + shell | **Theia** | this repo |
| Login manager | **Cerberus** | in this repo, `crates/cerberus` |
| Operating system | **Apsu** | planned |
| Package manager / rollback / watchdog | **Iris** / **Chronos** / **Orthrus** | planned |
| Boot | **limine-lemon** (Limine patchset) | planned |

Theia's own parts are separate crates, so each can be replaced or left out.

## Project structure

```text
TheiaDE/
├── Cargo.toml  Cargo.lock  config.toml  install.sh
├── dist/             # session files, portals confs, install scripts, AUR PKGBUILDs, build-deb.sh
├── .github/          # CI: test, clippy, release, cerberus-release
└── crates/
    ├── theia/             # multicall binary: theia, theia-bare
    ├── theia-host/        # Wayland compositor core
    ├── theia-render/      # GPU/CPU rendering
    ├── theia-config/      # TOML parsing, defaults, validation
    ├── theia-ipc/         # control socket (theia ctl)
    ├── theia-ui/          # drawing kit, themes, layer-shell client runtime
    ├── theia-text/        # text and font handling
    ├── theia-palette/     # wallpaper-to-palette derivation
    ├── theia-bar/         # status bar
    ├── theia-launch/      # app launcher and calculator
    ├── theia-notify/      # notification daemon
    ├── theia-osd/         # volume / brightness overlay
    ├── theia-power/       # power menu
    ├── theia-settings/    # settings app
    ├── theia-lock/        # lock screen (ext-session-lock, PAM)
    ├── theia-polkit/      # PolicyKit authentication agent
    ├── theia-screenshot/  # screenshots (grim + slurp + wl-copy)
    └── cerberus/       # cerberus login manager
```

---

## License

Theia is licensed under the **GNU General Public License v3.0 only** ([LICENSE](LICENSE)). The GPL covers the code, not the name: the "Theia" name and logo are covered by the [Trademark Policy](TRADEMARK.md). Distro packaging of unmodified releases needs no permission.
