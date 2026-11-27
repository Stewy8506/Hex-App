# `hex-desktop` (`Hex-App`)

**Native GPU-accelerated desktop cockpit for HEX Agent — built in Rust with Zed's [GPUI](https://www.gpui.rs/) (`0.2.2`), `hex-protocol`, embedded brand typography, and a two-tier spring-physics motion engine.**

`hex-desktop` (`version = "0.1.0"`, Rust Edition `2021`, Apache-2.0) provides an experimental native desktop workbench without Electron or Chromium, communicating with the autonomous HEX Python engine over the Agent Client Protocol (ACP) JSON-RPC 2.0 wire contract.

---

## Repository & Sibling Workspace Layout

This repository contains only the desktop application. It path-depends on `hex-protocol` from a sibling checkout of [`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent) (`Harness`) at compile time and launches that checkout's Python ACP server at runtime:

```text
Development/
├── Harness/                         # Stewy8506/Hex-Agent (Python engine, ACP server, hex-protocol, hex-tui)
│   └── crates/hex-protocol/
└── Hex-App/                         # This repository (hex-desktop GPUI cockpit)
    ├── .cargo/config.toml           # Local DEVELOPER_DIR override for Xcode Metal shaders
    ├── .github/workflows/ci.yml     # macOS CI workflow checking out both repositories
    ├── assets/                      # Embedded TTF brand fonts (4) and stroke SVGs (30)
    ├── docs/                        # Architecture, configuration, ACP, motion, teams, and testing docs
    ├── src/                         # Application source (44 .rs files)
    ├── tests/                       # 7 unit/integration/GPUI acceptance test binaries
    ├── ACCESSIBILITY.md             # Keyboard, reduced-motion, contrast, and GPUI limitations
    ├── CODE_OF_CONDUCT.md           # Contributor Covenant v2.1
    ├── CONTRIBUTING.md              # Setup, conventions, and verification guide
    ├── LICENSE                      # Apache License 2.0
    └── SECURITY.md                  # Vulnerability disclosure and client security boundaries
```

Keep `Harness` and `Hex-App` checked out as siblings. When using a custom runtime layout, set `HEX_REPO_ROOT=/path/to/Harness` (and optionally `HEX_PYTHON_BIN=/path/to/python`).

> **Project Status:** Distributed from source only (`cargo run -p hex-desktop`; there is no prebuilt release binary yet). Core chat, streaming, markdown/code/table rendering, `<think>` reasoning folds, inline tool diffs, tool cards, file attachments, live context gauge, session management (create/resume/rename/pin/archive/delete/search/title hydration), 14-section settings, themes & density presets, customizable shortcuts, model picker, tool approvals with 15-minute leases, and cloud account/device/update flows are live. Secondary feature panes (`Files`, `Browser`, `Terminal`, `Extensions`, `Notebooks`, `Automations`, `Team`, `Design`) are intentionally hidden until backed by live runtime handlers.

---

## Quick Start

### Prerequisites
- **Rust & Cargo:** Stable Rust toolchain (Edition `2021`).
- **macOS & Xcode Metal Toolchain:** Full Xcode (`xcrun metal`) for compiling GPUI Metal shaders. Note that `.cargo/config.toml` sets `DEVELOPER_DIR = "/Applications/Xcode-beta.app/Contents/Developer"`; if using standard Xcode, pass or export `DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer`.
- **Sibling `Harness` Python Runtime:** Python 3.10+ environment in `../Harness/.venv` (or `HEX_PYTHON_BIN` / `VIRTUAL_ENV`) with `harness_core` installed (`python -m pip install -e ".[full]"` inside `Harness`).

### Clone & Run

```bash
git clone https://github.com/Stewy8506/Hex-Agent.git Harness
git clone https://github.com/Stewy8506/Hex-App.git Hex-App
cd Hex-App

# Launch the desktop cockpit (spawns the ACP engine from ../Harness)
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer cargo run -p hex-desktop
```

---

## Architecture Overview

- **Rendering & Window (`src/window.rs`, `src/theme.rs`, `src/fonts.rs`, `src/platform.rs`):**
  - GPUI `0.2.2` opaque canvas (`WindowBackgroundAppearance::Opaque`), default `1440×900` bounds (min `900×600`), transparent titlebar with `(14.0, 16.0)` macOS traffic-light placement, `80px` gutter, and native AppKit window dragging (`NSWindow::performWindowDragWithEvent`).
  - Three `ThemePreset`s (`Hermes` `#141414` / `#7aa7ff`, `Midnight` `#10141c` / `#8ab4ff`, `Mono` `#111111` / `#d4d4d4`) and two `InterfaceDensity` scales (`Comfortable` `1.0×`, `Compact` `0.82×`), verified with WCAG contrast checks.
  - Embedded static **Apfel Grotezk** (`400`, `700`) and **Geist Mono** (`400`, `500`) TTF fonts (`src/fonts.rs`) plus `30` `16×16` stroke SVG icons (`assets/icons/`, `stroke="currentColor"`, `1.3px` stroke width).
- **Two-Tier Spring & Ambient Motion Engine (`src/ui/motion/`):**
  - **Tier 1 (`MotionSystem`):** Per-window symplectic Euler spring simulator (`SMOOTH` `0.45s / ζ=1.0`, `SNAPPY` `0.18s / ζ=1.0`, `BOUNCY` `0.45s / bounce 0.30`) with mid-flight velocity preservation and targeted `Window::on_next_frame` scheduling (zero idle frame loop when settled).
  - **Tier 2 (`ambient.rs`):** Deterministic loops (`breathe_opacity` 5s, `pulse_opacity` 2s, `spinner_frame` 0.9s braille, `blink_visible` 1.1s).
  - **Reduced Motion (`reduced.rs`):** Probes `NSWorkspace.accessibilityDisplayShouldReduceMotion` (macOS) and `SPI_GETCLIENTAREAANIMATION` (Windows), combined with the live in-app `MotionPreference` override (`System`, `Reduced`, `Full`) — snapping spatial springs and capping opacity fades at `180ms` (`REDUCED_OPACITY_FADE`).
- **ACP Transport (`src/acp_bridge.rs`):**
  - Spawns `<python> -m harness_core.client.cli acp` over stdio (`connect_auto()`; ambient Unix sockets are never auto-adopted), drains a lossless `AcpEventBus` across 16ms delta-coalescing ticks, supervises disconnects with exponential backoff (`500ms` → `30s`), and recovers active sessions via paged `session/load` / `session/historyContent`.

See [docs/architecture.md](docs/architecture.md) for the full module map and data-flow diagram, and [docs/motion-architecture.md](docs/motion-architecture.md) for the motion engine specification.

---

## Crate Dependencies (`Cargo.toml`)

| Crate | Version / Spec | Purpose |
| :--- | :--- | :--- |
| `gpui` | `0.2.2` (+ `test-support` dev) | GPU-accelerated UI tree, input handling, text shaping, layout, and headless GPUI tests |
| `hex-protocol` | `../Harness/crates/hex-protocol` | Async JSON-RPC 2.0 ACP client, wire models, unified diff parser, and Python child discovery |
| `tokio` | `1.0` (`full`) | Background multi-thread runtime for ACP stdio I/O, reconnects, git probes, and title hydration |
| `serde` / `serde_json` | `1.0` | Protocol payload, config, and `preferences.json` serialization |
| `rfd` | `0.15` | Native OS file picker dialog for composer attachments |
| `chrono` | `0.4` (`clock`, `std`) | Relative session timestamps and transcript export stamps |
| `unicode-segmentation` | `1.10` | Grapheme-accurate multiline editor cursor and selection |
| `anyhow` / `futures` / `log` | `1.0` / `0.3` / `0.4` | Error propagation, async streams, and `StderrLogger` diagnostics |
| `objc2` / `objc2-app-kit` (macOS) | `0.6` / `0.3.2` | Native `NSWindow` titlebar drag (`platform.rs`) and `NSWorkspace` reduced-motion query (`reduced.rs`) |
| `tempfile` (dev) | `3.8` | Temporary directory fixtures in preferences and chat integration tests |

---

## Implemented Surfaces & Features

### Live Surfaces
1. **Home / Start Screen (`src/ui/home.rs`, `src/chat.rs`):** Top bar with sidebar toggle, live ACP status pill (`"{provider} · {state}"`), Command Palette search trigger, Bell badge (with pending approval/update indicators), Settings trigger, spring-animated `HEX` block wordmark, glowing composer card, and `"Continue"` recent-session list.
2. **Conversation Feed & Turn Fidelity (`src/ui/feed.rs`, `message.rs`, `markdown.rs`, `reasoning.rs`, `diff_view.rs`, `tool_card.rs`):**
   - Bottom-anchored virtualized feed with `28px` top canvas fade and smooth two-layer session crossfades.
   - Block & inline Markdown (headings, lists, nested blockquotes, 2D-scrollable tables, fenced code blocks bounded at `400` lines / `24,000` chars with Copy, and `http://`/`https://`-sanitized links).
   - Live `<think>` `ThinkingDisclosure` with elapsed timer and rotated SVG caret; `ToolCallCard` with braille/check/cross status, latency, `Parameters`/`Output` folds, embedded single-gutter diffs (`+` / `−` `U+2212`), and `"Changes"` turn summary; in-feed `ApprovalCard`; Copy, Retry, token usage badge, and Markdown transcript export (`<workspace>/.hex/exports/<session>-<stamp>.md`).
3. **Multiline Composer & Context Gauge (`src/ui/composer.rs`, `model_pill.rs`, `token_gauge.rs`):** Custom `EntityInputHandler` editor (`1–8` lines, IME marked text, mouse drag selection, 100-step grouped undo/redo, clipboard isolation), `rfd` attachment chips, circular Send/Stop button, `ModelSelectorPill`, and live `TokenGaugeWidget` driven by `TurnUsage`.
4. **Collapsible Sidebar & Session Management (`src/ui/sidebar.rs`, `session_list.rs`, `modals/session_actions.rs`):** `296px` sidebar (`260px` below `1100px` viewport width), pinned-first sessions, `ARCHIVED` fold, `Needs you` row, Account footer, per-session preserved drafts/attachments/models, and bounded background title hydration (concurrency `4`).
5. **Modal Suite & Priority Queue (`src/ui/modals/*`, `src/ui/shell.rs`):** `AppShell::modal_queue` arbitrates 8 active `ActiveModal` overlays so secondary dialogs never shadow unresolved tool approvals:
   - **Tool Approval (`approval.rs`):** `R3`/`R4` risk badge, scrollable command/arguments, 3-way decision (`Once`, `Session`, `Deny`), and optional 15-minute lease (`leaseTtlSeconds: 900`).
   - **Command Palette (`⌘K`, `palette.rs`):** Fuzzy subsequence search across core actions, all `39` `SETTING_DESCRIPTORS`, and live sessions.
   - **Model Picker (`model_picker.rs`):** Virtualized catalog from `session/models` grouped by provider with `Local`/`Cloud` badges.
   - **Settings (`⌘,`, `settings.rs`):** **14 sections** (`Models`, `Sessions`, `Cloud`, `Tools`, `Skills`, `Providers`, `Runtime`, `Web search`, `Learning`, `Retention`, `Appearance`, `Motion & display`, `Keyboard`, `Notifications`) spanning ACP `config/get`+`config/set` (with revision conflict protection), live `tools/policy/get|set`, `/skills` & `/skill`, write-only provider credentials/endpoints, `maintenance/gcPreview`, and local `DesktopPreferences`.
   - **Account (`account.rs`):** Sign in, register, inspect enrolled devices, revoke devices, sign out, and handle live `cloud/event` updates and signed update banners (`cloud/update/check`).
   - **Session Actions / Search (`session_actions.rs`)** & **About (`modals/mod.rs`)**.

### Intentionally Omitted / Unwired Paths
- **Hidden feature views:** `Files`, `Browser`, `Terminal`, `Extensions`, `Notebooks`, `Automations`, `Team`, and `Design` views (plus composer `Auto`/`Mic` controls) are omitted from navigation until backed by runtime handlers; five placeholder SVGs (`extensions`, `mic`, `terminal`, `thumbs-down`, `thumbs-up`) remain bundled in `assets/icons/`.
- **Unwired bridge / palette stubs:** `AcpBridge::cloud_config_evaluate` and `AcpBridge::connect_socket` are not invoked by `ChatView`, and `PaletteAction::Custom(label)` reports `"{label} is not available in the desktop yet."`.

---

## Configuration & Shortcuts

- **Local Preferences (`src/preferences.rs`):** Stored atomically in `preferences.json` (`~/Library/Application Support/hex-desktop/preferences.json` on macOS, `%APPDATA%/hex-desktop/preferences.json` on Windows, `$XDG_CONFIG_HOME/hex-desktop/preferences.json` on Linux). See [docs/configuration.md](docs/configuration.md) for schema, themes, density, and environment variables.
- **Default Global & Menu Shortcuts (`src/shortcuts.rs`, `src/menu.rs`):**

| Shortcut | Action | Customizable in Settings -> Keyboard |
| :--- | :--- | :---: |
| `⌘K` | Toggle Command Palette | Yes |
| `⌘N` | Start new chat session | Yes |
| `⌘B` | Toggle sidebar | Yes |
| `⌘,` | Open Settings modal | Yes |
| `⌘Enter` | Submit prompt | Yes |
| `⌘W` / `⌘H` / `⌘Q` | Close Window / Hide / Quit (`H`/`Q` macOS only) | Yes |
| `Esc` | Dismiss active modal or cancel running turn | Fixed |
| `⌘Z` / `⇧⌘Z` | Undo / Redo | Fixed |
| `⌘X` / `⌘C` / `⌘V` / `⌘A` | Cut / Copy / Paste / Select All | Fixed |

Context-specific controls (`Enter` / `Shift+Enter` in Composer; `y`/`1`, `a`/`2`, `n`/`3`, `l` in Tool Approval; arrow/Tab navigation in Settings & Pickers) are detailed in [docs/configuration.md](docs/configuration.md).

---

## Building, Testing & Documentation

Run all commands from the `Hex-App` repository root (with `../Harness` present at the sibling path):

```bash
# Type-check and lint
cargo check -p hex-desktop
cargo clippy -p hex-desktop --all-targets

# Build API documentation
cargo doc -p hex-desktop --no-deps

# Run all 302 tests (228 unit + 74 integration/GPUI tests)
cargo test -p hex-desktop

# Run unit tests or integration tests separately
cargo test -p hex-desktop --lib
cargo test -p hex-desktop --tests
```

See [docs/testing.md](docs/testing.md) for the breakdown of all 7 test binaries (`tests/*.rs`) and CI details (`.github/workflows/ci.yml`).

---

## Documentation & Policies

- [Documentation Index](docs/README.md) — [Architecture](docs/architecture.md) · [Configuration](docs/configuration.md) · [ACP Integration](docs/acp-integration.md) · [Motion Architecture](docs/motion-architecture.md) · [Teams Architecture (Proposed)](docs/teams-architecture.md) · [Testing](docs/testing.md)
- [CONTRIBUTING.md](CONTRIBUTING.md) · [SECURITY.md](SECURITY.md) · [ACCESSIBILITY.md](ACCESSIBILITY.md) · [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) · [LICENSE](LICENSE)
