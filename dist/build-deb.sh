#!/bin/sh
# Build a .deb for one Theia flavor. Used by .github/workflows/release.yml;
# needs dpkg-dev (dpkg-deb, dpkg-shlibdeps) and the -dev packages the binary
# was linked against installed, so the runtime Depends come out accurate.
#
#   dist/build-deb.sh <theia|theia-bare> <binary> <version> <deb-arch> <outdir>
#
#   theia       full desktop: package `theia-host`, installs theia-host + session
#   theia-bare  compositor only: package `theia-bare`
set -eu

[ $# -eq 5 ] || { echo "usage: $0 <theia|theia-bare> <binary> <version> <deb-arch> <outdir>" >&2; exit 2; }
flavor=$1 bin=$2 version=$3 arch=$4 out=$5

here=$(cd "$(dirname "$0")" && pwd)
root=$here/..
ver=${version#v}
[ -f "$bin" ] || { echo "binary not found: $bin" >&2; exit 1; }
mkdir -p "$out"
out=$(cd "$out" && pwd)
bin=$(cd "$(dirname "$bin")" && pwd)/$(basename "$bin")

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkg=$work/pkg
install -d "$pkg/DEBIAN"

case "$flavor" in
  theia)
    name=theia-host
    desc="Theia Wayland compositor and desktop shell"
    long="Theia is a Wayland compositor with its own bar, launcher, notifications,
 lock screen and settings app. Pick the \"Theia\" session in your login
 manager after installing."
    install -Dm755 "$bin" "$pkg/usr/bin/theia-host"
    install -Dm755 "$here/theia-session" "$pkg/usr/bin/theia-session"
    install -Dm644 "$here/theia.desktop" "$pkg/usr/share/wayland-sessions/theia.desktop"
    install -Dm644 "$here/theia-portals.conf" "$pkg/usr/share/xdg-desktop-portal/theia-portals.conf"
    install -Dm644 "$root/config.toml" "$pkg/usr/share/theia-host/config.toml"
    # The lock screen's PAM service (Debian's stack). A conffile, so local
    # edits survive upgrades.
    install -Dm644 "$root/crates/theia-lock/dist/pam.d/theia-lock.debian" "$pkg/etc/pam.d/theia-lock"
    ;;
  theia-bare)
    name=theia-bare
    desc="Theia Wayland compositor only (no bar or shell)"
    long="Theia's compositor on its own: no bar, notifications or lock screen, so
 you bring your own. Pick the \"Theia (bare)\" session in your login manager."
    install -Dm755 "$bin" "$pkg/usr/bin/theia-bare"
    install -Dm755 "$here/theia-bare-session" "$pkg/usr/bin/theia-bare-session"
    install -Dm644 "$here/theia-bare.desktop" "$pkg/usr/share/wayland-sessions/theia-bare.desktop"
    install -Dm644 "$here/theia-bare-portals.conf" "$pkg/usr/share/xdg-desktop-portal/theia-bare-portals.conf"
    ;;
  *) echo "unknown flavor: $flavor" >&2; exit 2 ;;
esac

# Docs and licensing: GPL text lives in base-files' common-licenses.
doc=$pkg/usr/share/doc/$name
install -Dm644 "$here/PACKAGES.md" "$doc/PACKAGES.md"
install -Dm644 "$root/TRADEMARK.md" "$doc/TRADEMARK.md"
cat > "$work/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Theia
Source: https://github.com/Aion-Kosmos/TheiaDE

Files: *
Copyright: 2026 viewerofall
License: GPL-3.0-only
 On Debian systems, the full text of the GNU General Public License
 version 3 can be found in /usr/share/common-licenses/GPL-3.

The Theia name and logo are covered by TRADEMARK.md (installed beside this
file); the GPL does not grant any trademark rights.
EOF
install -Dm644 "$work/copyright" "$doc/copyright"

# Runtime dependencies: let dpkg work them out from what the binary links.
# (An empty debian/control is all dpkg-shlibdeps needs to run standalone.)
mkdir -p "$work/debian"
: > "$work/debian/control"
shlibs=$(cd "$work" && dpkg-shlibdeps -O -e"$bin" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
[ -n "$shlibs" ] || { echo "dpkg-shlibdeps produced no Depends for $bin" >&2; exit 1; }

# Anything under /etc is a conffile.
if [ -d "$pkg/etc" ]; then
  (cd "$pkg" && find etc -type f | sed 's#^#/#') > "$pkg/DEBIAN/conffiles"
fi

size=$(du -sk "$pkg" | cut -f1)
{
  echo "Package: $name"
  echo "Version: $ver"
  echo "Section: x11"
  echo "Priority: optional"
  echo "Architecture: $arch"
  echo "Installed-Size: $size"
  echo "Maintainer: ${GITHUB_ACTOR:-viewerofall} <${GITHUB_ACTOR:-viewerofall}@users.noreply.github.com>"
  echo "Homepage: https://github.com/Aion-Kosmos/TheiaDE"
  echo "Depends: $shlibs"
  echo "Recommends: xdg-desktop-portal, xdg-desktop-portal-gtk, xdg-desktop-portal-wlr, pipewire, wireplumber, polkitd"
  echo "Suggests: xwayland, fonts-jetbrains-mono"
  echo "Description: $desc"
  echo " $long"
} > "$pkg/DEBIAN/control"

dpkg-deb --root-owner-group --build "$pkg" "$out/${name}_${ver}_${arch}.deb"
