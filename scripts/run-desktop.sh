#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT_DIR}"

# GPUI compiles its Metal shaders during the build. Command Line Tools alone do
# not ship the `metal` compiler, so fall back to an installed Xcode bundle when
# the active toolchain cannot find one.
if ! xcrun -sdk macosx --find metal >/dev/null 2>&1; then
  for candidate in \
    "/Applications/Xcode.app/Contents/Developer" \
    "/Applications/Xcode-beta.app/Contents/Developer"
  do
    if [[ -d "${candidate}" ]]; then
      export DEVELOPER_DIR="${candidate}"
      echo "Using DEVELOPER_DIR=${DEVELOPER_DIR}"
      break
    fi
  done
fi

if ! xcrun -sdk macosx --find metal >/dev/null 2>&1; then
  echo "error: no Metal-capable Xcode toolchain found." >&2
  echo "Install full Xcode, or run: sudo xcode-select -s /Applications/Xcode.app" >&2
  exit 1
fi

exec cargo run -p hex-desktop -- "$@"
