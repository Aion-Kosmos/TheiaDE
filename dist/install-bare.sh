#!/bin/sh
# Install the veil-bare session entry (compositor only). Needs root. Build it first:
#   cargo build --release -p veil --no-default-features --bin veil-bare
#   sudo ./install-bare.sh [path/to/veil-bare]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
bin=${1:-$here/../target/release/veil-bare}
[ -x "$bin" ] || { echo "veil-bare binary not found: $bin"; exit 1; }
install -Dm755 "$bin" /usr/local/bin/veil-bare
install -Dm755 "$here/veil-bare-session" /usr/local/bin/veil-bare-session
install -Dm644 "$here/veil-bare.desktop" /usr/share/wayland-sessions/veil-bare.desktop
install -Dm644 "$here/veil-bare-portals.conf" /usr/share/xdg-desktop-portal/veil-bare-portals.conf
echo "Installed. Log out and pick \"Veil (bare)\" in your login manager."
echo "First run writes ~/.config/veil-bare/config.toml and shows the keybind list."
echo "No bar, notifications or lock screen: run your own (waybar, mako, hyprlock, ...)."
echo "If it drops back to the greeter: ~/.local/state/veil/veil-host.log"
