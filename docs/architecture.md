# Architecture

Hex Desktop (`hex-desktop`) is a native GPUI application and a thin client of the HEX Agent Python runtime. Rendering uses the platform GPU API—Metal on macOS—without Electron, Chromium, a DOM, or an embedded JavaScript runtime.

## 1. Repository and Process Boundary

The desktop and engine are separate repositories:

```text
Development/
├── Harness/                     # HEX Agent
│   ├── crates/hex-protocol/     # Shared Rust ACP contract
│   └── harness_core/            # Python ACP server and agent runtime
└── Hex-App/                     # This repository
    ├── apps/
    │   ├── desktop/             # This crate (hex-desktop)
    │   │   ├── src/
    │   │   ├── tests/
    │   │   └── assets/
    │   ├── mobile/              # Reserved for the mobile surface
    │   └── web/                 # Reserved for the web surface
    ├── docs/
    └── .github/workflows/
```

`apps/desktop/Cargo.toml` and `crates/hex-harness/Cargo.toml` use the vendored `crates/hex-protocol` crate so clean clones build hermetically without a sibling checkout. At runtime, `AcpBridge::connect_auto()` starts `<python> -m harness_core.client.cli acp` over stdio. Repository and interpreter discovery are documented in [ACP Integration](acp-integration.md).

The desktop does not execute agent tools, own the Teams replication protocol, or persist provider-key values. Those responsibilities remain in Harness and on enrolled peer devices.

## 2. Runtime Topology

```text
main.rs
  │  Font and asset registration, logging, application initialization
  ▼
ChatView (apps/desktop/src/chat/mod.rs)
  ├── Cross-session shell
  │     ├── SidebarView and SessionListView
  │     ├── Registered-project navigation
  │     ├── ActiveMessageFeed and PromptComposer
  │     ├── TeamsWorkspace destination
  │     └── ActiveModal and priority queue
  ├── Per-session state
  │     └── Drafts, feed, attachments, model, scroll position
  ├── MotionSystem
  │     └── Per-window on_next_frame ticks while springs are active
  ├── DesktopPreferences
  │     └── Atomic preferences.json persistence
  └── AcpBridge
        ├── Outbound typed JSON-RPC requests
        └── Inbound AcpEventBus drained on 16ms UI ticks
```

### Threading Model

| Thread | Owns | Notes |
| :--- | :--- | :--- |
| GPUI main | Rendering, input, focus, motion, modal arbitration, UI state | `ChatView`, shell components, spring frame stepping |
| Tokio background | ACP subprocess I/O, request/response futures, reconnect supervision, background metadata work | Multiple async tasks share the bridge and event bus |

Inbound events enter an unbounded lossless bus. The UI pump coalesces adjacent token and thought deltas per session so bursty streaming does not trigger a render for every chunk.

## 3. Core Modules

| Module | Responsibility |
| :--- | :--- |
| `main.rs` | Binary entrypoint, asset registration, logging, app initialization |
| `lib.rs` | Crate root and public exports used by acceptance tests |
| `chat.rs` | Root entity, ACP event pump, session lifecycle, project and command dispatch, cross-session transitions |
| `acp_bridge.rs` | Supervised stdio transport, typed RPC wrappers, notification mapping, canonical recovery |
| `preferences.rs` | Atomic non-secret UI preference store and legacy motion migration |
| `shortcuts.rs` | GPUI actions, customizable shortcut registry, OS/text-editing conflict checks |
| `menu.rs` | Native macOS menu bar |
| `platform.rs` | macOS titlebar drag integration |
| `theme.rs` | Theme presets, density scales, typography, contrast helpers |
| `fonts.rs` | Compile-time font embedding and text-system registration |
| `window.rs` | Default and minimum window bounds, titlebar and background configuration |

## 4. UI Modules

| Module | Responsibility |
| :--- | :--- |
| `ui/shell.rs` | Responsive shell, header geometry, modal priority arbitration |
| `ui/home.rs` | Home destination and recent-session presentation |
| `ui/sidebar.rs` | Registered projects, expandable groups, live session state, Teams entry, account footer |
| `ui/session_list.rs` | Session rows, timestamps, sorting, search-related presentation |
| `ui/composer.rs` | Prompt editing, attachments, model controls, context presentation |
| `ui/model_pill.rs` | Model selector and send/stop control |
| `ui/feed.rs` | Bottom-anchored conversation feed and entrance choreography |
| `ui/message/` | User/assistant messages, Markdown, actions, changes disclosure |
| `ui/markdown.rs` | Block and inline Markdown parsing with safe link handling |
| `ui/diff_view.rs` | Inline unified diff presentation |
| `ui/tool_card.rs` | Tool status, duration, parameters, output, and disclosure state |
| `ui/reasoning.rs` | Reasoning disclosure and elapsed-time presentation |
| `ui/token_gauge.rs` | Token/context formatting and gauge helpers |
| `ui/payload.rs` | Bounded scrollable payload viewers |
| `ui/pill.rs` | Shared pill and icon-button primitives |
| `ui/teams.rs` | Live Teams workspace, action dispatch, task queue, vault controls, peer activity |
| `ui/right_sidebar.rs` | Context rail: context usage, environment, worktrees, processes, subagents, artifacts |
| `workbench.rs` + `chat/workbench.rs` | Right workbench dock: Files / Terminal / Browser / Mobile tabs, persisted resize, surface backends |
| `terminal.rs` | Local PTY shell session and ANSI screen parsing |
| `browser_host.rs` | Platform webview host behind a `BrowserHost` trait (macOS `WKWebView`; graceful fallback elsewhere) |

Notebooks, Automations, and Extensions remain separate destinations. The workbench covers Files, Terminal, and Browser; Mobile is listed but disabled until an emulator backend exists.

## 5. Motion Engine

`apps/desktop/src/ui/motion/` contains:

| Module | Responsibility |
| :--- | :--- |
| `mod.rs` | Public exports |
| `presets.rs` | `SpringPreset`, `SMOOTH`, `SNAPPY`, `BOUNCY`, analytic easing |
| `spring.rs` | Position/velocity state, retarget, handoff, snap, settle detection |
| `system.rs` | Global registry, `SpringKey`, lazy per-window frame driver, deterministic test ticks |
| `interaction.rs` | `RevealMotion` and `ControlMotion` helpers |
| `lerp.rs` | Scalar, pixel, and shortest-hue color interpolation |
| `reduced.rs` | Motion preferences, spatial/opacity policy, OS probes, 180ms reduced fade |
| `ambient.rs` | Deterministic breathe, pulse, blink, and spinner functions |

The scheduler runs only while at least one spring in a window is unsettled. Retargeting preserves position and velocity. See [Motion Architecture](motion-architecture.md).

## 6. Modal Suite

`ActiveModal` covers approval, command palette, model picker, cloud account/devices, session actions, session search, settings, and About. Approval requests take priority over secondary dialogs.

| Module | Responsibility |
| :--- | :--- |
| `modals/mod.rs` | Modal state, scrim/container, shared press feedback |
| `modals/approval.rs` | Risk-gated decision UI and optional lease selection |
| `modals/palette.rs` | Fuzzy command/settings/session search |
| `modals/model_picker.rs` | Provider-grouped live model catalog |
| `modals/settings/` | Runtime and local preference editors + descriptors |
| `modals/account.rs` | Cloud authentication and device revocation |
| `modals/session_actions.rs` | Rename, pin, archive, delete, and search |
| `modals/text_input.rs` | Shared grapheme-aware input and button helpers |

## 7. Assets

### Fonts

UI text uses the system font, SF Pro, on macOS and the embedded Inter on Windows and Linux (SF Pro may not be shipped off Apple platforms); Fragment Mono is the embedded code font. Inter and Fragment Mono are SIL OFL and embedded at compile time. Font tests validate the embedded SFNT data and weight classes used by platform text systems.

### Icons

Bundled icons are 16×16 stroke SVGs using `currentColor`. Some assets are retained for future or derived surfaces; an asset's presence does not imply a visible product destination.

## 8. Projects, Teams, and Secrets

Project navigation calls `project/list`, `project/add`, `project/switch`, and `project/remove`. Removal unregisters a project without deleting its files.

The Teams workspace dispatches typed runtime actions for lifecycle, status, peers, scopes, notes, contracts, queries, task offers/claims, approvals, handoff, replication flushing, conflicts, and the provider-key vault. Peer networking and verified replication happen in Harness; the backend authorizes membership, roles, and manual handoff. See [Teams Architecture](teams-architecture.md).

Provider credentials are write-only across ACP. The runtime stores provider-key values in the OS keychain and transfers them directly between authenticated enrolled peers over E2EE. Desktop preferences, ACP responses, backend databases, telemetry, logs, and support archives do not contain those values.

## 9. Platform Support and Verification

| Platform | Implementation status | Verification |
| :--- | :--- | :--- |
| macOS | Primary: Metal, native titlebar/menu integration, reduced-motion probe | Automated build/tests in macOS CI; native visual QA remains manual |
| Windows | Platform hooks for preferences, shortcut hints, DirectWrite-related font metadata, and reduced motion | No current CI job or completed native verification claim |
| Linux | XDG preference path support | No current CI job or completed native verification claim |

CI runs on pushes and pull requests to `master`, checks out Hex-App and the sibling Harness repository, then builds and tests `hex-desktop` on `macos-latest`. See [Testing and Verification](testing.md).
