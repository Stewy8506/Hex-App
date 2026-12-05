# Testing and Verification

Hex Desktop combines module-level Rust tests with headless GPUI acceptance tests. Test inventories change as features land; this guide describes coverage areas rather than freezing exact counts.

## Commands

Run from the `Hex-App` repository root:

```bash
# Build and run all unit and integration tests across the workspace
cargo test --workspace --locked

# Lint and API documentation (zero warnings enforced in CI)
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked

# One acceptance suite
cargo test -p hex-desktop --test test_chat_flow --locked
```

If `xcode-select -p` points at CommandLineTools without a Metal compiler, point `DEVELOPER_DIR` at your installed Xcode bundle before invoking Cargo (or run `./scripts/bundle-macos.sh`, which detects Xcode automatically):

```bash
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
```

## Unit Coverage

Unit tests live beside their implementation modules and cover:

- spring preset behavior, monotonicity, overshoot, retarget continuity, handoff, dt clamping, settle thresholds, and idle shutdown;
- color interpolation and reduced-motion policy;
- ACP notification parsing, coalescing, recovery validation, reconnect transitions, and secret-free extension notifications;
- extension manifest/lifecycle integration, modal filtering/navigation, approval queueing, stale-request guards, credential clipboard/undo/IME isolation, theme-token application, owner-bound structured fields, and stale presentation removal;
- atomic preference persistence, migration, shortcut validation, and conflict rejection;
- Markdown parsing, link sanitization, diff classification, token formatting, and session grouping;
- theme tokens, type scale, window configuration, and contrast assertions;
- font and icon asset validation;
- Teams workspace state transitions, task queue state, and vault result handling.

## Acceptance Suites

| Suite | Coverage |
| :--- | :--- |
| `test_chat_flow` | Vertical ACP flows: streaming, reasoning, tools, diffs, approvals, attachments, sessions, settings, Teams, motion, clipboard isolation, undo/redo, layout |
| `test_reconnect_catalog_resume` | Startup model identity, reconnect backoff, model forwarding/refresh, paged resume, out-of-order response guards, title hydration |
| `test_feed_and_composer` | Feed, composer, context presentation, disclosure state, diff rendering, approval lifecycle, AppShell |
| `test_theme_and_window` | Palette and type tokens, contrast ratios, window bounds and titlebar behavior, GPUI shell context |
| `test_desktop_integration` | Synthetic ACP stdio handshake, streaming shell, approval lease payload, palette, model picker, shortcuts and menus |
| `test_icons` | SVG dimensions, stroke conventions, palette icon resolution |
| `test_fonts` | Embedded TTF registration, SFNT structure, and OS/2 weight classes |

## Headless GPUI Testing

Acceptance tests use GPUI's `TestAppContext` and `VisualTestContext` with test support enabled:

- synthetic duplex ACP pipes replace the real Python subprocess;
- `NoopTextSystem` supplies deterministic text measurement without a GPU;
- `MotionSystem::tick` advances springs without real frame callbacks;
- fixture events exercise state transitions and rendering structures deterministically.

This makes protocol and UI-state regressions testable in CI without a display server. It does not validate Metal output, native window chrome, font rasterization, animation smoothness, or assistive technology.

## Continuous Integration

`.github/workflows/ci.yml` runs on pushes and pull requests to `master` using `macos-latest`:

1. Check out Hex-App.
2. Check out `Stewy8506/Hex-Agent` at `main` into the sibling `Harness` directory.
3. Install the stable Rust toolchain.
4. Run `cargo build -p hex-desktop`.
5. Run `cargo test -p hex-desktop`.

CI covers the macOS build, the shared `hex-protocol` dependency, unit tests, and headless GPUI acceptance tests.

## Manual Verification

The following require a native run and are not established by CI:

- interactive Metal rendering, high-DPI layout, native titlebar and window behavior;
- real Python ACP startup, provider errors, streaming, cancellation, and reconnect;
- project registration/switching/removal;
- Extensions manager layout, Discover search/pagination, local and remote installation, update/reapproval, project locking, candidate approval, enable/disable/uninstall, health/details, and real OS-keychain prompts;
- Teams peer connection, approvals, handoff, task queue, replication flush, and vault transfer;
- keyboard-only navigation and screen-reader behavior;
- reduced-motion settings on each supported operating system;
- Windows and Linux builds, which currently have no CI job.

When reporting verification, distinguish automated results from native visual QA. Do not claim a screen or animation was visually verified unless it was observed in the running application.
