//! Global keyboard shortcuts and GPUI actions for HEX Desktop.
//!
//! `secondary` is the platform primary modifier: Command on macOS, Ctrl on
//! Windows and Linux. Bindings that only make sense on one platform are added
//! per target.

use std::collections::BTreeMap;

use gpui::{App, KeyBinding, Keystroke};

use crate::preferences::DesktopPreferences;

macro_rules! declare_actions {
    (
        $($(#[$doc:meta])* $name:ident),* $(,)?
    ) => {
        $(
            $(#[$doc])*
            #[derive(Clone, PartialEq, Eq, Default, Debug)]
            pub struct $name;

            impl gpui::Action for $name {
                fn boxed_clone(&self) -> Box<dyn gpui::Action> {
                    Box::new(self.clone())
                }

                fn partial_eq(&self, action: &dyn gpui::Action) -> bool {
                    action.as_any().downcast_ref::<Self>().map_or(false, |a| self == a)
                }

                fn name(&self) -> &'static str {
                    concat!("hex_desktop::", stringify!($name))
                }

                fn name_for_type() -> &'static str
                where
                    Self: Sized,
                {
                    concat!("hex_desktop::", stringify!($name))
                }

                fn build(_value: serde_json::Value) -> anyhow::Result<Box<dyn gpui::Action>>
                where
                    Self: Sized,
                {
                    Ok(Box::new(Self))
                }
            }
        )*
    };
}

declare_actions!(
    /// Toggle the Command Palette modal overlay (Cmd+K).
    ToggleCommandPalette,
    /// Start a fresh conversation session (Cmd+N).
    NewChat,
    /// Open a new browser tab for running another agent in parallel (Cmd+T).
    NewTab,
    /// Switch to the next open tab (Ctrl+Tab).
    NextTab,
    /// Switch to the previous open tab (Ctrl+Shift+Tab).
    PrevTab,
    /// Close the active browser tab (Cmd+W).
    CloseTab,
    /// Open another independent cockpit window (Cmd+Shift+N).
    NewWindow,
    /// Open the spotlight-style quick ask overlay (Cmd+Shift+K).
    QuickAsk,
    /// Submit current composer prompt to the agent (Cmd+Enter).
    SubmitPrompt,
    /// Cycle Plan, Agent, and Code modes from the composer (Tab / Shift+Tab).
    CycleSessionMode,
    /// Toggle left sidebar collapse (Cmd+B).
    ToggleSidebar,
    /// Toggle right session-context sidebar collapse (Cmd+Shift+B).
    ToggleRightSidebar,
    /// Open Settings and configuration dialog (Cmd+,).
    OpenSettings,
    /// Find text within the active conversation (Cmd+F).
    FindInConversation,
    /// Quote the selected conversation text into the composer (Cmd+Shift+Q).
    QuoteSelection,
    /// Open the working-tree review and commit surface (Cmd+Shift+G).
    ReviewChanges,
    /// Open the workspace checkpoint browser (Cmd+Shift+H).
    OpenCheckpoints,
    /// Open the background process supervisor (Cmd+Shift+J).
    OpenProcesses,
    /// Toggle the right workbench panel (Cmd+Shift+R).
    ToggleWorkbench,
    /// Dismiss active modal or cancel active generation (Esc).
    CancelOrDismiss,
    /// Standard macOS Edit actions
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    /// Window & App actions
    CloseWindow,
    Quit,
    Hide,
    About,
    /// Check for HEX Desktop / runtime updates on demand.
    CheckForUpdates,
    /// Open the rolling desktop log directory in the OS file manager.
    RevealLogs,
    /// Open online HEX Desktop documentation.
    OpenDocumentation,
    /// Open the HEX issue tracker.
    ReportIssue,
    /// Open the searchable keyboard shortcuts cheat sheet (Cmd+/).
    ShowShortcuts,
    /// Reopen the most recently closed browser tab (Shift+Cmd+T).
    ReopenClosedTab,
    /// Go back in session navigation history (Cmd+[).
    NavigateBack,
    /// Go forward in session navigation history (Cmd+]).
    NavigateForward,
    /// Switch directly to tab 1–9 (Cmd+1..9).
    SelectTab1,
    SelectTab2,
    SelectTab3,
    SelectTab4,
    SelectTab5,
    SelectTab6,
    SelectTab7,
    SelectTab8,
    SelectTab9,
);

/// User-customizable global desktop shortcuts persisted via [`DesktopPreferences::keybindings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutId {
    CommandPalette,
    NewChat,
    SubmitPrompt,
    ToggleSidebar,
    ToggleRightSidebar,
    OpenSettings,
    CloseWindow,
    Quit,
    Hide,
}

impl ShortcutId {
    pub const ALL: [Self; 9] = [
        Self::CommandPalette,
        Self::NewChat,
        Self::SubmitPrompt,
        Self::ToggleSidebar,
        Self::ToggleRightSidebar,
        Self::OpenSettings,
        Self::CloseWindow,
        Self::Quit,
        Self::Hide,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::CommandPalette => "command_palette",
            Self::NewChat => "new_chat",
            Self::SubmitPrompt => "submit_prompt",
            Self::ToggleSidebar => "toggle_sidebar",
            Self::ToggleRightSidebar => "toggle_right_sidebar",
            Self::OpenSettings => "open_settings",
            Self::CloseWindow => "close_window",
            Self::Quit => "quit",
            Self::Hide => "hide",
        }
    }

    /// Area the shortcut belongs to, used to group the Keybindings page.
    pub const fn group(self) -> &'static str {
        match self {
            Self::CommandPalette | Self::NewChat | Self::SubmitPrompt => "Chat",
            Self::ToggleSidebar | Self::ToggleRightSidebar | Self::OpenSettings => "Layout",
            Self::CloseWindow | Self::Quit | Self::Hide => "Window",
        }
    }

    pub const fn setting_key(self) -> &'static str {
        match self {
            Self::CommandPalette => "desktop.keybind.command_palette",
            Self::NewChat => "desktop.keybind.new_chat",
            Self::SubmitPrompt => "desktop.keybind.submit_prompt",
            Self::ToggleSidebar => "desktop.keybind.toggle_sidebar",
            Self::ToggleRightSidebar => "desktop.keybind.toggle_right_sidebar",
            Self::OpenSettings => "desktop.keybind.open_settings",
            Self::CloseWindow => "desktop.keybind.close_window",
            Self::Quit => "desktop.keybind.quit",
            Self::Hide => "desktop.keybind.hide",
        }
    }

    pub fn from_setting_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| id.setting_key() == key)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::CommandPalette => "Command palette",
            Self::NewChat => "New chat",
            Self::SubmitPrompt => "Submit prompt",
            Self::ToggleSidebar => "Toggle sidebar",
            Self::ToggleRightSidebar => "Toggle right sidebar",
            Self::OpenSettings => "Open settings",
            Self::CloseWindow => "Close window",
            Self::Quit => "Quit HEX",
            Self::Hide => "Hide HEX",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::CommandPalette => "Open the command palette.",
            Self::NewChat => "Start a new chat.",
            Self::SubmitPrompt => "Submit the composer outside the chat editor.",
            Self::ToggleSidebar => "Show or hide the navigation sidebar.",
            Self::ToggleRightSidebar => "Show or hide the right context sidebar.",
            Self::OpenSettings => "Open desktop and runtime settings.",
            Self::CloseWindow => "Close the current window.",
            Self::Quit => "Quit the application.",
            Self::Hide => "Hide the application.",
        }
    }

    pub fn default_keystroke(self) -> &'static str {
        match self {
            Self::CommandPalette => "secondary-k",
            Self::NewChat => "secondary-n",
            Self::SubmitPrompt => "secondary-enter",
            Self::ToggleSidebar => "secondary-b",
            Self::ToggleRightSidebar => "secondary-shift-b",
            Self::OpenSettings => "secondary-,",
            Self::CloseWindow => "secondary-shift-w",
            Self::Quit => "secondary-q",
            Self::Hide => "secondary-h",
        }
    }

    pub fn available(self) -> bool {
        match self {
            Self::Quit | Self::Hide => cfg!(target_os = "macos"),
            _ => true,
        }
    }

    fn binding(self, source: &str) -> KeyBinding {
        match self {
            Self::CommandPalette => KeyBinding::new(source, ToggleCommandPalette, None),
            Self::NewChat => KeyBinding::new(source, NewChat, None),
            Self::SubmitPrompt => KeyBinding::new(source, SubmitPrompt, None),
            Self::ToggleSidebar => KeyBinding::new(source, ToggleSidebar, None),
            Self::ToggleRightSidebar => KeyBinding::new(source, ToggleRightSidebar, None),
            Self::OpenSettings => KeyBinding::new(source, OpenSettings, None),
            Self::CloseWindow => KeyBinding::new(source, CloseWindow, None),
            Self::Quit => KeyBinding::new(source, Quit, None),
            Self::Hide => KeyBinding::new(source, Hide, None),
        }
    }
}

/// Parses `source` and normalizes it into GPUI's canonical keystroke representation.
pub fn canonical_keystroke(source: &str) -> Option<String> {
    Keystroke::parse(source)
        .ok()
        .map(|keystroke| keystroke.unparse())
}

/// Formats `source` for display in UI controls, falling back to the raw string if unparseable.
pub fn display_keystroke(source: &str) -> String {
    canonical_keystroke(source)
        .and_then(|source| Keystroke::parse(&source).ok())
        .map(|keystroke| keystroke.to_string())
        .unwrap_or_else(|| source.to_string())
}

/// Display text for a user-customizable shortcut as currently bound, e.g.
/// `⌘B` on macOS or `ctrl-b` elsewhere; `None` when unbound or unavailable.
/// Use this for tooltips and hints so they follow the user's keybindings.
pub fn hint(preferences: &DesktopPreferences, id: ShortcutId) -> Option<String> {
    effective_keystroke(preferences, id).map(|source| display_keystroke(&source))
}

/// `label (shortcut)` when `id` is bound, otherwise just `label`.
pub fn with_hint(label: &str, preferences: &DesktopPreferences, id: ShortcutId) -> String {
    match hint(preferences, id) {
        Some(keys) => format!("{label} ({keys})"),
        None => label.to_string(),
    }
}

/// `label (shortcut)` for one of the fixed (non-customizable) bindings,
/// formatted for the current platform.
pub fn with_fixed_hint(label: &str, source: &str) -> String {
    format!("{label} ({})", display_keystroke(source))
}

/// Returns `true` when `source` represents only a bare modifier key (e.g., `shift`, `platform`).
pub fn is_modifier_only(source: &str) -> bool {
    Keystroke::parse(source).is_ok_and(|keystroke| {
        matches!(
            keystroke.key.as_str(),
            "shift" | "control" | "alt" | "platform" | "function"
        )
    })
}

/// Validates that `source` is a single, non-modifier, non-reserved keystroke suitable for binding.
pub fn validate_keystroke(source: &str) -> Result<(), String> {
    if source.trim().is_empty() {
        return Err("Choose a shortcut or press Backspace to unbind it.".to_string());
    }
    if source.chars().any(char::is_whitespace) || source.contains("->") {
        return Err("Shortcuts must be a single key combination.".to_string());
    }
    let keystroke =
        Keystroke::parse(source).map_err(|error| format!("Invalid shortcut: {error}"))?;
    if matches!(
        keystroke.key.as_str(),
        "shift" | "control" | "alt" | "platform" | "function"
    ) {
        return Err("Modifier keys cannot be shortcuts on their own.".to_string());
    }
    let has_command_modifier = keystroke.modifiers.control
        || keystroke.modifiers.platform
        || keystroke.modifiers.alt
        || keystroke.modifiers.function;
    if keystroke.key.chars().count() == 1 && !has_command_modifier {
        return Err(
            "Letter and punctuation shortcuts need Command or Ctrl, Option or Alt, or Fn."
                .to_string(),
        );
    }
    if !has_command_modifier
        && matches!(
            keystroke.key.as_str(),
            "enter"
                | "tab"
                | "escape"
                | "space"
                | "backspace"
                | "delete"
                | "insert"
                | "left"
                | "right"
                | "up"
                | "down"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "back"
                | "forward"
        )
    {
        return Err("That key is reserved for text editing and settings navigation.".to_string());
    }
    Ok(())
}

const FIXED_KEYBINDINGS: &[(&str, &str)] = &[
    ("secondary-enter", "Submit prompt"),
    ("enter", "Submit prompt"),
    ("shift-enter", "Insert newline"),
    ("tab", "Focus navigation"),
    ("secondary-a", "Select all"),
    ("secondary-c", "Copy"),
    ("secondary-x", "Cut"),
    ("secondary-v", "Paste"),
    ("secondary-z", "Undo"),
    ("secondary-shift-z", "Redo"),
    ("secondary-f", "Find in conversation"),
    ("secondary-shift-q", "Quote selection"),
    ("secondary-shift-g", "Review changes"),
    ("secondary-shift-h", "Checkpoints"),
    ("secondary-shift-j", "Background processes"),
    ("secondary-shift-r", "Toggle workbench panel"),
    ("secondary-shift-k", "Quick ask"),
    ("secondary-shift-n", "New window"),
    ("secondary-t", "New tab"),
    ("secondary-shift-t", "Reopen closed tab"),
    ("secondary-w", "Close tab"),
    ("ctrl-tab", "Next tab"),
    ("ctrl-shift-tab", "Previous tab"),
    ("secondary-1", "Switch to tab 1"),
    ("secondary-2", "Switch to tab 2"),
    ("secondary-3", "Switch to tab 3"),
    ("secondary-4", "Switch to tab 4"),
    ("secondary-5", "Switch to tab 5"),
    ("secondary-6", "Switch to tab 6"),
    ("secondary-7", "Switch to tab 7"),
    ("secondary-8", "Switch to tab 8"),
    ("secondary-9", "Switch to last tab"),
    ("secondary-/", "Keyboard shortcuts"),
    ("secondary-[", "Back"),
    ("secondary-]", "Forward"),
];

/// Returns the conflicting action label if `source` collides with fixed editing keys or another shortcut.
pub fn keybind_conflict(
    id: ShortcutId,
    source: &str,
    overrides: &BTreeMap<String, String>,
) -> Option<String> {
    let candidate = canonical_keystroke(source)?;
    for (fixed, label) in FIXED_KEYBINDINGS {
        if id == ShortcutId::SubmitPrompt && *fixed == "secondary-enter" {
            continue;
        }
        if canonical_keystroke(fixed).as_deref() == Some(candidate.as_str()) {
            return Some((*label).to_string());
        }
    }
    #[cfg(target_os = "macos")]
    for (fixed, label) in [
        ("secondary-left", "Text navigation"),
        ("secondary-right", "Text navigation"),
        ("secondary-up", "Text navigation"),
        ("secondary-down", "Text navigation"),
        ("secondary-shift-left", "Text selection"),
        ("secondary-shift-right", "Text selection"),
        ("secondary-shift-up", "Text selection"),
        ("secondary-shift-down", "Text selection"),
        ("secondary-backspace", "Delete line"),
        ("alt-left", "Word navigation"),
        ("alt-right", "Word navigation"),
        ("alt-shift-left", "Word selection"),
        ("alt-shift-right", "Word selection"),
        ("alt-backspace", "Delete word"),
        ("alt-delete", "Delete word"),
    ] {
        if canonical_keystroke(fixed).as_deref() == Some(candidate.as_str()) {
            return Some(label.to_string());
        }
    }
    #[cfg(not(target_os = "macos"))]
    for (fixed, label) in [
        ("secondary-left", "Text navigation"),
        ("secondary-right", "Text navigation"),
        ("secondary-home", "Text navigation"),
        ("secondary-end", "Text navigation"),
        ("secondary-shift-left", "Text selection"),
        ("secondary-shift-right", "Text selection"),
        ("secondary-shift-home", "Text selection"),
        ("secondary-shift-end", "Text selection"),
        ("secondary-backspace", "Delete word"),
        ("secondary-delete", "Delete word"),
        ("secondary-y", "Redo"),
        ("alt-f4", "Close window"),
    ] {
        if canonical_keystroke(fixed).as_deref() == Some(candidate.as_str()) {
            return Some(label.to_string());
        }
    }
    for other in ShortcutId::ALL {
        if other == id || !other.available() {
            continue;
        }
        let current = overrides
            .get(other.id())
            .filter(|source| !source.is_empty())
            .cloned()
            .unwrap_or_else(|| other.default_keystroke().to_string());
        if canonical_keystroke(&current).as_deref() == Some(candidate.as_str()) {
            return Some(other.label().to_string());
        }
    }
    None
}

/// Validates syntax and checks for conflicts before saving a custom binding for `id`.
pub fn validate_keybinding(
    id: ShortcutId,
    source: &str,
    overrides: &BTreeMap<String, String>,
) -> Result<(), String> {
    validate_keystroke(source)?;
    if let Some(conflict) = keybind_conflict(id, source, overrides) {
        return Err(format!("{source} is already used by {conflict}."));
    }
    Ok(())
}

/// Resolves the effective keystroke for `id` (`None` when unavailable on this OS or explicitly unbound).
pub fn effective_keystroke(preferences: &DesktopPreferences, id: ShortcutId) -> Option<String> {
    if !id.available() {
        return None;
    }
    let source = preferences
        .keybindings
        .get(id.id())
        .map(String::as_str)
        .unwrap_or(id.default_keystroke());
    if source.is_empty() {
        return None;
    }
    if validate_keystroke(source).is_err() {
        return Some(id.default_keystroke().to_string());
    }
    canonical_keystroke(source)
}

/// Returns the map of active shortcut IDs to their resolved canonical keystrokes.
pub fn resolved_keybindings(preferences: &DesktopPreferences) -> BTreeMap<String, String> {
    ShortcutId::ALL
        .into_iter()
        .filter(|id| id.available())
        .filter_map(|id| {
            effective_keystroke(preferences, id).map(|source| (id.id().to_string(), source))
        })
        .collect()
}

/// Returns the standard bindings plus validated, editable desktop actions.
pub fn desktop_keybindings(preferences: &DesktopPreferences) -> Vec<KeyBinding> {
    let resolved = resolved_keybindings(preferences);
    let mut bindings = vec![
        KeyBinding::new("escape", CancelOrDismiss, None),
        KeyBinding::new("secondary-z", Undo, None),
        KeyBinding::new("secondary-shift-z", Redo, None),
        KeyBinding::new("secondary-x", Cut, None),
        KeyBinding::new("secondary-c", Copy, None),
        KeyBinding::new("secondary-v", Paste, None),
        KeyBinding::new("secondary-a", SelectAll, None),
        KeyBinding::new("secondary-f", FindInConversation, None),
        KeyBinding::new("secondary-shift-q", QuoteSelection, None),
        KeyBinding::new("secondary-shift-g", ReviewChanges, None),
        KeyBinding::new("secondary-shift-h", OpenCheckpoints, None),
        KeyBinding::new("secondary-shift-j", OpenProcesses, None),
        KeyBinding::new("secondary-shift-r", ToggleWorkbench, None),
        KeyBinding::new("secondary-shift-k", QuickAsk, None),
        KeyBinding::new("secondary-shift-n", NewWindow, None),
        KeyBinding::new("secondary-t", NewTab, None),
        KeyBinding::new("secondary-shift-t", ReopenClosedTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PrevTab, None),
        KeyBinding::new("secondary-w", CloseTab, None),
        KeyBinding::new("secondary-1", SelectTab1, None),
        KeyBinding::new("secondary-2", SelectTab2, None),
        KeyBinding::new("secondary-3", SelectTab3, None),
        KeyBinding::new("secondary-4", SelectTab4, None),
        KeyBinding::new("secondary-5", SelectTab5, None),
        KeyBinding::new("secondary-6", SelectTab6, None),
        KeyBinding::new("secondary-7", SelectTab7, None),
        KeyBinding::new("secondary-8", SelectTab8, None),
        KeyBinding::new("secondary-9", SelectTab9, None),
        KeyBinding::new("secondary-/", ShowShortcuts, None),
        KeyBinding::new("secondary-[", NavigateBack, None),
        KeyBinding::new("secondary-]", NavigateForward, None),
    ];
    #[cfg(target_os = "windows")]
    {
        bindings.push(KeyBinding::new("secondary-y", Redo, None));
        bindings.push(KeyBinding::new("alt-f4", CloseWindow, None));
    }
    bindings.extend(
        ShortcutId::ALL
            .into_iter()
            .filter(|id| id.available())
            .filter_map(|id| {
                let custom = preferences.keybindings.get(id.id()).cloned();
                if custom.as_deref() == Some("") {
                    return None;
                }
                let source = custom
                    .as_deref()
                    .filter(|source| !source.is_empty())
                    .filter(|source| validate_keybinding(id, source, &resolved).is_ok())
                    .map(str::to_string)
                    .or_else(|| {
                        let default = id.default_keystroke().to_string();
                        validate_keybinding(id, &default, &resolved)
                            .ok()
                            .map(|()| default)
                    })?;
                Some(id.binding(&source))
            }),
    );
    bindings
}

/// Categorized shortcut entry displayed in the `⌘/` cheat sheet modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutHelpRow {
    pub category: &'static str,
    pub label: &'static str,
    pub keys: String,
}

/// Builds the complete list of desktop, tab, composer, and approval shortcuts
/// reflecting the user's current keybinding overrides.
pub fn shortcut_catalog(preferences: &DesktopPreferences) -> Vec<ShortcutHelpRow> {
    let mut rows = Vec::new();
    for id in ShortcutId::ALL {
        if !id.available() {
            continue;
        }
        let keys = effective_keystroke(preferences, id)
            .map(|src| display_keystroke(&src))
            .unwrap_or_else(|| "Unbound".to_string());
        rows.push(ShortcutHelpRow {
            category: "Global",
            label: id.label(),
            keys,
        });
    }
    for (category, label, chord) in [
        ("Tabs & Windows", "New window", "secondary-shift-n"),
        ("Tabs & Windows", "New tab", "secondary-t"),
        ("Tabs & Windows", "Reopen closed tab", "secondary-shift-t"),
        (
            "Tabs & Windows",
            "Close tab (or last window)",
            "secondary-w",
        ),
        (
            "Tabs & Windows",
            "Close window",
            ShortcutId::CloseWindow.default_keystroke(),
        ),
        ("Tabs & Windows", "Switch to tab 1–8 / last", "secondary-1"),
        ("Tabs & Windows", "Next tab", "ctrl-tab"),
        ("Tabs & Windows", "Previous tab", "ctrl-shift-tab"),
        ("Tabs & Windows", "Back", "secondary-["),
        ("Tabs & Windows", "Forward", "secondary-]"),
        ("Workspace", "Toggle workbench panel", "secondary-shift-r"),
        ("Workspace", "Find in conversation", "secondary-f"),
        ("Workspace", "Quick ask", "secondary-shift-k"),
        ("Workspace", "Quote selection", "secondary-shift-q"),
        ("Workspace", "Review changes", "secondary-shift-g"),
        ("Workspace", "Checkpoints", "secondary-shift-h"),
        ("Workspace", "Background processes", "secondary-shift-j"),
        ("Workspace", "Keyboard shortcuts", "secondary-/"),
        ("Composer", "Insert newline", "shift-enter"),
        ("Composer", "Cycle Plan / Agent / Code", "shift-tab"),
    ] {
        rows.push(ShortcutHelpRow {
            category,
            label,
            keys: display_keystroke(chord),
        });
    }
    for (label, keys) in [
        ("Approve once", "y / 1"),
        ("Approve for session", "a / 2"),
        ("Deny tool call", "n / 3"),
        ("Toggle approval lease", "l"),
        ("Dismiss modal / cancel", "Esc"),
    ] {
        rows.push(ShortcutHelpRow {
            category: "Approvals & Modals",
            label,
            keys: keys.to_string(),
        });
    }
    rows
}

/// Register desktop keyboard bindings on the GPUI application context.
pub fn init_shortcuts(cx: &mut App) {
    cx.bind_keys(desktop_keybindings(&DesktopPreferences::default()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn test_desktop_keybindings_registration() {
        let bindings = desktop_keybindings(&DesktopPreferences::default());
        assert!(bindings.len() >= 6);

        // Verify key combinations exist
        let has_cmd_k = bindings
            .iter()
            .any(|b| format!("{:?}", b.action()).contains("ToggleCommandPalette"));
        assert!(has_cmd_k, "expected cmd-k binding");

        let has_cmd_n = bindings
            .iter()
            .any(|b| format!("{:?}", b.action()).contains("NewChat"));
        assert!(has_cmd_n, "expected cmd-n binding");

        let has_cmd_b = bindings
            .iter()
            .any(|b| format!("{:?}", b.action()).contains("ToggleSidebar"));
        assert!(has_cmd_b, "expected cmd-b binding");

        for unsupported in ["cmd-0", "cmd-=", "cmd-+", "cmd--"] {
            assert!(
                bindings.iter().all(|binding| {
                    binding
                        .keystrokes()
                        .iter()
                        .all(|keystroke| keystroke.to_string() != unsupported)
                }),
                "unsupported zoom binding must not be advertised: {unsupported}"
            );
        }

        let uses_platform_modifier = bindings.iter().any(|binding| {
            binding
                .keystrokes()
                .iter()
                .any(|keystroke| keystroke.modifiers().platform || keystroke.modifiers().control)
        });
        assert!(
            uses_platform_modifier,
            "global shortcuts must use the platform primary modifier"
        );
    }

    fn binds(bindings: &[KeyBinding], action: &str, shortcut: &str) -> bool {
        let expected = Keystroke::parse(shortcut)
            .expect("valid shortcut")
            .to_string();
        bindings.iter().any(|binding| {
            format!("{:?}", binding.action()).contains(action)
                && binding
                    .keystrokes()
                    .iter()
                    .any(|keystroke| keystroke.to_string() == expected)
        })
    }

    #[test]
    fn custom_bindings_replace_defaults_and_empty_values_unbind_actions() {
        let preferences = DesktopPreferences {
            keybindings: BTreeMap::from([
                (
                    ShortcutId::CommandPalette.id().to_string(),
                    "cmd-alt-p".to_string(),
                ),
                (ShortcutId::NewChat.id().to_string(), String::new()),
            ]),
            ..DesktopPreferences::default()
        };
        let bindings = desktop_keybindings(&preferences);

        assert!(binds(&bindings, "ToggleCommandPalette", "cmd-alt-p"));
        assert!(!binds(&bindings, "ToggleCommandPalette", "secondary-k"));
        assert!(!bindings
            .iter()
            .any(|binding| format!("{:?}", binding.action()).contains("NewChat")));
    }

    #[test]
    fn invalid_and_conflicting_overrides_fall_back_without_panicking() {
        for value in ["not a shortcut", "a", "secondary-c", "cmd-alt-p"] {
            let preferences = DesktopPreferences {
                keybindings: BTreeMap::from([
                    (
                        ShortcutId::CommandPalette.id().to_string(),
                        value.to_string(),
                    ),
                    (
                        ShortcutId::NewChat.id().to_string(),
                        "cmd-alt-p".to_string(),
                    ),
                ]),
                ..DesktopPreferences::default()
            };
            let bindings = desktop_keybindings(&preferences);
            assert!(binds(&bindings, "ToggleCommandPalette", "secondary-k"));
        }
    }

    #[test]
    fn shortcut_validation_protects_text_editing_and_duplicate_actions() {
        let overrides = BTreeMap::new();
        assert!(validate_keystroke("f12").is_ok());
        assert!(validate_keystroke("shift-a").is_err());
        assert!(validate_keystroke("space").is_err());
        assert!(validate_keystroke("secondary-c").is_ok());
        assert_eq!(
            keybind_conflict(ShortcutId::CommandPalette, "secondary-c", &overrides).as_deref(),
            Some("Copy")
        );
        assert_eq!(
            keybind_conflict(ShortcutId::CommandPalette, "secondary-n", &overrides).as_deref(),
            Some("New chat")
        );
        assert_eq!(
            keybind_conflict(ShortcutId::CommandPalette, "secondary-w", &overrides).as_deref(),
            Some("Close tab")
        );
    }

    #[core::prelude::v1::test]
    fn close_tab_and_close_window_follow_platform_convention() {
        let bindings = desktop_keybindings(&DesktopPreferences::default());
        assert!(binds(&bindings, "CloseTab", "secondary-w"));
        assert!(!binds(&bindings, "CloseTab", "secondary-shift-w"));
        assert!(binds(&bindings, "CloseWindow", "secondary-shift-w"));
        assert!(!binds(&bindings, "CloseWindow", "secondary-w"));
    }
}
