#!/usr/bin/env sh
set -eu

REPO="${REPO:-Aion-Kosmos/TheiaDE}"
VERSION="${VERSION:-latest}"

if [ "$(id -u)" -ne 0 ]; then
    echo "[cerberus] run this installer as root" >&2
    exit 1
fi

need_cmd() {
    if ! command -v "$1" >/dev/null 2>&1; then
        echo "[cerberus] missing required command: $1" >&2
        exit 1
    fi
}

fetch() {
    url=$1
    out=$2
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$url" -o "$out"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$out" "$url"
    else
        echo "[cerberus] need curl or wget to download release assets" >&2
        exit 1
    fi
}

require_file() {
    if [ ! -f "$1" ]; then
        echo "[cerberus] missing required file: $1" >&2
        exit 1
    fi
}

resolve_version() {
    if [ "$VERSION" != "latest" ]; then
        printf '%s\n' "$VERSION"
        return
    fi

    need_cmd sed
    tmp=$(mktemp)
    fetch "https://api.github.com/repos/${REPO}/releases/latest" "$tmp"
    version=$(sed -n 's/.*"tag_name":[[:space:]]*"\([^"]*\)".*/\1/p' "$tmp" | head -n 1)
    rm -f "$tmp"
    if [ -z "$version" ]; then
        echo "[cerberus] could not resolve latest release tag" >&2
        exit 1
    fi
    printf '%s\n' "$version"
}

download_bundle() {
    need_cmd mktemp
    need_cmd tar
    TMPDIR_CERBERUS=$(mktemp -d)
    trap 'rm -rf "$TMPDIR_CERBERUS"' EXIT INT TERM

    version=$(resolve_version)
    archive="$TMPDIR_CERBERUS/cerberus.tar.gz"
    fetch "https://github.com/${REPO}/releases/download/${version}/cerberus.tar.gz" "$archive"
    tar -xzf "$archive" -C "$TMPDIR_CERBERUS"
}

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
DIST_DIR="$SCRIPT_DIR/dist"
BIN_SRC="$SCRIPT_DIR/cerberus"
PAM_SRC="$DIST_DIR/pam.d/cerberus"
SERVICE_SRC="$DIST_DIR/cerberus.service"

if [ ! -f "$BIN_SRC" ] || [ ! -f "$PAM_SRC" ] || [ ! -f "$SERVICE_SRC" ]; then
    download_bundle
    SCRIPT_DIR="$TMPDIR_CERBERUS/cerberus"
    DIST_DIR="$SCRIPT_DIR/dist"
    BIN_SRC="$SCRIPT_DIR/cerberus"
    PAM_SRC="$DIST_DIR/pam.d/cerberus"
    SERVICE_SRC="$DIST_DIR/cerberus.service"
fi

require_file "$BIN_SRC"
require_file "$PAM_SRC"
require_file "$SERVICE_SRC"

install -Dm755 "$BIN_SRC" /usr/local/bin/cerberus
install -Dm644 "$PAM_SRC" /etc/pam.d/cerberus
install -Dm644 "$SERVICE_SRC" /etc/systemd/system/cerberus.service

systemctl daemon-reload

cat <<EOF
[cerberus] installed:
  /usr/local/bin/cerberus
  /etc/pam.d/cerberus
  /etc/systemd/system/cerberus.service

[cerberus] next:
  systemctl disable getty@tty1.service
  systemctl enable cerberus.service

[cerberus] then reboot, or start cerberus manually after disabling tty1 getty.
EOF
