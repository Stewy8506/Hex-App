#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="${ROOT_DIR}/apps/desktop"
APP_NAME="HEX.app"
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

APP_VERSION="$(awk -F'"' '/^version =/{print $2; exit}' "${DESKTOP_DIR}/Cargo.toml")"
BUILD_SHA="$(git -C "${ROOT_DIR}" rev-parse --short HEAD 2>/dev/null || echo "1")"

cp "${BIN_PATH}" "${MACOS_DIR}/hex-desktop"
cp "${DESKTOP_DIR}/assets/Info.plist" "${CONTENTS_DIR}/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString ${APP_VERSION}" "${CONTENTS_DIR}/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${BUILD_SHA}" "${CONTENTS_DIR}/Info.plist"
cp "${DESKTOP_DIR}/assets/branding/AppIcon.icns" "${RESOURCES_DIR}/AppIcon.icns"
cp -R "${DESKTOP_DIR}/assets" "${RESOURCES_DIR}/assets"
find "${RESOURCES_DIR}/assets" -name '.DS_Store' -delete

echo "Bundled: ${APP_BUNDLE}"
