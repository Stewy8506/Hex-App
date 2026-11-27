# `Hex-App` Architecture (`hex-desktop`)

`hex-desktop` is a standalone Rust crate (Edition `2021`, `version = "0.1.0"`) providing a native GPU-accelerated desktop workbench for HEX Agent using Zed's **GPUI (`0.2.2`)** framework. It has no Electron or Chromium runtime and communicates with the HEX Python agent engine over the Agent Client Protocol (ACP) JSON-RPC 2.0 wire contract.

---

## 1. Sibling Repository Boundary

`Hex-App` contains only the desktop cockpit and path-depends on `hex-protocol` from a sibling [`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent) (`Harness`) checkout:

```text
Development/
├── Harness/                         # Stewy8506/Hex-Agent (Python engine, ACP server, hex-tui)
│   └── crates/hex-protocol/         # Compile-time path dependency (Cargo.toml)
└── Hex-App/                         # This repository (hex-desktop GPUI cockpit)
    ├── .cargo/config.toml           # Local DEVELOPER_DIR for Metal shader compilation
    ├── .github/workflows/ci.yml     # macOS CI checking out both repositories
    ├── assets/                      # Bundled TTF brand fonts (4) and stroke SVG icons (30)
    ├── docs/                        # Technical documentation
    ├── src/                         # Application modules (44 Rust source files)
    └── tests/                       # Integration and GPUI acceptance suites (7 binaries)
```

*   **Compile-time boundary:** `Cargo.toml` declares `hex-protocol = { path = "../Harness/crates/hex-protocol" }`.
*   **Runtime boundary:** `AcpBridge::connect_auto()` (`src/acp_bridge.rs`) delegates to `AcpClient::spawn_acp_server`, which locates the `Harness` checkout and spawns `<python> -m harness_core.client.cli acp` over stdio. See [ACP Integration](acp-integration.md) for interpreter discovery and environment overrides.

---

## 2. Runtime Data & Control Flow

```text
main.rs (FsAssets, StderrLogger)
  └─► chat::init_app + chat::open_chat_window
        │  loads DesktopPreferences, HermesTheme, MotionSystem, menus, shortcuts
        ▼
      ChatView (src/chat.rs — GPUI Entity + EntityInputHandler)
        ├── Cross-session shell: AppShell (src/ui/shell.rs)
        │     ├── SidebarView (src/ui/sidebar.rs) + SessionListView
        │     ├── ActiveMessageFeed / PromptComposer
        │     └── ActiveModal + modal_queue (priority-ordered overlays)
        ├── Per-session state: drafts, feeds, attachments, active model, scroll state
        ├── Motion engine: MotionSystem global (src/ui/motion/system.rs)
        │     └── targeted Window::on_next_frame ticks (zero idle loop when settled)
        ├── Local settings: DesktopPreferences (src/preferences.rs) ◄─► preferences.json
        └── Async transport: AcpBridge (src/acp_bridge.rs, Tokio multi-thread runtime)
              ├── Outbound JSON-RPC requests ──► hex-protocol::AcpClient ──► Python ACP child (stdio)
              └── Inbound notifications ──► AcpEventBus (unbounded lossless mpsc) ──► 16ms UI pump
```

### Threading & Event Model
- **GPUI main thread (`ChatView`):** Owns view rendering, text input (`EntityInputHandler`), keybindings, focus handles, `MotionSystem` frame stepping, and modal priority queuing.
- **Tokio background runtime (`app_runtime()`):** Runs `AcpBridge` subprocess stdio I/O, JSON-RPC request/response futures, exponential-backoff reconnection, background git branch probing (`git rev-parse --abbrev-ref HEAD`), and bounded background title hydration (concurrency `4`).
- **Coalesced UI delivery:** Inbound `AcpEvent` notifications stream into `AcpEventBus` without dropping messages and are drained on 16ms UI ticks (`AcpEvent::coalesce` merges adjacent `TokenChunk` and `ThoughtChunk` deltas per session).

---

## 3. Module Architecture (`src/`)

### Application Core

| Module | Responsibility |
| :--- | :--- |
| `src/main.rs` | Binary entrypoint: installs `StderrLogger` (`Warn`+), registers `FsAssets` from `CARGO_MANIFEST_DIR/assets`, runs `init_app`, and opens `ChatView`. |
| `src/lib.rs` | Crate root (`#![recursion_limit = "1024"]`), exposing all modules and public symbols for integration tests and embedding. |
| `src/chat.rs` | Root `ChatView` entity, `init_app`, `open_chat_window`, `EntityInputHandler` (multiline editor, IME, selection, undo/redo), 16ms ACP event pump, session lifecycle/crossfades, transcript export (`.hex/exports/`), and full layout rendering. |
| `src/acp_bridge.rs` | Async JSON-RPC 2.0 wrapper (`AcpBridge`, `AcpEvent`, `AcpEventBus`), notification dispatch, paged canonical recovery, and reconnect supervision. |
| `src/preferences.rs` | Atomic `DesktopPreferences` JSON store (`preferences.json`) and legacy `reduce_motion` migration. |
| `src/shortcuts.rs` | GPUI action declarations (`declare_actions!`), `ShortcutId` registry (`8` customizable actions), keystroke validation, OS/text-edit conflict protection, and `desktop_keybindings`. |
| `src/menu.rs` | Native macOS menu hierarchy (`HEX Desktop`, `File`, `Edit`, `View`). |
| `src/platform.rs` | Native titlebar drag strip (`titlebar_drag_region`) delegating to AppKit `NSWindow::performWindowDragWithEvent` on macOS. |
| `src/theme.rs` | `ThemePreset` (`Hermes`, `Midnight`, `Mono`), `InterfaceDensity` (`Comfortable`, `Compact`), `HermesTheme`, `MockupTypeScale`, `TypographyTokens`, and WCAG luminance/contrast helpers. |
| `src/fonts.rs` | Compile-time `include_bytes!` font embedding (`ApfelGrotezk` `400`/`700`, `GeistMono` `400`/`500`) and GPUI text-system registration. |
| `src/window.rs` | `WindowConfig` (`1440×900` default, `900×600` minimum, `(14.0, 16.0)` traffic-light offset, transparent titlebar, opaque canvas). |

### UI Components (`src/ui/`)

| Module | Responsibility |
| :--- | :--- |
| `src/ui/mod.rs` | UI module exports and `icon_svg(name, size)` helper (`#9a9a9a` default tint). |
| `src/ui/shell.rs` | `AppShell` cross-session state container, header geometry constants (`HEADER_HEIGHT = 60.0`, `TRAFFIC_LIGHT_GUTTER = 80.0`), and `modal_queue` priority arbitration. |
| `src/ui/home.rs` | Home screen wordmark (`ASCII_LOGO` with `SMOOTH` spring rise) and `ContinueRow` recent session cards. |
| `src/ui/sidebar.rs` | Collapsible navigation sidebar (`296px`, `260px` compact below `1100px` viewport width), pinned-first sessions, `ARCHIVED` fold, `Needs you` approval counter, and account footer. |
| `src/ui/session_list.rs` | `SessionItem` model, date grouping (`Today`, `Yesterday`, `Previous 7 Days`, `Older`), relative timestamps, pinning/archiving sort order, and live search filtering. |
| `src/ui/composer.rs` | Glow-haloed composer card (`glow_card`), `PromptComposer` buffer state, attachment chip layout, and `context_bar` gauge wrapper. |
| `src/ui/model_pill.rs` | `ModelSelectorPill`, provider indicator color mapping (`provider_dot_color`), and circular `SendButton` (Send/Stop toggle). |
| `src/ui/pill.rs` | Shared `.pill` (`mockup_pill`, `mockup_pill_chevron`) and `32×32` icon button (`mockup_icon_button`) primitives. |
| `src/ui/feed.rs` | Bottom-anchored virtualized `ListState` conversation feed, `28px` top gradient fade, message entrance animations, and in-feed `ApprovalCard` (`Needs you` → `Approved`/`Denied`). |
| `src/ui/message.rs` | `UserMessageCard`, `AssistantMessageView` (Markdown rendering, `Copy`/`Retry`, token count badge, `RevealMotion`-animated `"Changes"` fold). |
| `src/ui/markdown.rs` | Custom block and inline Markdown parser (`parse_markdown`, `parse_inline`) supporting headings, nested blockquotes, ordered/unordered lists, fenced code blocks, 2D-scrollable tables, horizontal rules, and `http://`/`https://` link validation (`safe_link_url`). |
| `src/ui/diff_view.rs` | Single-gutter inline diff cards (`+` / `−` `U+2212` prefixes, sage/rose tints) and patch copy support. |
| `src/ui/tool_card.rs` | `ToolCallCard` with tool-type icons, `ToolStatus` (`Running` braille spinner, `Success` sage check, `Failed` rose cross), elapsed duration, `RevealMotion`-animated `Parameters`/`Output` folds, and embedded `DiffView`. |
| `src/ui/reasoning.rs` | `ThinkingDisclosure` (`<think>` fold) with live elapsed timer (`"Thinking..."` → `"Thought briefly"` / `"Thought for Ns"`) and rotated SVG chevron. |
| `src/ui/token_gauge.rs` | Context window formatting (`format_token_number`), warning thresholds (`GaugeThreshold`), ASCII progress bar, and `TokenGaugeWidget`. |
| `src/ui/payload.rs` | `ScrollablePayload` overflow helpers and bounded `400`-line / `24,000`-char (`280px` max height) scrollable viewers with copy buttons. |

### Motion Engine (`src/ui/motion/`)

See [Motion Architecture](motion-architecture.md) for the complete specification of `mod.rs`, `presets.rs`, `spring.rs`, `system.rs`, `lerp.rs`, `reduced.rs`, `interaction.rs`, and `ambient.rs`.

### Modal Suite (`src/ui/modals/`)

| Module | Responsibility |
| :--- | :--- |
| `src/ui/modals/mod.rs` | `ActiveModal` (8 active variants + `None`), `MODAL_SCRIM` (`#000000b3`), `render_modal_container`, `modal_press`, and `render_about`. |
| `src/ui/modals/approval.rs` | `ToolApprovalModal` with `R3`/`R4` risk badge, scrollable parameters, 3-way choice (`Once`, `Session`, `Deny`), and 15-minute (`900s`) lease toggle. |
| `src/ui/modals/palette.rs` | `CommandPaletteModal` (`⌘K`) with fuzzy subsequence matching over core actions, all `39` `SETTING_DESCRIPTORS`, and active sessions. |
| `src/ui/modals/model_picker.rs` | `ModelPickerModal` consuming live `session/models`, grouped by provider with virtualized `UniformList` and `Local`/`Cloud` badges. |
| `src/ui/modals/account.rs` | `AccountModal` supporting cloud login, registration, enrolled device listing (`host-eligible`/`member`, `trusted`/`revoked`), and device revocation. |
| `src/ui/modals/session_actions.rs` | `SessionActionModal` (Rename, Pin/Unpin, Archive/Unarchive, Delete confirmation) and `SessionSearchModal`. |
| `src/ui/modals/settings.rs` | `SettingsModal` (`⌘,`) spanning `14` sections (`SettingsSection::ALL`) and `39` descriptors across runtime config, local preferences, keybinding capture, tool policies, skills, providers, and GC dry-run preview. |
| `src/ui/modals/text_input.rs` | Grapheme-accurate modal text editing helpers (`TextUnit`, selection, cursor motion) and shared `ButtonTone` button builder. |

---

## 4. Assets (`assets/`)

- **Fonts (`assets/fonts/`):** 4 static TTF binaries (`ApfelGrotezk-Regular.ttf`, `ApfelGrotezk-Bold.ttf`, `GeistMono-Regular.ttf`, `GeistMono-Medium.ttf`) embedded at compile time (`src/fonts.rs`) so Windows DirectWrite and macOS CoreText behave consistently.
- **Icons (`assets/icons/`):** 30 `16×16` stroke SVG files (`stroke="currentColor"`, `stroke-width="1.3"`). Five icons (`extensions.svg`, `mic.svg`, `terminal.svg`, `thumbs-down.svg`, `thumbs-up.svg`) are bundled on disk for planned surfaces and currently unreferenced in `src/`.

---

## 5. Platform Coverage & Intentionally Hidden Surfaces

- **Primary target:** macOS (Metal rendering via GPUI, transparent titlebar with `(14.0, 16.0)` traffic lights and `80px` gutter, AppKit `NSWindow` drag, `NSWorkspace` reduced-motion query, native macOS menus).
- **Cross-platform hooks in place (not exercised in macOS-only CI):** Windows DirectWrite static TTF validation, `user32` `SPI_GETCLIENTAREAANIMATION` reduced-motion query, `%APPDATA%` preference storage, `ctrl K` sidebar hint, and Linux `XDG_CONFIG_HOME` preference storage.
- **Intentionally hidden surfaces:** Secondary workspace switcher tabs (`Files`, `Browser`, `Terminal`), sidebar feature links (`Files`, `Extensions`, `Notebooks`, `Automations`, `Team`, `Design`), composer `Auto`/`Mic` controls, and the Teams v2 UI remain hidden until backed by live runtime handlers.
