# Testing & Verification

`hex-desktop` carries **302 automated tests** (`228` unit tests in `src/lib.rs` + `74` integration/acceptance tests across `tests/*.rs`), alongside `cargo clippy` and `cargo doc` validation.

---

## 1. Quick Verification Commands

Run all commands from the `Hex-App` repository root (with sibling `../Harness` present for `hex-protocol`):

```bash
# Run the full test suite (unit + integration)
cargo test -p hex-desktop

# Run library unit tests only (228 tests)
cargo test -p hex-desktop --lib

# Run integration test binaries only (74 tests across 7 suites)
cargo test -p hex-desktop --tests

# Run a single integration test file
cargo test -p hex-desktop --test test_chat_flow

# Type-check, lint, and verify zero Rustdoc warnings
cargo check -p hex-desktop
cargo clippy -p hex-desktop --all-targets
cargo doc -p hex-desktop --no-deps
```

> **macOS Metal Toolchain Note:** `.cargo/config.toml` sets `DEVELOPER_DIR = "/Applications/Xcode-beta.app/Contents/Developer"`. Override `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer` when using standard Xcode.

---

## 2. Test Suite Inventory

### Library Unit Tests (`src/lib.rs` — 228 tests)

Unit tests live alongside implementation modules and verify:
- **Motion math & frame simulation (`src/ui/motion/`):** Preset identities (`SMOOTH`, `SNAPPY`, `BOUNCY`), critically damped monotonicity, bounded `BOUNCY` overshoot, mid-flight `retarget` continuity, `handoff` momentum, `1/30s` `dt` clamping, `MotionSystem::tick` zero-idle-driver shutdown, shortest-hue `lerp_hsla`, and `MotionPolicy` reduced-motion rules.
- **ACP transport (`src/acp_bridge.rs`):** Notification parsing (`session/update`, `session/approvalRequest`, `cloud/event`), stream delta coalescing (`AcpEvent::coalesce`), paged resume, and reconnect state transitions.
- **Preferences & shortcuts (`src/preferences.rs`, `src/shortcuts.rs`):** Atomic `preferences.json` round-trips, legacy `reduce_motion` boolean migration, explicitly unbound shortcuts, and OS/text-editing conflict rejection.
- **UI & theme logic (`src/theme.rs`, `src/ui/`):** Contrast ratios, Markdown AST/inline parsing, `safe_link_url` sanitization, diff classification, token formatting, session grouping, and modal state machines (`settings.rs`, `palette.rs`, `model_picker.rs`, `approval.rs`, `account.rs`, `session_actions.rs`, `text_input.rs`).

### Integration & GPUI Acceptance Suites (`tests/` — 74 tests)

| Test Binary | Tests | What It Verifies |
| :--- | ---: | :--- |
| `tests/test_chat_flow.rs` | 32 | Full `ChatView` vertical slice over duplex ACP pipes: streaming, tool cards, diffs, copy/retry, Command Palette, session switching & drafts, cancel/failures, all modals, `SettingsSection` flows (`providers`, `tools`, `skills`, `gcPreview`, `Appearance`, `MotionDisplay`, `Keyboard`, `Notifications`), `AN1`–`AN4` spring behavior, clipboard isolation, undo/redo, header drag, and viewport clamping |
| `tests/test_reconnect_catalog_resume.rs` | 15 | Startup model identity, supervised exponential-backoff reconnect, Home-to-Session model forwarding, live `session/models` refresh/switch, paged `session/load` resume, out-of-order response guards, and bounded background title hydration |
| `tests/test_feed_and_composer.rs` | 9 | `TokenGaugeWidget`, `ThinkingDisclosure`, `DiffView`, `MessageFeed`, `ApprovalCard` lifecycle, file attachments, `PromptComposer`, and `AppShell` |
| `tests/test_theme_and_window.rs` | 7 | Byte-exact palette tokens, `MockupTypeScale`, WCAG contrast ratios, `WindowConfig` bounds/titlebar options, and `AppShell` inside GPUI test context |
| `tests/test_desktop_integration.rs` | 6 | Mock ACP stdio handshake, `AppShell` streaming, 15m approval lease payload (`leaseTtlSeconds`), Command Palette, Model Picker, and shortcuts/menus |
| `tests/test_icons.rs` | 4 | Validates all 30 bundled SVGs in `assets/icons/` conform to `16×16` `stroke="currentColor"` formatting and palette icon resolution |
| `tests/test_fonts.rs` | 1 | Validates embedded static TTF registration (`init_app`) and SFNT/`OS/2` weight classes (`400`/`500`/`700`) for Windows DirectWrite compatibility |

---

## 3. Headless GPUI Testing & CI Scope

- **Headless test platform:** `#[gpui::test]` suites run against GPUI's `TestAppContext` / `VisualTestContext` (`test-support` feature in `Cargo.toml`) using synthetic duplex ACP pipes and `NoopTextSystem` (`tests/test_fonts.rs`).
- **Continuous Integration (`.github/workflows/ci.yml`):** Runs on `macos-latest` on pushes and PRs to `master`, checks out `Hex-App` and `Stewy8506/Hex-Agent` (`main` -> `Harness`) as siblings, and runs `cargo build` and `cargo test` against `Hex-App/Cargo.toml`.
- **Platform caveat:** Interactive Metal window rendering, live Python ACP subprocess execution, and Windows/Linux target builds are verified manually outside CI.
