<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/Stewy8506/Hex-App/master/apps/desktop/assets/icons/bolt.svg">
    <img alt="Hex" src="https://raw.githubusercontent.com/Stewy8506/Hex-App/master/apps/desktop/assets/icons/bolt.svg" width="48">
  </picture>
</p>

# Hex Desktop

Native GPU-accelerated desktop client for [HEX Agent](https://github.com/Stewy8506/Hex-Agent), built in Rust with [GPUI](https://www.gpui.rs/). It uses the platform renderer directly—Metal on macOS—with no Electron, Chromium, DOM, or JavaScript runtime.

Hex Desktop is a native cockpit for the Python agent runtime. The two communicate over the typed Agent Client Protocol (ACP), a JSON-RPC 2.0 contract carried over stdio.

## Quick Start

### Prerequisites

| Requirement | Details |
| :--- | :--- |
| Rust | Stable toolchain, Edition 2021 |
| macOS + Xcode | Full Xcode with the Metal shader toolchain (`xcrun metal`) |
| Python 3.10+ | HEX Agent runtime |

### Setup

```bash
git clone https://github.com/Stewy8506/Hex-App.git Hex-App
cd Hex-App
./scripts/run-desktop.sh
```

The launcher auto-detects an installed Xcode when `xcode-select` points at
Command Line Tools, which do not include the Metal shader compiler. If you
prefer plain Cargo, select Xcode once with
`sudo xcode-select -s /Applications/Xcode.app`, or export
`DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer` before running
`cargo run -p hex-desktop`.

Building `hex-desktop` is self-contained (via `crates/hex-protocol`). To run an agent session against a local HEX runtime checkout, clone sibling [Hex-Agent](https://github.com/Stewy8506/Hex-Agent) at `../Harness` (or set `HEX_REPO_ROOT=/path/to/Harness` / `HEX_PYTHON_BIN=/path/to/python`):

```bash
git clone https://github.com/Stewy8506/Hex-Agent.git Harness
cd Harness && python3 -m venv .venv && source .venv/bin/activate && pip install -e ".[full]"
```

Release macOS `.app` and `.dmg` bundles can be created locally with `./scripts/bundle-macos.sh` or via the tagged `Release macOS Bundle` GitHub workflow.

## Features

### Conversation and Streaming

- Lossless inbound ACP events with 16ms UI coalescing for token and thought deltas.
- Rich Markdown with headings, lists, blockquotes, fenced code, tables, and sanitized links.
- Display and inline math (`$...$`, `$$...$$`) rendered through a built-in TeX subset; unsupported commands stay legible as text.
- Mermaid `graph`/`flowchart` diagrams rendered as a compact laid-out tree; other Mermaid diagrams fall back to the source block.
- Collapsible reasoning with live elapsed time.
- Tool execution cards with status, duration, expandable input/output, and unified diffs.
- File attachments through native dialogs or drag-and-drop; PDF attachments open in the OS default viewer.
- Copy and Open actions on fenced code snippets, plus selectable math and diagram labels.
- Canonical final-turn recovery and paged session history after reconnect.
- Markdown transcript export to `.hex/exports/`.

### Sessions and Projects

- Create, resume, rename, pin, archive, search, and delete sessions.
- Durable titles, per-session drafts, attachments, model selection, and scroll state.
- Registered-project listing, creation, switching, and removal through ACP.
- Responsive project-grouped sidebar with live running and approval indicators.

### Planning and Clarification

- Live Plan / Agent / Code controls in the composer, command palette, and `/plan`, `/agent`, `/code`, and `/mode` slash commands.
- `Shift+Tab` cycles Plan → Agent → Code → Plan while the composer is focused.
- New, reloaded, and restarted sessions default to Agent; switching between cached sessions preserves each live session's mode.
- Session-scoped todo snapshots and blocking clarification cards, including option selection, freeform answers, and Skip.
- Durable `.hex/plans/*.md` artifact cards with Copy, Open, Implement Plan, and Refine Plan actions.
- Plan mode is read-only in the runtime except for plan artifacts and planning checklists; Implement Plan waits for a successful Agent-mode switch before submitting.

### Approvals and Security

- Risk-graded approval dialogs with exact tool parameters and commands.
- Priority queuing so approvals cannot be shadowed by secondary modals.
- Optional approval leases; the runtime validates the requested TTL and binds allow-again grants to the exact invocation.
- Link sanitization that rejects `javascript:`, `file:`, and custom URI schemes.
- Write-only provider credential entry. Secrets never enter `preferences.json`, ACP responses, logs, or the backend database.
- Device-to-device provider-key vault transfers, with values stored only in the OS keychain.

### Customization and Motion

- Hermes, Midnight, and Mono themes with automated contrast assertions.
- Comfortable and Compact density modes that preserve font sizes.
- Searchable settings for models, sessions, cloud, tools, skills, providers, runtime, web search, learning, retention, appearance, motion, keyboard, and notifications.
- Rebindable desktop shortcuts with OS and text-editing conflict checks.
- Command Palette with fuzzy action, settings, and session search.
- Spring-based `SMOOTH`, `SNAPPY`, and `BOUNCY` presets with velocity-preserving retargeting and zero idle frame loops.
- OS-aware reduced motion with `System`, `Reduced`, and `Full` overrides.

### Teams and Cloud

- Live Teams runtime setup, roster, Coordinator state, peer activity, and transport selection.
- Advisory scope claims, blackboard notes, contract changes, peer queries, and conflict reporting.
- Signed remote approval decisions, explicit handoff, verified replication flushing, and disconnect/stop controls.
- Shared task offers and claims for distributing work across enrolled peers.
- Provider-key vault status, authenticated peer push/pull, and activation.
- Cloud account login/registration, enrolled-device management, revocation, and update checks.
- Update channel selection (`stable`, `beta`, `nightly`); the verified banner lists component versions and can re-check on demand. Applying updates still runs through `hex update`, since the backend exposes no download/apply endpoint to the desktop app.
- Opt-in operational telemetry (cold start, turn latency, success flags) through `cloud/telemetry/record`; prompts, responses, code, and paths are never sent.

Teams are peer-executed and Coordinator-sequenced. The backend remains authoritative for membership, role, and handoff authorization. See [Teams Architecture](docs/teams-architecture.md) for the delivered trust and replication model.

## Architecture

```text
Hex Desktop (Rust / GPUI)
  ChatView
  ├── AppShell, project navigator, session list
  ├── Feed, composer, planning cards, messages, tools, diffs
  ├── MotionSystem and reduced-motion policy
  ├── Modal queue and DesktopPreferences
  └── AcpBridge
        │ ACP JSON-RPC 2.0 over stdio
        ▼
HEX Agent (Python / Harness)
  Models, tools, skills, sessions, providers
  Cloud clients, personal sync, Teams runtime, key vault
```

| Layer | Technology | Responsibility |
| :--- | :--- | :--- |
| Rendering | GPUI / platform GPU API | UI tree, text shaping, layout, input |
| Typography | SF Pro (macOS) / Inter (Windows, Linux) + Fragment Mono | System font on macOS; Inter and Fragment Mono embedded (SIL OFL) |
| Motion | Custom spring engine | Interruptible springs, ambient loops, reduced motion |
| Transport | `hex-protocol` / Tokio | JSON-RPC, typed events, reconnect supervision |
| Local state | `DesktopPreferences` | Atomic non-secret UI preference persistence |
| Runtime | HEX Agent | Agent execution, persistence, cloud, sync, Teams, vault |

See [Architecture](docs/architecture.md) and [ACP Integration](docs/acp-integration.md) for module boundaries and transport details.

## Keyboard Shortcuts

| Shortcut | Action | Customizable |
| :--- | :--- | :---: |
| `⌘K` | Command Palette | Yes |
| `⌘N` | New chat | Yes |
| `⌘B` | Toggle sidebar | Yes |
| `⌘,` | Settings | Yes |
| `Enter` or `⌘Enter` | Submit prompt in the composer | `⌘Enter` binding is customizable |
| `Shift+Enter` | Insert a newline in the composer | Context binding |
| `Shift+Tab` | Cycle Plan → Agent → Code → Plan | Composer context binding |
| `⌘T` | New tab | Fixed |
| `⌘W` | Close active tab (closes window on last tab) | Fixed |
| `⇧⌘W` | Close window | Yes |
| `⌘H` | Hide app on macOS | Yes |
| `⌘Q` | Quit on macOS | Yes |
| `Esc` | Dismiss a modal or cancel a turn | Context action |

Approval controls: `y`/`1` approve once, `a`/`2` approve with an optional lease, `n`/`3` deny, `l` toggle the lease, `Enter` confirm, `Esc` deny.

## Testing

```bash
cargo test --workspace --locked
cargo test -p hex-desktop --lib
cargo test -p hex-desktop --tests
cargo clippy -p acp-client -p claude-client -p codex-client -p hex-harness --all-targets --locked -- -D warnings
cargo clippy -p hex-desktop --all-targets --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

The repository has unit tests beside implementation modules and GPUI acceptance suites under `apps/desktop/tests/`. CI builds and tests on macOS and compiles against the sibling Harness checkout. Automated tests do not establish native rendering quality; manual visual QA remains required.

See [Testing and Verification](docs/testing.md).

## Documentation

| Document | Description |
| :--- | :--- |
| [Architecture](docs/architecture.md) | System topology, module map, threading, assets, platform support |
| [Configuration](docs/configuration.md) | Preferences, settings, shortcuts, motion, environment variables |
| [ACP Integration](docs/acp-integration.md) | Startup, events, typed RPC surfaces, reconnect and recovery |
| [Motion Architecture](docs/motion-architecture.md) | Spring model, presets, scheduling, reduced motion, choreography |
| [Teams Architecture](docs/teams-architecture.md) | Delivered desktop/runtime/backend Teams architecture |
| [Testing](docs/testing.md) | Headless GPUI testing, CI, manual verification |
| [Accessibility](docs/ACCESSIBILITY.md) | Keyboard workflows, reduced motion, known limitations |
| [Security](SECURITY.md) | Credential, ACP, Teams, and local-storage boundaries |
| [Contributing](CONTRIBUTING.md) | Setup, conventions, and PR checklist |

## Delivery Status and Remaining Work

Delivered:

- ACP chat, lossless coalesced streaming, reasoning, tool diffs, approvals, attachments, and real token usage.
- Session lifecycle, search, paged history, durable titles, and registered-project navigation.
- Plan / Agent / Code controls, structured todos, blocking clarification, and durable plan artifact actions.
- Revision-checked settings, provider credentials/endpoints, tool policy, and cloud account controls.
- Teams, shared task queue, remote approvals, replication controls, and provider-key vault.
- AN1–AN4 motion and reduced-motion support.
- Workbench Files, Terminal, Browser, and Changes panes, alongside Notebooks, Extensions, and Cloud Tasks.

Remaining or deferred:

- Dedicated native verification on Windows and Linux hosts beyond CI cross-compilation checks.
- Manual native visual QA and assistive-technology validation.
- Screen-reader support across custom GPUI elements.
- Multilingual / i18n resource bundles (all shipped copy is currently English-only).
- The Mobile workbench pane, which is listed but disabled until the emulator backend lands.

## Repository Layout

```text
Hex-App/
├── apps/
│   ├── desktop/                # Native GPUI desktop app (hex-desktop)
│   │   ├── src/
│   │   │   ├── main.rs         # Binary entrypoint
│   │   │   ├── chat/           # ChatView, tabs, backend, and session modules
│   │   │   ├── acp_bridge.rs   # Supervised ACP transport
│   │   │   ├── ui/
│   │   │   │   ├── motion/     # Spring engine and interaction helpers
│   │   │   │   ├── modals/     # Approvals, settings, account, pickers
│   │   │   │   ├── teams.rs    # Live Teams workspace
│   │   │   │   ├── feed.rs     # Conversation feed
│   │   │   │   ├── planning.rs # Todos, clarification, and plan artifacts
│   │   │   │   ├── composer.rs # Prompt editor
│   │   │   │   ├── sidebar.rs  # Registered-project navigation
│   │   │   │   └── ...         # Messages, Markdown, diffs, tools
│   │   │   └── ...             # Theme, fonts, shortcuts, preferences
│   │   ├── tests/              # GPUI acceptance suites
│   │   └── assets/
│   │       ├── fonts/          # Embedded brand fonts
│   │       └── icons/          # Bundled SVG assets
│   ├── mobile/                 # Reserved for the mobile surface
│   └── web/                    # Reserved for the web surface
├── docs/                       # Technical documentation
└── .github/workflows/          # CI
```

## Contributing and License

Read [CONTRIBUTING.md](CONTRIBUTING.md) before submitting changes. Run the full test suite, Clippy, and documentation build, and report whether native UI verification was performed.

Hex Desktop is licensed under the [Apache License 2.0](LICENSE).
