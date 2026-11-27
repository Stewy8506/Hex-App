# Configuration & Preferences

`hex-desktop` splits configuration cleanly into **local desktop preferences** (stored on the user's machine in `preferences.json`) and **runtime/agent settings** (read and written over ACP against the HEX Python backend).

---

## 1. Local Desktop Preferences (`preferences.json`)

Managed by `DesktopPreferences` (`src/preferences.rs`), local preferences are stored as formatted JSON using atomic write-and-rename (`preferences.json.tmp` → `preferences.json`) and applied immediately on save without restarting the window.

### File Paths by OS

| OS | Location |
| :--- | :--- |
| **macOS** | `$HOME/Library/Application Support/hex-desktop/preferences.json` |
| **Windows** | `%APPDATA%/hex-desktop/preferences.json` |
| **Linux / POSIX** | `$XDG_CONFIG_HOME/hex-desktop/preferences.json` (fallback: `$HOME/.config/hex-desktop/preferences.json`) |

### Schema & Defaults

```json
{
  "sidebar_collapsed": false,
  "motion": "system",
  "theme": "hermes",
  "density": "comfortable",
  "keybindings": {},
  "approval_badges": true,
  "update_badges": true,
  "update_banners": true
}
```

*   **Backward-compatible migration:** Legacy `"reduce_motion": true | false | null` entries automatically migrate to `"motion": "reduced" | "full" | "system"`.
*   **Explicitly unbound shortcuts:** Storing `""` (empty string) for an action ID inside `"keybindings"` disables that shortcut while preserving any custom overrides for other actions.
*   **No secrets on disk:** Provider API keys and cloud auth tokens are never stored in `preferences.json`.

---

## 2. Themes, Density & Motion Policy

### Theme Presets (`ThemePreset` in `src/theme.rs`)

| Preset ID | Name | Canvas / Surface / Accent |
| :--- | :--- | :--- |
| `hermes` *(default)* | Hermes | `#141414` canvas, `#171717` surface, `#7aa7ff` electric blue accent |
| `midnight` | Midnight | `#10141c` canvas, `#161b26` surface, `#8ab4ff` accent |
| `mono` | Mono | `#111111` canvas, `#181818` surface, `#d4d4d4` grayscale accent |

### Interface Density (`InterfaceDensity` in `src/theme.rs`)

| Density ID | Scale Factor | Effect |
| :--- | :---: | :--- |
| `comfortable` *(default)* | `1.00×` | Standard mockup padding and row spacing |
| `compact` | `0.82×` | Tighter padding and spacing via `HermesTheme::space` without shrinking font sizes |

### Motion Preference (`MotionPreference` in `src/ui/motion/reduced.rs`)

| Value | Behavior |
| :--- | :--- |
| `system` *(default)* | Follows OS reduced-motion setting (`NSWorkspace` on macOS, `SPI_GETCLIENTAREAANIMATION` on Windows) |
| `reduced` | Snaps spatial springs (`MotionKind::Spatial`), limits opacity fades to `180ms`, disables ambient loops |
| `full` | Enables all Tier 1 spring physics and Tier 2 ambient animations regardless of OS setting |

---

## 3. Settings Modal (`⌘,`) — 14 Sections

`SettingsModal` (`src/ui/modals/settings.rs`) organizes **14 sections** (`SettingsSection::ALL`) and **39 descriptors** (`SETTING_DESCRIPTORS`), also indexed directly in the Command Palette (`⌘K`):

| # | Section | Backing Mechanism | Controls & Keys |
|---:|---|---|---|
| 1 | **Models** (`models`) | ACP `config/get` + `config/set` + Action | `model.cloudProvider`, `model.cloudModelId`, `model.localModelId`, `model.reasoningEffort`, `model.profile`, `model.compressorMode`, `model.cloudBaseUrl`, plus **Choose a model** action |
| 2 | **Sessions** (`sessions`) | Action | Opens `SessionSearchModal` to search, resume, rename, pin, archive, or delete sessions |
| 3 | **Cloud** (`cloud`) | ACP `config/get` + `config/set` + Action | `cloud.baseUrl`, plus **Account & devices** action (`AccountModal`) |
| 4 | **Tools** (`tools`) | ACP `tools/policy/get` + `tools/policy/set` (fallback `tools/list`) | Live tool inventory, risk class, and per-tool `allow` / `ask` / `deny` policy (revision-checked) |
| 5 | **Skills** (`skills`) | ACP `session/command` (`/skills`, `/skill`) | Registered skill inventory and enable/disable toggles (requires an active or known session) |
| 6 | **Providers** (`providers`) | ACP `providers/list`, `providers/credential/{set,delete}`, `providers/endpoint/set` | Write-only API credential entry/removal and custom endpoint URLs |
| 7 | **Runtime** (`runtime`) | ACP `config/get` + `config/set` | `runtime.maxTurns` (`1..=1000`) |
| 8 | **Web search** (`web_search`) | ACP `config/get` + `config/set` | `webSearch.provider` (`auto`, `duckduckgo`, `tavily`, `brave`) |
| 9 | **Learning** (`learning`) | ACP `config/get` + `config/set` | `learning.autoReflect` (`cloud_only`, `idle`, `off`) |
| 10 | **Retention** (`retention`) | ACP `config/get` + `config/set` + `maintenance/gcPreview` | `retention.workspaceTtl`, `retention.casTtl`, `retention.autoVacuum`, plus dry-run **Preview cleanup sweep** |
| 11 | **Appearance** (`appearance`) | Local `preferences.json` | `desktop.theme`, `desktop.density` |
| 12 | **Motion & display** (`motion_display`) | Local `preferences.json` | `desktop.motion`, `desktop.sidebar` (`expanded` / `collapsed`) |
| 13 | **Keyboard** (`keyboard`) | Local `preferences.json` | Keybind capture for up to 8 `ShortcutId` actions (`Esc` cancels, `Delete` unbinds, `Cmd/Ctrl+R` resets) |
| 14 | **Notifications** (`notifications`) | Local `preferences.json` + ACP `config/get`/`set` | Local `desktop.notifications.{approval_badges,update_badges,update_banners}`; backend `notifications.approvals` and `notifications.alerts` webhooks |

Backend `config/set` requests include the loaded `revision` token so concurrent backend edits trigger an explicit conflict notice instead of silently overwriting values.

---

## 4. Customizable Shortcuts (`src/shortcuts.rs`)

Eight actions are user-rebindable under `Settings -> Keyboard`:

| Setting Key | Action | Default (macOS) | Availability |
|---|---|---|---|
| `desktop.keybind.command_palette` | Command Palette | `cmd-k` | All platforms |
| `desktop.keybind.new_chat` | New Chat | `cmd-n` | All platforms |
| `desktop.keybind.submit_prompt` | Submit Prompt | `cmd-enter` | All platforms |
| `desktop.keybind.toggle_sidebar` | Toggle Sidebar | `cmd-b` | All platforms |
| `desktop.keybind.open_settings` | Open Settings | `cmd-,` | All platforms |
| `desktop.keybind.close_window` | Close Window | `cmd-w` (`alt-f4` non-macOS) | All platforms |
| `desktop.keybind.quit` | Quit App | `cmd-q` | macOS only |
| `desktop.keybind.hide` | Hide App | `cmd-h` | macOS only |

Rebinding enforces `validate_keybinding` (`src/shortcuts.rs`) so modifier-only strokes, duplicate desktop bindings, and reserved OS/text-editing chords (`cmd-c`, `cmd-v`, `cmd-x`, `cmd-a`, `cmd-z`, `shift-cmd-z`, `cmd-left`/`right`/`up`/`down`, `escape`, etc.) cannot hijack editing inputs.

---

## 5. Environment Variables

| Variable | Purpose | Defined / Read By |
| :--- | :--- | :--- |
| `HEX_REPO_ROOT` | Explicit path to the sibling `Harness` (`Hex-Agent`) checkout if not adjacent to `Hex-App` | `hex-protocol` (`client.rs`) |
| `HEX_PYTHON_BIN` | Explicit Python interpreter executable for spawning `harness_core.client.cli acp` | `hex-protocol` (`client.rs`) |
| `VIRTUAL_ENV` | Active virtualenv directory checked after `HEX_PYTHON_BIN` | `hex-protocol` (`client.rs`) |
| `DEVELOPER_DIR` | Xcode developer directory used for Metal shader compilation (`.cargo/config.toml` defaults to `/Applications/Xcode-beta.app/Contents/Developer`) | Cargo / `.cargo/config.toml` |
