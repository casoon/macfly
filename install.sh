#!/bin/sh
# Kept so older links keep working. Runs the installer that each release ships
# (built by dist), which verifies the SHA-256 checksum before installing.
#   MACFLY_VERSION=v0.15.0   install a specific release (default: latest)
#   INSTALL_DIR=<dir>        install there without touching PATH
#                            (default: the directory of an existing writable macfly, else ~/.local/bin)
set -eu

if [ "$(uname -s)" != Darwin ]; then
  echo "MacFly automates macOS apps and requires macOS (detected: $(uname -s))." >&2
  exit 1
fi

version="${MACFLY_VERSION:-latest}"
if [ "$version" = "latest" ]; then
  url="https://github.com/casoon/macfly/releases/latest/download/macfly-installer.sh"
else
  url="https://github.com/casoon/macfly/releases/download/v${version#v}/macfly-installer.sh"
fi

dir="${INSTALL_DIR:-}"
if [ -z "$dir" ]; then
  existing="$(command -v macfly 2>/dev/null || true)"
  if [ -n "$existing" ] && [ -w "$(dirname "$existing")" ]; then
    dir="$(dirname "$existing")"
  fi
fi
if [ -n "$dir" ]; then
  MACFLY_UNMANAGED_INSTALL="$dir"
  export MACFLY_UNMANAGED_INSTALL
fi
curl --proto '=https' --tlsv1.2 -LsSf "$url" | sh
