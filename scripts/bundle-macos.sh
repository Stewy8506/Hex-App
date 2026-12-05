#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DESKTOP_DIR="${ROOT_DIR}/apps/desktop"
APP_NAME="HEX.app"
BUILD_PROFILE="${1:-release}"
ARCH_MODE="${MACOS_ARCH:-host}" # host | arm64 | x86_64 | universal

detect_developer_dir() {
  if [[ -n "${DEVELOPER_DIR:-}" ]]; then
    return 0
  fi
  if xcrun -sdk macosx --find metal >/dev/null 2>&1; then
    return 0
  fi
  for candidate in \
    "/Applications/Xcode.app/Contents/Developer" \
    "/Applications/Xcode-beta.app/Contents/Developer"
  do
    if [[ -d "${candidate}" ]]; then
      export DEVELOPER_DIR="${candidate}"
      echo "Detected DEVELOPER_DIR=${DEVELOPER_DIR}"
      return 0
    fi
  done
  echo "error: no Metal-capable Xcode toolchain found (run xcode-select -s or set DEVELOPER_DIR)" >&2
  exit 1
}

detect_developer_dir

PROFILE_FLAGS=()
TARGET_SUBDIR="debug"
if [[ "${BUILD_PROFILE}" == "release" ]]; then
  PROFILE_FLAGS+=(--release)
  TARGET_SUBDIR="release"
fi

build_for_arch() {
  local arch="$1"
  # Accept the common macOS spelling as well as the Rust target triple name.
  case "${arch}" in
    arm64) arch="aarch64" ;;
    host|aarch64|x86_64) ;;
    *)
      echo "error: unsupported macOS architecture '${arch}' (use host, aarch64, x86_64, or universal)" >&2
      exit 1
      ;;
  esac
  if [[ "${arch}" == "host" ]]; then
    cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" -p hex-desktop --locked "${PROFILE_FLAGS[@]}"
    echo "${ROOT_DIR}/target/${TARGET_SUBDIR}/hex-desktop"
  else
    local triple="${arch}-apple-darwin"
    cargo build --manifest-path "${ROOT_DIR}/Cargo.toml" -p hex-desktop --locked --target "${triple}" "${PROFILE_FLAGS[@]}"
    echo "${ROOT_DIR}/target/${triple}/${TARGET_SUBDIR}/hex-desktop"
  fi
}

echo "Building hex-desktop (${BUILD_PROFILE}, arch=${ARCH_MODE})..."
OUT_DIR="${ROOT_DIR}/target/${TARGET_SUBDIR}"
mkdir -p "${OUT_DIR}"

if [[ "${ARCH_MODE}" == "universal" ]]; then
  ARM_BIN="$(build_for_arch aarch64)"
  X64_BIN="$(build_for_arch x86_64)"
  BIN_PATH="${OUT_DIR}/hex-desktop-universal"
  lipo -create "${ARM_BIN}" "${X64_BIN}" -output "${BIN_PATH}"
else
  BIN_PATH="$(build_for_arch "${ARCH_MODE}")"
fi

APP_BUNDLE="${OUT_DIR}/${APP_NAME}"
CONTENTS_DIR="${APP_BUNDLE}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

rm -rf "${APP_BUNDLE}"
mkdir -p "${MACOS_DIR}" "${RESOURCES_DIR}"

APP_VERSION="${HEX_BUNDLE_VERSION:-$(awk -F'"' '/^version =/{print $2; exit}' "${DESKTOP_DIR}/Cargo.toml")}"
BUILD_SHA="$(git -C "${ROOT_DIR}" rev-parse --short HEAD 2>/dev/null || echo "1")"

cp "${BIN_PATH}" "${MACOS_DIR}/hex-desktop"
chmod +x "${MACOS_DIR}/hex-desktop"
cp "${DESKTOP_DIR}/assets/Info.plist" "${CONTENTS_DIR}/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString ${APP_VERSION}" "${CONTENTS_DIR}/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion ${BUILD_SHA}" "${CONTENTS_DIR}/Info.plist"
cp "${DESKTOP_DIR}/assets/branding/AppIcon.icns" "${RESOURCES_DIR}/AppIcon.icns"
cp -R "${DESKTOP_DIR}/assets" "${RESOURCES_DIR}/assets"
find "${RESOURCES_DIR}/assets" -name '.DS_Store' -delete

if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  echo "Codesigning ${APP_BUNDLE} with ${CODESIGN_IDENTITY}..."
  codesign --force --deep --options runtime --timestamp --sign "${CODESIGN_IDENTITY}" "${APP_BUNDLE}"
  codesign --verify --deep --strict "${APP_BUNDLE}"
fi

echo "Bundled: ${APP_BUNDLE}"

if [[ "${CREATE_DMG:-1}" == "1" ]]; then
  DMG_NAME="HEX-Desktop-${APP_VERSION}-${ARCH_MODE}.dmg"
  DMG_PATH="${OUT_DIR}/${DMG_NAME}"
  STAGE_DIR="${OUT_DIR}/dmg-staging"
  rm -rf "${STAGE_DIR}" "${DMG_PATH}"
  mkdir -p "${STAGE_DIR}"
  cp -R "${APP_BUNDLE}" "${STAGE_DIR}/"
  ln -s /Applications "${STAGE_DIR}/Applications"
  hdiutil create -volname "HEX Desktop" -srcfolder "${STAGE_DIR}" -ov -format UDZO "${DMG_PATH}" >/dev/null
  rm -rf "${STAGE_DIR}"

  if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
    codesign --force --timestamp --sign "${CODESIGN_IDENTITY}" "${DMG_PATH}"
  fi
  if [[ -n "${NOTARY_KEYCHAIN_PROFILE:-}" ]]; then
    echo "Submitting ${DMG_PATH} for notarization..."
    xcrun notarytool submit "${DMG_PATH}" --keychain-profile "${NOTARY_KEYCHAIN_PROFILE}" --wait
    xcrun stapler staple "${DMG_PATH}"
  fi
  shasum -a 256 "${DMG_PATH}" > "${DMG_PATH}.sha256"
  echo "Packaged DMG: ${DMG_PATH}"
fi
