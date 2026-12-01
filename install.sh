#!/bin/sh
# OpenFetch installer for Linux and macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/Mayaiscool01/Openfetch/main/install.sh | sh
#
# Downloads the prebuilt binary for this machine from the latest GitHub
# release, checks its SHA-256 and puts it in ~/.local/bin (no root needed).
# If there is no prebuilt binary for this machine, it builds from source with
# cargo instead (when cargo is installed).
#
# Options (pass after `sh -s --` when piping):
#   --version vX.Y.Z   install that release instead of the latest
#   --dir DIR          install into DIR instead of ~/.local/bin
#   --source           skip the download and build from source with cargo
#   --uninstall        remove openfetch from DIR
#
# The same settings can come from OPENFETCH_VERSION and OPENFETCH_INSTALL_DIR.

set -eu

REPO=${OPENFETCH_REPO:-Mayaiscool01/Openfetch}
VERSION=${OPENFETCH_VERSION:-latest}
INSTALL_DIR=${OPENFETCH_INSTALL_DIR:-"$HOME/.local/bin"}
# Where release files are fetched from; overridable for mirrors and testing.
DOWNLOAD_BASE=${OPENFETCH_DOWNLOAD_BASE:-"https://github.com/$REPO/releases/download"}
MODE=binary

say() { printf '%s\n' "openfetch-install: $*"; }
die() { printf '%s\n' "openfetch-install: error: $*" >&2; exit 1; }

while [ $# -gt 0 ]; do
  case $1 in
    --version) [ $# -ge 2 ] || die "--version needs a value"; VERSION=$2; shift 2 ;;
    --dir) [ $# -ge 2 ] || die "--dir needs a value"; INSTALL_DIR=$2; shift 2 ;;
    --source) MODE=source; shift ;;
    --uninstall) MODE=uninstall; shift ;;
    -h|--help) sed -n '2,19p' "$0" 2>/dev/null | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1 (try --help)" ;;
  esac
done

if [ "$MODE" = uninstall ]; then
  if [ -e "$INSTALL_DIR/openfetch" ]; then
    rm -f "$INSTALL_DIR/openfetch"
    say "removed $INSTALL_DIR/openfetch"
  else
    say "nothing to remove at $INSTALL_DIR/openfetch"
  fi
  say "your config (~/.config/openfetch) was left alone"
  exit 0
fi

have() { command -v "$1" >/dev/null 2>&1; }

# fetch URL FILE
fetch() {
  if have curl; then
    curl -fsSL --retry 2 -o "$2" "$1"
  elif have wget; then
    wget -q -O "$2" "$1"
  else
    die "need curl or wget"
  fi
}

# Prints the tag the /releases/latest page redirects to (no API, no rate limit).
latest_tag() {
  url="https://github.com/$REPO/releases/latest"
  if have curl; then
    final=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$url" 2>/dev/null) || return 1
  elif have wget; then
    final=$(wget -q --max-redirect=5 -S --spider "$url" 2>&1 | sed -n 's/^ *[Ll]ocation: *//p' | tail -n 1 | tr -d '\r')
  else
    return 1
  fi
  case $final in
    */releases/tag/*) printf '%s\n' "${final##*/}" ;;
    *) return 1 ;;
  esac
}

detect_target() {
  os=$(uname -s)
  arch=$(uname -m)
  case $arch in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) return 1 ;;
  esac
  case $os in
    Linux)
      # Release binaries link against glibc; musl systems (Alpine, ...) build from source.
      if (ldd --version 2>&1 || true) | grep -qi musl; then return 1; fi
      printf '%s\n' "$arch-unknown-linux-gnu" ;;
    Darwin)
      # An x86_64 shell under Rosetta on Apple Silicon still wants the arm64 build.
      if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
        arch=aarch64
      fi
      printf '%s\n' "$arch-apple-darwin" ;;
    *) return 1 ;;
  esac
}

sha256_of() {
  if have sha256sum; then
    sha256sum "$1" | cut -d' ' -f1
  elif have shasum; then
    shasum -a 256 "$1" | cut -d' ' -f1
  else
    return 1
  fi
}

path_hint() {
  case ":$PATH:" in
    *":$INSTALL_DIR:"*) ;;
    *)
      say "$INSTALL_DIR is not on your PATH. Add this to your shell config:"
      printf '\n    export PATH="%s:$PATH"\n\n' "$INSTALL_DIR"
      ;;
  esac
}

install_from_source() {
  have cargo || die "no prebuilt binary for this machine and cargo is not installed.
Install Rust (https://rustup.rs or your distro's 'cargo' package) and run this again."
  say "building from source with cargo (this takes a minute or two)"
  if [ "$VERSION" = latest ]; then
    cargo install --locked --git "https://github.com/$REPO" openfetch
  else
    cargo install --locked --git "https://github.com/$REPO" --tag "$VERSION" openfetch
  fi
  say "installed to ${CARGO_HOME:-$HOME/.cargo}/bin/openfetch"
  say "make sure ${CARGO_HOME:-$HOME/.cargo}/bin is on your PATH, then run: openfetch"
}

if [ "$MODE" = source ]; then
  install_from_source
  exit 0
fi

if ! target=$(detect_target); then
  say "no prebuilt binary for $(uname -s) $(uname -m)"
  install_from_source
  exit 0
fi

if [ "$VERSION" = latest ]; then
  if ! VERSION=$(latest_tag); then
    say "could not find a published release"
    install_from_source
    exit 0
  fi
fi

name="openfetch-$VERSION-$target"
tmp=$(mktemp -d 2>/dev/null || mktemp -d -t openfetch)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' INT TERM

say "downloading OpenFetch $VERSION for $target"
fetch "$DOWNLOAD_BASE/$VERSION/$name.tar.gz" "$tmp/$name.tar.gz" ||
  die "download failed: $DOWNLOAD_BASE/$VERSION/$name.tar.gz"

if fetch "$DOWNLOAD_BASE/$VERSION/$name.tar.gz.sha256" "$tmp/sum" 2>/dev/null; then
  want=$(cut -d' ' -f1 < "$tmp/sum")
  if got=$(sha256_of "$tmp/$name.tar.gz"); then
    [ "$want" = "$got" ] || die "checksum mismatch for $name.tar.gz (expected $want, got $got)"
    say "checksum ok"
  else
    say "warning: no sha256sum or shasum found, skipping the checksum check"
  fi
else
  say "warning: no checksum file published for this release, skipping the check"
fi

tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
[ -f "$tmp/$name/openfetch" ] || die "archive did not contain $name/openfetch"

mkdir -p "$INSTALL_DIR"
# Copy then rename so a running openfetch is never left half-written.
cp "$tmp/$name/openfetch" "$INSTALL_DIR/.openfetch.new"
chmod 755 "$INSTALL_DIR/.openfetch.new"
mv -f "$INSTALL_DIR/.openfetch.new" "$INSTALL_DIR/openfetch"

say "installed OpenFetch $VERSION to $INSTALL_DIR/openfetch"
path_hint
say "run 'openfetch', or 'openfetch --init-config' to create ~/.config/openfetch/config.toml"
