#!/usr/bin/env bash
# Theia installer: downloads a release binary from GitHub, verifies its
# checksum, and optionally installs the login-manager session.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/Aion-Kosmos/TheiaDE/main/install.sh | bash
#   curl -fsSL https://raw.githubusercontent.com/Aion-Kosmos/TheiaDE/main/install.sh | FLAVOR=bare bash
#
# Options (env vars):
#   FLAVOR            — "full" (default: compositor + shell, installs theia-host)
#                       or "bare" (compositor only, installs theia-bare)
#   INSTALL_DIR       — where to install binaries (default: /usr/local/bin)
#   VERSION           — pin a specific tag (default: latest)
#   THEIA_SKIP_VERIFY  — set to 1 to install without checking SHA256SUMS
#                       (only for releases that predate checksums)

set -euo pipefail

REPO="Aion-Kosmos/TheiaDE"
FLAVOR="${FLAVOR:-full}"
INSTALL_DIR="${INSTALL_DIR:-/usr/local/bin}"
VERSION="${VERSION:-}"

# ── colour helpers ────────────────────────────────────────────────────────────
red()   { printf '\033[31m%s\033[0m\n' "$*"; }
green() { printf '\033[32m%s\033[0m\n' "$*"; }
bold()  { printf '\033[1m%s\033[0m\n'  "$*"; }
info()  { printf '  %s\n' "$*"; }

die() { red "error: $*"; exit 1; }

# ── flavor ────────────────────────────────────────────────────────────────────
case "$FLAVOR" in
  full) BIN="theia-host";  SESSION="theia-session";      DESKTOP="theia.desktop";      PORTALS="theia-portals.conf"
        # The lock screen's PAM service: the distro's own stack differs.
        if [ -f /etc/pam.d/system-auth ]; then PAMFILE="theia-lock"; else PAMFILE="theia-lock.debian"; fi ;;
  bare) BIN="theia-bare";  SESSION="theia-bare-session"; DESKTOP="theia-bare.desktop"; PORTALS="theia-bare-portals.conf"; PAMFILE="" ;;
  *)    die "FLAVOR must be \"full\" or \"bare\" (got \"$FLAVOR\")" ;;
esac

# ── small helpers ─────────────────────────────────────────────────────────────
# fetch URL DEST — curl or wget, quiet, fails on HTTP errors.
fetch() {
  if command -v curl &>/dev/null; then
    curl -fsSL -o "$2" "$1"
  elif command -v wget &>/dev/null; then
    wget -q -O "$2" "$1"
  else
    die "neither curl nor wget found"
  fi
}

# as_root CMD... — run directly when possible, through sudo otherwise.
as_root() {
  if [ "$(id -u)" -eq 0 ]; then
    "$@"
  elif command -v sudo &>/dev/null; then
    sudo "$@"
  else
    return 1
  fi
}

# put_file SRC DEST MODE — install a file, using sudo only when DEST's
# directory isn't writable.
put_file() {
  local src="$1" dest="$2" mode="$3" dir
  dir="$(dirname "$dest")"
  if [ -w "$dir" ] || { [ ! -e "$dir" ] && [ -w "$(dirname "$dir")" ]; }; then
    install -Dm"$mode" "$src" "$dest"
  else
    as_root install -Dm"$mode" "$src" "$dest" \
      || die "$dir is not writable and sudo is unavailable. Re-run as root or set INSTALL_DIR to a writable path."
  fi
}

# ── detect platform ───────────────────────────────────────────────────────────
OS="$(uname -s)"
ARCH="$(uname -m)"

[ "$OS" = "Linux" ] || die "Theia only supports Linux (got $OS)"

case "$ARCH" in
  x86_64)  TARGET="x86_64-unknown-linux-gnu" ;;
  aarch64) TARGET="aarch64-unknown-linux-gnu" ;;
  *)       die "unsupported architecture: $ARCH" ;;
esac

# ── resolve version ───────────────────────────────────────────────────────────
API="https://api.github.com/repos/${REPO}/releases"

if [ -z "$VERSION" ]; then
  bold "Fetching latest release..."
  VERSION="$(curl -fsSL "${API}/latest" | grep '"tag_name"' | sed 's/.*"tag_name": *"\([^"]*\)".*/\1/')"
  [ -n "$VERSION" ] || die "could not resolve latest release (is the repo public?)"
fi

RELEASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
ASSET="${BIN}-${TARGET}"

info "repo    : https://github.com/${REPO}"
info "version : ${VERSION}"
info "flavor  : ${FLAVOR}"
info "target  : ${TARGET}"
info "install : ${INSTALL_DIR}/${BIN}"
echo

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# ── download + verify ─────────────────────────────────────────────────────────
bold "Downloading ${ASSET}..."
fetch "${RELEASE_URL}/${ASSET}" "${TMP}/${BIN}" \
  || die "download failed — check that release ${VERSION} has asset ${ASSET}"

if [ "${THEIA_SKIP_VERIFY:-0}" = "1" ]; then
  info "skipping checksum verification (THEIA_SKIP_VERIFY=1)"
else
  bold "Verifying checksum..."
  fetch "${RELEASE_URL}/SHA256SUMS" "${TMP}/SHA256SUMS" \
    || die "release ${VERSION} has no SHA256SUMS. Refusing to install an unverified binary (set THEIA_SKIP_VERIFY=1 to override)."
  want="$(awk -v a="$ASSET" '$2 == a { print $1 }' "${TMP}/SHA256SUMS")"
  [ -n "$want" ] || die "SHA256SUMS has no entry for ${ASSET}"
  got="$(sha256sum "${TMP}/${BIN}" | awk '{ print $1 }')"
  [ "$want" = "$got" ] || die "checksum mismatch for ${ASSET} (expected ${want}, got ${got}). Not installing."
  info "sha256 ok : ${got}"
fi

# ── install ───────────────────────────────────────────────────────────────────
bold "Installing to ${INSTALL_DIR}/${BIN}..."
put_file "${TMP}/${BIN}" "${INSTALL_DIR}/${BIN}" 755

# ── default config (full flavor only) ─────────────────────────────────────────
# theia-bare writes its own ~/.config/theia-bare/config.toml on first run. For
# the full session, drop a starter config.toml so keybinds/output/background
# are easy to find and edit. Never overwrites an existing one.
if [ "$FLAVOR" = "full" ]; then
  CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/theia"
  CONFIG_FILE="${CONFIG_DIR}/config.toml"

  if [ -f "$CONFIG_FILE" ]; then
    info "config.toml already exists at ${CONFIG_FILE}, leaving it alone"
  else
    bold "Fetching default config.toml..."
    mkdir -p "$CONFIG_DIR"
    if fetch "${RELEASE_URL}/config.toml" "$CONFIG_FILE" 2>/dev/null; then
      info "installed : ${CONFIG_FILE}"
    else
      rm -f "$CONFIG_FILE"
      info "couldn't fetch config.toml (non-fatal), ${BIN} will use built-in defaults"
    fi
  fi
fi

# ── login manager session (dist) ──────────────────────────────────────────────
echo
reply=""
if [ -t 0 ]; then
  read -r -p "Install Theia into your login manager (Wayland desktop session)? [y/N] " reply
elif [ -e /dev/tty ]; then
  read -r -p "Install Theia into your login manager (Wayland desktop session)? [y/N] " reply < /dev/tty 2>/dev/null || true
fi

case "$reply" in
  [yY][eE][sS]|[yY])
    bold "Installing login manager session files..."
    DIST="${TMP}/dist"
    mkdir -p "$DIST"

    # Local checkout wins; otherwise the files at the release's own tag, so
    # the session scripts always match the binary just installed.
    ok=1
    for f in "$SESSION" "$DESKTOP" "$PORTALS"; do
      if [ -f "./dist/$f" ]; then
        cp "./dist/$f" "$DIST/$f"
      else
        fetch "https://raw.githubusercontent.com/${REPO}/${VERSION}/dist/${f}" "$DIST/$f" 2>/dev/null || ok=0
      fi
      [ -s "$DIST/$f" ] || ok=0
    done

    # Full session only: the lock screen's PAM service (never overwrites yours).
    if [ -n "$PAMFILE" ] && [ ! -e /etc/pam.d/theia-lock ]; then
      if [ -f "./crates/theia-lock/dist/pam.d/$PAMFILE" ]; then
        cp "./crates/theia-lock/dist/pam.d/$PAMFILE" "$DIST/$PAMFILE"
      else
        fetch "https://raw.githubusercontent.com/${REPO}/${VERSION}/crates/theia-lock/dist/pam.d/${PAMFILE}" "$DIST/$PAMFILE" 2>/dev/null || true
      fi
    fi

    if [ "$ok" = "1" ]; then
      put_file "$DIST/$SESSION" "${INSTALL_DIR}/${SESSION}"                       755
      put_file "$DIST/$DESKTOP" "/usr/share/wayland-sessions/${DESKTOP}"          644
      put_file "$DIST/$PORTALS" "/usr/share/xdg-desktop-portal/${PORTALS}"        644
      if [ -n "$PAMFILE" ] && [ -s "$DIST/$PAMFILE" ] && [ ! -e /etc/pam.d/theia-lock ]; then
        put_file "$DIST/$PAMFILE" "/etc/pam.d/theia-lock" 644
        info "installed : /etc/pam.d/theia-lock (lock screen authentication)"
      fi
      info "installed : ${INSTALL_DIR}/${SESSION}"
      info "installed : /usr/share/wayland-sessions/${DESKTOP}"
      info "installed : /usr/share/xdg-desktop-portal/${PORTALS}"
      green "Login manager session installed! Theia will now appear in your login manager."
      info "File choosers and screen sharing need xdg-desktop-portal, -gtk and -wlr (see dist/PACKAGES.md)."
    else
      info "couldn't fetch login session files (dist/) for ${VERSION}; skipping login manager entry"
    fi
    ;;
  *)
    info "Skipping login manager session install."
    ;;
esac

if [ "$FLAVOR" = "full" ]; then
  green "Done. Run: theia-host probe"
else
  green "Done. Log out and pick \"Theia (bare)\" in your login manager, or run: theia-bare start"
fi
