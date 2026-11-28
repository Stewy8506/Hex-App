#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APP_NAME="HEX Desktop.app"
BUILD_PROFILE="${1:-release}"

echo "Building hex-desktop (${BUILD_PROFILE})..."
if [[ "${BUILD_PROFILE}" == "release" ]]; then
  cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" -p hex-desktop --release
  BIN_PATH="${ROOT_DIR}/target/release/hex-desktop"
  OUT_DIR="${ROOT_DIR}/target/release"
else
  cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" -p hex-desktop
  BIN_PATH="${ROOT_DIR}/target/debug/hex-desktop"
  OUT_DIR="${ROOT_DIR}/target/debug"
fi

APP_BUNDLE="${OUT_DIR}/${APP_NAME}"
CONTENTS_DIR="${APP_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

rm -rf "${APP_BUNDLE}"
mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

cp "${BIN_PATH}" "${MACOS_DIR}/hex-desktop"
cp "${ROOT_DIR}/assets/Info.plist" "${CONTENTS_DIR}/Info.plist"
cp "${ROOT_DIR}/assets/branding/AppIcon.icns" "${RESOURCES_DIR}/AppIcon.icns"
cp -R "${ROOT_DIR}/assets" "${RESOURCES_DIR}/assets"

echo "Bundled: ${APP_BUNDLE}"
