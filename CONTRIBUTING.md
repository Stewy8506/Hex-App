# Contributing

Thanks for your interest in contributing to **Hex Desktop** — the native GPU-accelerated desktop client for HEX Agent.

---

## Getting Started

### Prerequisites

| Requirement | Details |
|:---|:---|
| **Rust** | Stable toolchain (Edition 2021) |
| **macOS + Xcode** | Full Xcode with Metal shader toolchain (`xcrun metal`) |
| **Python 3.10+** | For the HEX Agent runtime (optional for build, required for `cargo run`) |

> [!NOTE]
> `.cargo/config.toml` stays portable across standard and beta Xcode setups. If `xcode-select -p` points to CommandLineTools without a Metal toolchain, export `DEVELOPER_DIR`:
> ```bash
> export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
> ```

### Setup

```bash
# Clone both repos as siblings
mkdir hex-workspace && cd hex-workspace
git clone https://github.com/Stewy8506/Hex-Agent.git Harness
git clone https://github.com/Stewy8506/Hex-App.git  Hex-App

# Optional: set up the Python runtime for running the app
cd Harness
python3 -m venv .venv && source .venv/bin/activate
pip install -e ".[full]"
cd ../Hex-App
```

If your `Harness` checkout isn't at `../Harness`, set `HEX_REPO_ROOT=/path/to/Harness`.

---

## Development Commands

Run everything from the `Hex-App` root:

```bash
# Type-check
cargo check --workspace --locked

# Lint (strict zero-warning gate across all crates and tests)
cargo clippy --workspace --all-targets --locked -- -D warnings

# Build docs (zero warnings required)
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked

# Full test suite
cargo test --workspace --locked

# Launch the app
cargo run -p hex-desktop
```

---

## Conventions

### Themes & Design Tokens

- Preserve the three `ThemePreset` definitions in `apps/desktop/src/theme.rs` and `InterfaceDensity` scaling
- Contrast ratios are enforced by `apps/desktop/tests/test_theme_and_window.rs` — don't weaken them

### Fonts

- Embedded TTFs in `apps/desktop/assets/fonts/` must retain valid SFNT `OS/2` weight classes for Windows DirectWrite compatibility
- Validated by `apps/desktop/tests/test_fonts.rs`

### Icons

- All SVGs in `apps/desktop/assets/icons/` must be 16×16 stroke icons with `stroke="currentColor"` and `stroke-width="1.3"`
- Validated by `apps/desktop/tests/test_icons.rs`

### Motion & Accessibility

- Route all animations through `MotionSystem` or `RevealMotion`/`ControlMotion` using standardized presets (`SMOOTH`, `SNAPPY`, `BOUNCY`)
- **Never** animate per-chunk streaming text
- Respect `MotionPolicy` / `MotionPreference` on every animated surface
- See [Motion Architecture](docs/motion-architecture.md)

### Shortcuts & Preferences

- Global shortcuts must validate against OS/text-editing reservations via `validate_keybinding`
- Desktop preferences go in `DesktopPreferences`, serialized atomically via temp-file rename

### Documentation

- Document new public modules with `//!` headers
- Document public types, variants, constants, and methods with `///` doc comments
- Keep `README.md` and `docs/` in sync with shipping code
- `cargo doc -p hex-desktop --no-deps` must complete with zero warnings

---

## Commit Format

We use [Conventional Commits](https://www.conventionalcommits.org/):

```
feat(scope): add new feature
fix(scope): correct a bug
docs(scope): update documentation
refactor(scope): restructure without behavior change
test(scope): add or update tests
```

---

## Pull Request Checklist

Before submitting your PR, make sure:

- [ ] **Main is green:** `cargo test --workspace --locked` passes locally (do not merge or stack work on known red tests; fix or revert regressions first)
- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` is clean
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` produces zero warnings
- [ ] PR description covers user-visible behavior and verification performed
- [ ] Cross-repo impacts noted (if your change requires a matching `hex-protocol` update)
- [ ] Changes are focused — no unrelated cleanups mixed in
- [ ] If tests fail in CI, inspect the uploaded test-log artifact and include the root cause/fix in the PR

---

## Questions?

Open an issue on [Stewy8506/Hex-App](https://github.com/Stewy8506/Hex-App/issues) or reach out to `@Stewy8506`.
