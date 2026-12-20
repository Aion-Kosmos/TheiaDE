#!/bin/sh
# Install the Theia session entry. Needs root. Run from the repo's dist/ dir:
#   sudo ./install-session.sh [path/to/theia]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
host=${1:-$here/../target/release/theia}
[ -x "$host" ] || host=${1:-$here/../target/release/theia-host}
[ -x "$host" ] || { echo "theia binary not found: $host (build with: cargo build --release)"; exit 1; }
install -Dm755 "$host" /usr/local/bin/theia-host
install -Dm755 "$here/theia-session" /usr/local/bin/theia-session
install -Dm644 "$here/theia.desktop" /usr/share/wayland-sessions/theia.desktop
install -Dm644 "$here/theia-portals.conf" /usr/share/xdg-desktop-portal/theia-portals.conf
# Lock screen PAM service: Arch/Fedora stack by default, Debian's where there is
# no system-auth. Never overwrites one you have already edited.
if [ ! -e /etc/pam.d/theia-lock ]; then
  pamsrc="$here/../crates/theia-lock/dist/pam.d/theia-lock"
  [ -f /etc/pam.d/system-auth ] || pamsrc="$pamsrc.debian"
  install -Dm644 "$pamsrc" /etc/pam.d/theia-lock
fi
echo "Installed. Log out and pick \"Theia\" in cerberus."
echo "File choosers need: pacman -S xdg-desktop-portal xdg-desktop-portal-gtk (see PACKAGES.md)"
echo "If it drops back to the greeter: ~/.local/state/theia/theia-host.log"
