# Contributing to `Hex-App` (`hex-desktop`)

Thank you for contributing to **`hex-desktop`**, the native GPU-accelerated desktop cockpit for HEX Agent.

---

## 1. Prerequisites & Sibling Workspace Layout

`hex-desktop` path-depends on `hex-protocol` from the sibling [`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent) repository (`Cargo.toml` expects `../Harness/crates/hex-protocol`) and spawns that repository's Python ACP server at runtime.

- **Rust toolchain:** Stable Rust & Cargo (Edition `2021`).
- **macOS (primary CI target):** Full Xcode with the Metal shader toolchain (`xcrun metal`). Note that `.cargo/config.toml` sets `DEVELOPER_DIR = "/Applications/Xcode-beta.app/Contents/Developer"`; if you use standard Xcode, override it in your environment:
  ```bash
  export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
  ```
- **Sibling `Harness` checkout & Python 3.10+:** Required for building (`hex-protocol`) and running the live desktop app against `harness_core.client.cli acp`.

### Clone & Set Up

```bash
mkdir -p hex-workspace && cd hex-workspace
git clone https://github.com/Stewy8506/Hex-Agent.git Harness
git clone https://github.com/Stewy8506/Hex-App.git Hex-App

# Optional: set up the Harness Python runtime for launching `cargo run -p hex-desktop`
cd Harness
python3 -m venv .venv
source .venv/bin/activate
python -m pip install -e ".[full]"
cd ../Hex-App
```

If your `Harness` checkout lives outside `../Harness` at runtime, set `HEX_REPO_ROOT=/path/to/Harness` (and optionally `HEX_PYTHON_BIN=/path/to/python`).

---

## 2. Development & Verification Commands

Run all commands from the `Hex-App` repository root:

```bash
# Type-check and lint
cargo check -p hex-desktop
cargo clippy -p hex-desktop --all-targets

# Build API documentation (must produce zero warnings)
cargo doc -p hex-desktop --no-deps

# Run all unit and GPUI integration tests (302 tests)
cargo test -p hex-desktop

# Run unit tests only
cargo test -p hex-desktop --lib

# Run integration test binaries only
cargo test -p hex-desktop --tests

# Launch the desktop application (requires a working Harness Python runtime)
cargo run -p hex-desktop
```

---

## 3. Architectural & Quality Conventions

### UI, Design Tokens, & Assets
- **Theme & contrast:** Preserve the token definitions in `src/theme.rs` (`ThemePreset::Hermes`, `ThemePreset::Midnight`, `ThemePreset::Mono`) and `InterfaceDensity` scaling (`HermesTheme::space`). Contrast ratios are enforced by `tests/test_theme_and_window.rs`.
- **Fonts:** Embedded static TTFs in `assets/fonts/` (`ApfelGrotezk-{Regular,Bold}.ttf`, `GeistMono-{Regular,Medium}.ttf`) must retain valid SFNT `OS/2` weight classes for Windows DirectWrite compatibility (`tests/test_fonts.rs`).
- **SVG icons:** All icons in `assets/icons/` must remain `16×16` stroke SVGs (`stroke="currentColor"`, `stroke-width="1.3"`), verified by `tests/test_icons.rs`.

### Motion & Accessibility
- Route all spatial and opacity animations through `MotionSystem` (`src/ui/motion/system.rs`) or `RevealMotion` / `ControlMotion` (`src/ui/motion/interaction.rs`), using the standardized `SMOOTH`, `SNAPPY`, and `BOUNCY` presets (`src/ui/motion/presets.rs`).
- Never animate per-chunk streaming text deltas (`src/chat.rs`).
- Respect `MotionPolicy` / `MotionPreference` (`System`, `Reduced`, `Full`) on every animated surface.

### Shortcuts & Preferences
- Global shortcuts (`src/shortcuts.rs`) must validate fixed OS/text-editing reservations (`validate_keybinding` / `keybind_conflict`) and stay isolated from native text inputs.
- Desktop-only preferences belong in `DesktopPreferences` (`src/preferences.rs`), serialized atomically via temp-file + rename and preserving backward-compatible deserialization.

### Documentation & Rustdoc
- Document new public modules with `//!` headers and public types, variants, constants, and methods with concise `///` doc comments.
- Keep `README.md` and `docs/` synchronized with shipping code, and ensure `cargo doc -p hex-desktop --no-deps` completes with zero broken intra-doc links or warnings.

---

## 4. Commit & Pull Request Guidelines

- **Commit format:** Conventional Commits (`feat(scope): ...`, `fix(scope): ...`, `docs(scope): ...`, `refactor(scope): ...`, `test(scope): ...`).
- **Pull requests:**
  - Describe the user-visible behavior, protocol/preference impact, and verification performed.
  - Attach passing `cargo test -p hex-desktop`, `cargo clippy -p hex-desktop --all-targets`, and `cargo doc -p hex-desktop --no-deps` results.
  - Note any cross-repo dependency changes if your PR requires a matching update in `Stewy8506/Hex-Agent` (`hex-protocol`).
  - Keep changes focused; avoid mixing unrelated cleanups into feature or bugfix PRs.
