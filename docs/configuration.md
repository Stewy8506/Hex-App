# Configuration

> Everything you can customize in Hex Desktop — from themes to shortcuts to environment variables.

---

## Overview

Hex Desktop splits configuration cleanly into two layers:

| Layer | Storage | Managed By |
|:---|:---|:---|
| **Local desktop preferences** | `preferences.json` on disk | `DesktopPreferences` (`apps/desktop/src/preferences.rs`) |
| **Runtime/agent settings** | HEX Agent backend | ACP `config/get` + `config/set` |

Changes to local preferences apply immediately. Runtime settings are applied through ACP without restarting the desktop; project or session changes may reconnect or replace the active runtime context.

---

## 1. Local Preferences

### File Location

| OS | Path |
|:---|:---|
| **macOS** | `~/Library/Application Support/hex-desktop/preferences.json` |
| **Windows** | `%APPDATA%/hex-desktop/preferences.json` |
| **Linux** | `$XDG_CONFIG_HOME/hex-desktop/preferences.json` *(fallback: `~/.config/hex-desktop/`)* |

### Schema

```json
{
  "sidebar_collapsed": false,
  "motion": "system",
  "theme": "hermes",
  "density": "comfortable",
  "keybindings": {},
  "approval_badges": true,
  "update_badges": true,
  "update_banners": true,
  "update_channel": "stable",
  "telemetry_opt_in": false,
  "team_id": "",
  "project_session_id": "",
  "active_workspace": "",
  "recent_projects": []
}
```

> [!IMPORTANT]
> **No secrets in preferences.** Provider API keys, cloud credentials, and vault values are never stored in `preferences.json`. Provider values are handled by the runtime's OS-keychain vault and transferred peer-to-peer over E2EE; ACP responses expose metadata rather than key values. Modal drafts clear submitted provider secrets.

**Write safety:** Preferences are written via atomic temp-file rename (`preferences.json.tmp` → `preferences.json`), preventing corruption on crash.

**Backward compatibility:** Legacy `"reduce_motion": true|false|null` entries auto-migrate to `"motion": "reduced"|"full"|"system"`.

**Explicitly unbound shortcuts:** Storing `""` for a shortcut ID inside `"keybindings"` disables that shortcut while preserving other custom overrides.

**Update channel:** `"update_channel"` accepts `"stable"` (default), `"beta"`, or `"nightly"` and is sent with every `cloud/update/check` request. The desktop app only checks and displays verified plans; applying a plan requires `hex update`.

**Telemetry opt-in:** `"telemetry_opt_in"` defaults to `false`. When enabled, the desktop app records operational events (`cold_start` with `duration_ms`, `client_health` with `duration_ms`, `count`, and `success`) through `cloud/telemetry/record`. Prompts, responses, code, and file paths are never included.

---

## 2. Themes

| Preset | Canvas | Surface | Accent | Feel |
|:---|:---|:---|:---|:---|
| **Hermes** *(default)* | `#141414` | `#171717` | `#7aa7ff` | Focused, professional |
| **Midnight** | `#10141c` | `#161b26` | `#8ab4ff` | Deep navy, late-night |
| **Mono** | `#111111` | `#181818` | `#d4d4d4` | Minimal, distraction-free |

All theme palettes are verified against WCAG contrast requirements in automated tests.

---

## 3. Interface Density

| Mode | Scale | Effect |
|:---|:---:|:---|
| **Comfortable** *(default)* | 1.00× | Standard padding and row spacing |
| **Compact** | 0.82× | Tighter spacing via `HermesTheme::space` — font sizes unchanged |

---

## 4. Motion Preference

| Value | Behavior |
|:---|:---|
| **`system`** *(default)* | Follows OS reduced-motion setting |
| **`reduced`** | Snaps spatial springs, limits opacity fades to 180ms, disables ambient loops |
| **`full`** | All spring physics and ambient animations, regardless of OS setting |

OS detection: `NSWorkspace.accessibilityDisplayShouldReduceMotion` on macOS, `SPI_GETCLIENTAREAANIMATION` on Windows.

---

## 5. Settings Panel (⌘,)

Settings open as a floating panel over the workspace: page navigation on the left, the active page's cards in one scrolling column on the right, and a header with the breadcrumb, **Restore defaults** (resets the page's device settings), and close. Changes save automatically; Esc, the close button, or a click outside the panel closes it. Search (`/`) covers every page, with results grouped by page.

The panel organizes **27 sections** (cards) across 13 pages, with **76 setting descriptors**, all searchable via the Command Palette (⌘K):

| Page | Cards | Backend | Key Settings |
|:---|:---|:---|:---|
| **General** | Interface · Updates · Privacy | Local prefs + ACP | Motion, sidebar state, update channel, telemetry opt-in |
| **Appearance** | Theme · Text & layout | Local prefs | Theme, follow agent palette, density, text size, monospace |
| **Models** | Default model · Reasoning · Context window | ACP config + local prefs | Cloud provider, model ID, local model, reasoning effort, profile, compressor mode, gauge thresholds |
| **Keybindings** | Shortcuts | Local prefs | Shortcut capture with conflict detection |
| **Notifications** | In-app · Webhooks | Local + ACP | Badge/banner toggles, Telegram/Discord webhooks |
| **Agents** | Backends · Defaults per agent · Capabilities | Local + discovery | Active harness, per-harness model/mode defaults, rescan, capability matrix |
| **Providers** | Connections | ACP providers | Write-only API key entry, custom endpoints |
| **Tools & skills** | Extensions · Tool approvals · Skills | ACP tools API + commands | Extensions, per-tool policy (allow / ask / deny), skill toggles |
| **Behaviour** | Runs · Web | ACP config | Max turns (1–1000), auto-reflect, web search provider |
| **Sessions** | Sessions · Retention | Action + ACP config | Session management, TTLs, auto-vacuum |
| **Maintenance** | Storage · Cleanup · Danger zone | Maintenance API | Disk usage, cleanup preview, prune and clean artifacts |
| **HEX Cloud** | Account | ACP config | Base URL, account & devices |
| **About** | HEX Desktop | Local | Version, config file, workspace, data directory |

> [!NOTE]
> Backend `config/set` requests include the loaded `revision` token. Concurrent edits trigger an explicit conflict notice instead of silently overwriting.

---

## 6. Keyboard Shortcuts

### Customizable Shortcuts

| Setting Key | Action | Default (macOS) |
|:---|:---|:---|
| `desktop.keybind.command_palette` | Command Palette | `⌘K` |
| `desktop.keybind.new_chat` | New Chat | `⌘N` |
| `desktop.keybind.submit_prompt` | Submit Prompt | `⌘Enter` |
| `desktop.keybind.toggle_sidebar` | Toggle Sidebar | `⌘B` |
| `desktop.keybind.open_settings` | Open Settings | `⌘,` |
| `desktop.keybind.close_window` | Close Window | `⇧⌘W` / `Alt+F4` |
| `desktop.keybind.quit` | Quit App | `⌘Q` *(macOS only)* |
| `desktop.keybind.hide` | Hide App | `⌘H` *(macOS only)* |

### Rebinding Rules

Shortcut capture enforces `validate_keybinding` so the following cannot be rebound:

- Modifier-only keystrokes
- Duplicate desktop bindings
- Reserved OS chords (`⌘C`, `⌘V`, `⌘X`, `⌘A`, `⌘Z`, `⇧⌘Z`)
- Reserved text-editing chords (`⌘←/→/↑/↓`, `Escape`)

### Context-Specific Controls

| Context | Controls |
|:---|:---|
| **Tabs** | `⌘T` new tab, `⌘W` close tab (or window on last tab), `Ctrl+Tab` / `Ctrl+Shift+Tab` cycle tabs |
| **Composer** | `Enter` submit, `Shift+Enter` newline, `⌘Enter` submit through the customizable submit binding |
| **Tool Approval** | `y`/`1` Once, `a`/`2` Session, `n`/`3` Deny, `l` toggle lease, `Enter` confirm, `Esc` deny |
| **Settings & Pickers** | Arrow/Tab navigation, section switching |

---

## 7. Environment Variables

| Variable | Purpose | Read By |
|:---|:---|:---|
| `HEX_REPO_ROOT` | Explicit path to sibling `Harness` checkout | `hex-protocol` |
| `HEX_PYTHON_BIN` | Explicit Python interpreter for ACP server | `hex-protocol` |
| `VIRTUAL_ENV` | Active virtualenv directory | `hex-protocol` |
| `DEVELOPER_DIR` | Xcode developer directory for Metal shaders when `xcode-select` points at CommandLineTools | Cargo / `scripts/bundle-macos.sh` |
