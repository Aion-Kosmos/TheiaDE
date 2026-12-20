#!/bin/sh
# Install the theia-bare session entry (compositor only). Needs root. Build it first:
#   cargo build --release -p theia --no-default-features --bin theia-bare
#   sudo ./install-bare.sh [path/to/theia-bare]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin=${1:-$here/../target/release/theia-bare}
[ -x "$bin" ] || { echo "theia-bare binary not found: $bin"; exit 1; }
install -Dm755 "$bin" /usr/local/bin/theia-bare
install -Dm755 "$here/theia-bare-session" /usr/local/bin/theia-bare-session
install -Dm644 "$here/theia-bare.desktop" /usr/share/wayland-sessions/theia-bare.desktop
install -Dm644 "$here/theia-bare-portals.conf" /usr/share/xdg-desktop-portal/theia-bare-portals.conf
echo "Installed. Log out and pick \"Theia (bare)\" in your login manager."
echo "First run writes ~/.config/theia-bare/config.toml and shows the keybind list."
echo "No bar, notifications or lock screen: run your own (waybar, mako, hyprlock, ...)."
echo "If it drops back to the greeter: ~/.local/state/theia/theia-host.log"
