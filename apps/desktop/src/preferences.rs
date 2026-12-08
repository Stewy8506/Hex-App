//! Local desktop preferences persisted to `preferences.json`.
//!
//! Stores non-secret UI settings (theme, density, motion policy, sidebar state,
//! custom keybindings, and badge/banner toggles) atomically across macOS,
//! Windows, and Linux/POSIX using write-and-rename and migrating legacy
//! `reduce_motion` boolean entries.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::theme::{InterfaceDensity, InterfaceTextSize, ThemePreset};
use crate::ui::modals::ModelEntry;
use crate::ui::motion::MotionPreference;

/// Current `preferences.json` schema revision.
pub const PREFERENCES_SCHEMA_VERSION: u32 = 1;

fn default_preferences_version() -> u32 {
    PREFERENCES_SCHEMA_VERSION
}

fn default_true() -> bool {
    true
}

/// Default share of the context window where the gauge turns amber.
pub const DEFAULT_CONTEXT_WARNING_PERCENT: u8 = 70;
/// Default share of the context window where the gauge turns rose.
pub const DEFAULT_CONTEXT_CRITICAL_PERCENT: u8 = 90;
/// Token window assumed when the runtime does not report one.
pub const DEFAULT_CONTEXT_LIMIT_TOKENS: u64 = 128_000;

/// Persisted desktop window geometry in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedWindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Persisted workspace tab entry restored on next launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SavedTab {
    Session { session_id: String },
    NewTab { harness_id: String },
}

/// Per-backend defaults applied when a session starts on that harness.
///
/// An empty value means "let the agent decide"; the adapter receives the value
/// as the `NewSession` model/mode, and each backend maps it to its own knob
/// (ACP session mode, Codex approval policy, …).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarnessDefaults {
    /// Model id handed to the adapter for new sessions.
    pub model: Option<String>,
    /// Mode id (Agent mode or approval policy) for new sessions.
    pub mode: Option<String>,
    /// Reasoning effort for new sessions, for agents that take one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// A browser tab of the workbench, reopened on the next launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedBrowserTab {
    pub url: String,
    pub title: String,
    /// Page zoom in percent.
    pub zoom: u16,
}

impl Default for SavedBrowserTab {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: String::new(),
            zoom: 100,
        }
    }
}

/// Workbench layout kept across launches: its surfaces and browser tabs,
/// maximized mode, and the Files tree's width and expanded folders.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedWorkbench {
    /// Surface shown last: `files`, `terminal` or `browser`.
    pub surface: Option<String>,
    pub files_open: bool,
    pub terminal_open: bool,
    pub maximized: bool,
    pub browser_tabs: Vec<SavedBrowserTab>,
    pub browser_active: usize,
    pub tree_width: Option<u32>,
    pub tree_hidden: bool,
    pub wrap: bool,
    /// Expanded folders, per workspace path.
    pub expanded: BTreeMap<String, Vec<String>>,
}

/// Local user preferences persisted outside the HEX runtime config.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopPreferences {
    /// Schema revision for explicit forward migrations.
    #[serde(default = "default_preferences_version")]
    pub version: u32,
    /// Whether the left navigation sidebar starts collapsed.
    pub sidebar_collapsed: bool,
    /// Optional user-resized sidebar width in logical pixels.
    pub sidebar_width: Option<u32>,
    /// Whether the right session-context sidebar starts collapsed.
    pub right_sidebar_collapsed: bool,
    /// Optional user-resized right sidebar width in logical pixels.
    pub right_sidebar_width: Option<u32>,
    /// Optional user-resized docked Changes panel width in logical pixels.
    pub changes_panel_width: Option<u32>,
    /// Optional user-resized workbench panel width in logical pixels.
    pub workbench_width: Option<u32>,
    /// Workbench panel share of the window width after a resize, per mille.
    /// Supersedes `workbench_width`, which did not scale with the window.
    pub workbench_share: Option<u32>,
    /// Render code surfaces in the mono stack (`false` uses the sans stack).
    pub monospace_code: bool,
    /// Keep the docked Changes panel open when it would otherwise dismiss.
    pub changes_panel_pinned: bool,
    /// Show the docked Changes panel collapsed to its header.
    pub changes_panel_collapsed: bool,
    /// Motion level plus whether the OS reduce-motion setting caps it.
    /// Legacy `reduce_motion` booleans and `system`/`reduced`/`full` strings
    /// migrate on read.
    #[serde(default, alias = "reduce_motion")]
    pub motion: MotionPreference,
    /// Selected color palette preset (`hermes`, `midnight`, or `mono`).
    pub theme: ThemePreset,
    /// Allow the active coding agent harness (e.g. Claude, Codex, Gemini) to
    /// override or accent the workspace palette (`true` by default).
    #[serde(default = "default_true")]
    pub follow_agent_palette: bool,
    /// Selected spacing scale (`comfortable` or `compact`).
    pub density: InterfaceDensity,
    /// Selected interface text size (`standard`, `large`, or `extra_large`).
    pub text_size: InterfaceTextSize,
    /// Per-action shortcut overrides keyed by [`crate::shortcuts::ShortcutId::id`];
    /// an empty string explicitly unbinds the action.
    pub keybindings: BTreeMap<String, String>,
    /// Whether pending approval counts appear on the header bell and sidebar.
    pub approval_badges: bool,
    /// Whether available updates increment the header notification badge.
    pub update_badges: bool,
    /// Whether optional cloud update banners render above the active pane.
    pub update_banners: bool,
    /// Signed release channel checked for updates (`stable`, `beta`, or `nightly`).
    pub update_channel: String,
    /// Opt-in to anonymous operational telemetry (latency, cold starts, tool failures).
    pub telemetry_opt_in: bool,
    /// Last selected Teams team identifier.
    pub team_id: String,
    /// Last selected Teams project session identifier.
    pub project_session_id: String,
    /// Last active HEX project workspace path on disk.
    pub active_workspace: String,
    /// Harness instance new sessions are created on (`hex` by default).
    pub harness_instance: String,
    /// Per-backend model/mode defaults keyed by harness instance id.
    pub harness_defaults: BTreeMap<String, HarnessDefaults>,
    /// Last applied ACP session config option values (config_id -> value), persisted across restart.
    #[serde(default)]
    pub acp_config_options: BTreeMap<String, String>,
    /// Recently opened HEX project workspace paths (most recent first).
    pub recent_projects: Vec<String>,
    /// Last active session per workspace/worktree path, restored on project switch.
    pub workspace_last_session: BTreeMap<String, String>,
    /// Starred/favorite model identifiers pinned to the top of the model selector.
    pub favorite_models: Vec<String>,
    /// Last verified model catalog persisted across launches for instant popover open.
    pub cached_models: Vec<ModelEntry>,
    /// Share of the context window where the gauge and rail turn amber.
    pub context_warning_percent: u8,
    /// Share of the context window where the gauge turns rose and a notice fires.
    pub context_critical_percent: u8,
    /// Token window used when the runtime reports no context limit.
    pub context_limit_tokens: u64,
    /// Last saved main window bounds (validated against active display on relaunch).
    pub window_bounds: Option<SavedWindowBounds>,
    /// Open workspace tabs saved across launches.
    pub open_tabs: Vec<SavedTab>,
    /// Index of the active tab within `open_tabs`.
    pub active_tab: usize,
    /// Workbench surfaces, tabs and layout.
    pub workbench: SavedWorkbench,
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            version: PREFERENCES_SCHEMA_VERSION,
            sidebar_collapsed: false,
            sidebar_width: None,
            right_sidebar_collapsed: false,
            right_sidebar_width: None,
            changes_panel_width: None,
            workbench_width: None,
            workbench_share: None,
            monospace_code: true,
            changes_panel_pinned: false,
            changes_panel_collapsed: false,
            motion: MotionPreference::default(),
            theme: ThemePreset::default(),
            follow_agent_palette: true,
            density: InterfaceDensity::default(),
            text_size: InterfaceTextSize::default(),
            keybindings: BTreeMap::new(),
            approval_badges: true,
            update_badges: true,
            update_banners: true,
            update_channel: "stable".to_string(),
            telemetry_opt_in: false,
            team_id: String::new(),
            project_session_id: String::new(),
            active_workspace: String::new(),
            harness_instance: "hex".to_string(),
            harness_defaults: BTreeMap::new(),
            acp_config_options: BTreeMap::new(),
            recent_projects: Vec::new(),
            workspace_last_session: BTreeMap::new(),
            favorite_models: Vec::new(),
            cached_models: Vec::new(),
            context_warning_percent: DEFAULT_CONTEXT_WARNING_PERCENT,
            context_critical_percent: DEFAULT_CONTEXT_CRITICAL_PERCENT,
            context_limit_tokens: DEFAULT_CONTEXT_LIMIT_TOKENS,
            window_bounds: None,
            open_tabs: Vec::new(),
            active_tab: 0,
            workbench: SavedWorkbench::default(),
        }
    }
}

/// Resolve the startup workspace directory without blindly latching onto an
/// uninitialized source repository root like `Hex-App`.
///
/// Order:
/// 1. Explicit CLI path argument (if it is an existing directory).
/// 2. Last `preferences.active_workspace` (if it still exists on disk).
/// 3. Current working directory **only if** it is an initialized HEX project
///    (`<cwd>/.hex/config.yaml` exists).
/// 4. `None` — let the ACP bridge spawn in `Harness` and fetch registered
///    projects from `project/list`.
pub fn resolve_startup_workspace(
    cli_arg: Option<PathBuf>,
    cwd: Option<PathBuf>,
    preferences: &DesktopPreferences,
) -> Option<PathBuf> {
    if let Some(arg) = cli_arg.filter(|p| p.is_dir()) {
        return Some(arg);
    }
    if !preferences.active_workspace.trim().is_empty() {
        let saved = PathBuf::from(preferences.active_workspace.trim());
        if saved.is_dir() {
            return Some(saved);
        }
    }
    if let Some(dir) = cwd {
        if dir.join(".hex").join("config.yaml").is_file() {
            return Some(dir);
        }
    }
    None
}

impl DesktopPreferences {
    /// Sanitized `(warning, critical)` gauge thresholds. Warning stays inside
    /// 50–95 and critical always sits at least one point above it.
    pub fn context_thresholds(&self) -> (u8, u8) {
        let warning = self.context_warning_percent.clamp(50, 95);
        let critical = self
            .context_critical_percent
            .clamp(warning.saturating_add(1), 100);
        (warning, critical)
    }

    /// Context-window denominator used when the runtime reports none. Values
    /// outside the settings UI's 8k–1m range fall back to the default, so a
    /// hand-edited `preferences.json` cannot shrink or balloon the gauge.
    pub fn context_limit(&self) -> usize {
        let tokens = usize::try_from(self.context_limit_tokens).unwrap_or(0);
        if tokens < 8_000 {
            DEFAULT_CONTEXT_LIMIT_TOKENS as usize
        } else {
            tokens.min(1_000_000)
        }
    }

    /// Loads preferences from `path`, renaming any unreadable file aside as
    /// `preferences.json.corrupt-<unix-seconds>` so the user's setup is never
    /// destroyed, and returning `(defaults, Some(notice))` for the caller to
    /// surface.
    pub fn load_or_recover_from(path: &Path) -> (Self, Option<String>) {
        match Self::read_from(path) {
            Ok(preferences) => (preferences, None),
            Err(error) => {
                let message = match backup_corrupt_preferences(path) {
                    Some(backup) => format!(
                        "Preferences file was unreadable and reset to defaults; backup kept at {}",
                        backup.display()
                    ),
                    None => {
                        format!("Preferences file was unreadable ({error}); using defaults")
                    }
                };
                (Self::default(), Some(message))
            }
        }
    }

    /// Loads preferences from the OS-specific `preferences.json` path, returning
    /// defaults plus an optional recovery notice if a corrupt file was backed up.
    pub fn load_with_notice() -> (Self, Option<String>) {
        let Some(path) = default_path() else {
            return (Self::default(), None);
        };
        Self::load_or_recover_from(&path)
    }

    /// Loads preferences from the OS-specific `preferences.json` path, returning defaults if absent.
    ///
    /// If the file exists but cannot be parsed, the original is renamed aside as
    /// `preferences.json.corrupt-<unix-seconds>` so the user's setup is never
    /// destroyed, and the error is returned for the caller to surface.
    pub fn load() -> Result<Self, String> {
        let Some(path) = default_path() else {
            return Ok(Self::default());
        };
        match Self::read_from(&path) {
            Ok(preferences) => Ok(preferences),
            Err(error) => match backup_corrupt_preferences(&path) {
                Some(backup) => Err(format!(
                    "{error}; the unreadable file was kept at {}",
                    backup.display()
                )),
                None => Err(error),
            },
        }
    }

    /// Saves preferences atomically to the OS-specific `preferences.json` path.
    pub fn save(&self) -> Result<(), String> {
        let path =
            default_path().ok_or_else(|| "desktop preferences path is unavailable".to_string())?;
        self.write_to(&path)
    }

    /// Applies explicit schema migrations after deserializing `preferences.json`.
    pub fn migrate(&mut self) {
        if self.version < PREFERENCES_SCHEMA_VERSION {
            if self.update_channel.trim().is_empty() {
                self.update_channel = "stable".to_string();
            }
            if self.harness_instance.trim().is_empty() {
                self.harness_instance = "hex".to_string();
            }
            self.version = PREFERENCES_SCHEMA_VERSION;
        }
    }

    /// Reads and parses preferences from `path`, falling back to defaults when missing.
    pub fn read_from(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(bytes) => {
                let mut prefs: Self = serde_json::from_slice(&bytes)
                    .map_err(|error| format!("could not parse {}: {error}", path.display()))?;
                prefs.migrate();
                Ok(prefs)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("could not read {}: {error}", path.display())),
        }
    }

    /// Serializes preferences as pretty JSON and writes atomically via the shared portable helper.
    pub fn write_to(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| format!("could not serialize desktop preferences: {error}"))?;
        hex_harness::atomic_write(path, &bytes)
            .map_err(|error| format!("could not save {}: {error}", path.display()))
    }
}

/// Renames an unreadable preferences file aside instead of letting the caller
/// overwrite it with defaults. Returns the backup path when the rename succeeds.
fn backup_corrupt_preferences(path: &Path) -> Option<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let file_name = path.file_name()?.to_string_lossy();
    let mut candidate = path.with_file_name(format!("{file_name}.corrupt-{stamp}"));
    let mut suffix = 1u32;
    while candidate.exists() {
        candidate = path.with_file_name(format!("{file_name}.corrupt-{stamp}-{suffix}"));
        suffix = suffix.saturating_add(1);
    }
    fs::rename(path, &candidate).ok()?;
    Some(candidate)
}

fn default_path() -> Option<PathBuf> {
    default_config_dir().map(|dir| dir.join("preferences.json"))
}

/// OS-specific `hex-desktop` configuration directory shared by preferences,
/// drafts, and other local desktop state files.
pub(crate) fn default_config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| home.join("Library/Application Support/hex-desktop"))
    }
    #[cfg(windows)]
    {
        env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|root| root.join("hex-desktop"))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .map(|root| root.join("hex-desktop"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::motion::MotionLevel;
    use core::prelude::v1::test;

    #[test]
    fn preferences_round_trip_and_create_parent_directories() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("nested/preferences.json");
        let preferences = DesktopPreferences {
            sidebar_collapsed: true,
            motion: MotionPreference::new(MotionLevel::Off, true),
            theme: ThemePreset::Midnight,
            density: InterfaceDensity::Compact,
            approval_badges: false,
            update_badges: false,
            update_banners: false,
            team_id: "team-alpha".into(),
            project_session_id: "project-alpha".into(),
            acp_config_options: BTreeMap::from([("model".into(), "gpt-5-mini".into())]),
            workspace_last_session: BTreeMap::from([(
                "/tmp/worktree-feature".into(),
                "ses_feature".into(),
            )]),
            workbench_width: Some(640),
            ..DesktopPreferences::default()
        };

        preferences.write_to(&path).expect("write preferences");
        assert_eq!(
            DesktopPreferences::read_from(&path).expect("read preferences"),
            preferences
        );
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn missing_preferences_use_defaults_and_invalid_json_is_reported() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("preferences.json");
        assert_eq!(
            DesktopPreferences::read_from(&path).expect("missing file"),
            DesktopPreferences::default()
        );

        fs::write(&path, b"not json").expect("write invalid preferences");
        let error = DesktopPreferences::read_from(&path).expect_err("invalid json");
        assert!(error.contains("could not parse"));
    }

    #[test]
    fn corrupt_preferences_are_backed_up_not_destroyed() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("preferences.json");
        let corrupt_bytes = b"{not valid json!!!";
        fs::write(&path, corrupt_bytes).expect("write corrupt preferences");

        let (prefs, notice) = DesktopPreferences::load_or_recover_from(&path);
        assert_eq!(prefs, DesktopPreferences::default());
        assert!(!path.exists(), "corrupt file should be moved aside");

        let notice = notice.expect("expected recovery notice");
        assert!(
            notice.contains("corrupt-"),
            "notice should cite backup: {notice}"
        );

        let backups: Vec<_> = fs::read_dir(directory.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("preferences.json.corrupt-"))
            })
            .collect();
        assert_eq!(backups.len(), 1, "expected one corrupt backup file");
        assert_eq!(
            fs::read(&backups[0]).expect("read backup"),
            corrupt_bytes,
            "backup must preserve original corrupt bytes"
        );

        // A second corrupt file in the same second gets a distinct suffix.
        fs::write(&path, b"{also corrupt").expect("write second corrupt file");
        let (_prefs, second_notice) = DesktopPreferences::load_or_recover_from(&path);
        assert!(second_notice.is_some());
        let backups: Vec<_> = fs::read_dir(directory.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("preferences.json.corrupt-"))
            })
            .collect();
        assert_eq!(backups.len(), 2, "second backup must not overwrite first");
    }

    #[test]
    fn legacy_reduced_motion_values_migrate_to_motion_preferences() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("preferences.json");
        for (legacy, expected) in [
            ("true", MotionPreference::new(MotionLevel::Off, true)),
            ("false", MotionPreference::new(MotionLevel::Full, false)),
            ("null", MotionPreference::default()),
            (
                r#""reduced""#,
                MotionPreference::new(MotionLevel::Off, true),
            ),
            (r#""full""#, MotionPreference::new(MotionLevel::Full, false)),
            (r#""system""#, MotionPreference::default()),
        ] {
            fs::write(&path, format!(r#"{{"reduce_motion":{legacy}}}"#).as_bytes())
                .expect("write legacy preferences");
            let preferences = DesktopPreferences::read_from(&path).expect("read preferences");
            assert_eq!(preferences.motion, expected);
        }
    }

    #[test]
    fn older_preferences_keep_new_fields_at_their_defaults() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("preferences.json");
        fs::write(&path, br#"{"sidebar_collapsed":true}"#).expect("write older preferences");

        let preferences = DesktopPreferences::read_from(&path).expect("read preferences");
        assert_eq!(preferences.version, PREFERENCES_SCHEMA_VERSION);
        assert!(preferences.sidebar_collapsed);
        assert_eq!(preferences.motion, MotionPreference::default());
        assert_eq!(preferences.theme, ThemePreset::Hermes);
        assert_eq!(preferences.density, InterfaceDensity::Comfortable);
        assert!(preferences.keybindings.is_empty());
        assert!(preferences.approval_badges);
        assert!(preferences.update_badges);
        assert!(preferences.update_banners);
        assert!(preferences.team_id.is_empty());
        assert!(preferences.project_session_id.is_empty());
        assert_eq!(
            preferences.context_warning_percent,
            DEFAULT_CONTEXT_WARNING_PERCENT
        );
        assert_eq!(
            preferences.context_critical_percent,
            DEFAULT_CONTEXT_CRITICAL_PERCENT
        );
        assert_eq!(
            preferences.context_limit_tokens,
            DEFAULT_CONTEXT_LIMIT_TOKENS
        );
    }

    #[test]
    fn context_budget_preferences_are_sanitized() {
        let preferences = DesktopPreferences {
            context_warning_percent: 96,
            context_critical_percent: 40,
            context_limit_tokens: 1_024,
            ..DesktopPreferences::default()
        };
        assert_eq!(preferences.context_thresholds(), (95, 96));
        assert_eq!(
            preferences.context_limit(),
            DEFAULT_CONTEXT_LIMIT_TOKENS as usize
        );

        let preferences = DesktopPreferences {
            context_warning_percent: 80,
            context_critical_percent: 95,
            context_limit_tokens: 200_000,
            ..DesktopPreferences::default()
        };
        assert_eq!(preferences.context_thresholds(), (80, 95));
        assert_eq!(preferences.context_limit(), 200_000);

        let preferences = DesktopPreferences {
            context_limit_tokens: 999_999_999,
            ..DesktopPreferences::default()
        };
        assert_eq!(preferences.context_limit(), 1_000_000);
    }

    #[test]
    fn keybinding_overrides_round_trip_including_explicitly_unbound_actions() {
        let directory = tempfile::tempdir().expect("temp directory");
        let path = directory.path().join("preferences.json");
        let preferences = DesktopPreferences {
            keybindings: BTreeMap::from([
                ("command_palette".to_string(), "cmd-alt-p".to_string()),
                ("toggle_sidebar".to_string(), String::new()),
            ]),
            ..DesktopPreferences::default()
        };

        preferences.write_to(&path).expect("write preferences");
        assert_eq!(
            DesktopPreferences::read_from(&path).expect("read preferences"),
            preferences
        );
    }

    #[test]
    fn startup_workspace_skips_uninitialized_repo_root() {
        let root = tempfile::tempdir().expect("temp root");
        let uninitialized = root.path().join("Hex-App");
        let harness = root.path().join("Harness");
        fs::create_dir_all(&uninitialized).unwrap();
        fs::create_dir_all(harness.join(".hex")).unwrap();
        fs::write(harness.join(".hex/config.yaml"), "name: Harness\n").unwrap();

        // Launching from uninitialized Hex-App with empty prefs returns None
        // so the app fetches registered projects from Harness instead.
        let prefs = DesktopPreferences::default();
        assert_eq!(
            resolve_startup_workspace(None, Some(uninitialized.clone()), &prefs),
            None
        );

        // Launching inside an initialized HEX project selects it directly.
        assert_eq!(
            resolve_startup_workspace(None, Some(harness.clone()), &prefs),
            Some(harness.clone())
        );

        // Saved active_workspace overrides uninitialized cwd.
        let saved_prefs = DesktopPreferences {
            active_workspace: harness.to_string_lossy().to_string(),
            ..DesktopPreferences::default()
        };
        assert_eq!(
            resolve_startup_workspace(None, Some(uninitialized.clone()), &saved_prefs),
            Some(harness.clone())
        );

        // Explicit CLI argument overrides everything.
        assert_eq!(
            resolve_startup_workspace(Some(uninitialized.clone()), Some(harness), &saved_prefs),
            Some(uninitialized)
        );
    }
}
