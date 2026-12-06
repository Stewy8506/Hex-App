//! Mockup sidebar for HEX Desktop (Phase 3): w296 `#101010` project navigator.
//!
//! Mirrors the mockup's `DesktopSession.dc.html` sidebar: a New chat `.row`,
//! the `#1a1a1a` search box with the platform-aware shortcut hint, the
//! Projects header plus one project group per workspace (expand/collapse,
//! folder tint states, session count vs pulsing running dot, chevrons),
//! session rows with the 16px braille-spinner slot and location/Review chips,
//! the live Needs you feature row, and the Account / Local-mode footer.
//!
//! The legacy Hermes workspace header, provider status chip, unfinished
//! feature destinations, and "Coming soon" badges are not rendered; provider
//! state is still tracked for events.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::icon_svg;
use crate::ui::motion;
use crate::ui::session_list::{SessionItem, SessionListView};

/// Connectivity and operational state for the AI provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderState {
    /// Connected and ready to receive prompts (Green dot #8fbf93).
    Connected,
    /// Active generation or autonomous tool loop running (Amber dot #f59e0b).
    Generating,
    /// Connection severed, rate limited, or error state (Red dot #c98b8b).
    Offline,
    /// Transport lost; supervised reconnect with backoff is in progress.
    Reconnecting,
}

impl ProviderState {
    pub fn dot_color(&self, theme: &HermesTheme) -> Rgba {
        match self {
            ProviderState::Connected => theme.sage_fg(),
            ProviderState::Generating => theme.warning_amber(),
            ProviderState::Offline => theme.rose_fg(),
            ProviderState::Reconnecting => theme.warning_amber(),
        }
    }

    pub fn status_label(&self) -> &'static str {
        match self {
            ProviderState::Connected => "Connected",
            ProviderState::Generating => "Generating",
            ProviderState::Offline => "Offline",
            ProviderState::Reconnecting => "Reconnecting",
        }
    }
}

/// Active provider and model status payload. No longer rendered (mockup has
/// no provider chip) but still updated from ACP status events.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderStatus {
    pub state: ProviderState,
    pub provider_name: String,
    pub model_name: String,
}

impl Default for ProviderStatus {
    fn default() -> Self {
        Self {
            // Honest cold-start state: nothing is connected until the bridge
            // reports otherwise.
            state: ProviderState::Offline,
            provider_name: "HEX".to_string(),
            model_name: String::new(),
        }
    }
}

impl ProviderStatus {
    pub fn new(
        state: ProviderState,
        provider_name: impl Into<String>,
        model_name: impl Into<String>,
    ) -> Self {
        Self {
            state,
            provider_name: provider_name.into(),
            model_name: model_name.into(),
        }
    }

    pub fn display_label(&self) -> String {
        if self.model_name.is_empty() {
            self.provider_name.clone()
        } else {
            format!("{} {}", self.provider_name, self.model_name)
        }
    }
}

// --- Mockup sidebar metrics (docs/design mockups-desktop) ---

/// Maximum number of chats shown per project before folding behind `+ Show X more`.
pub const PROJECT_CHAT_FOLD_LIMIT: usize = 5;
/// Maximum number of project folders shown before folding behind `Show more`.
pub const PROJECTS_LIST_FOLD_LIMIT: usize = 5;

/// Sidebar width in px.
pub const SIDEBAR_WIDTH: f32 = 296.0;
/// Compact sidebar width used when the whole window leaves too little room for chat.
pub const SIDEBAR_COMPACT_WIDTH: f32 = 260.0;
/// Minimum user-resizable sidebar width in px.
pub const SIDEBAR_MIN_WIDTH: f32 = 220.0;
/// Maximum user-resizable sidebar width in px.
pub const SIDEBAR_MAX_WIDTH: f32 = 440.0;
/// Window-width breakpoint below which the compact sidebar is used.
pub const SIDEBAR_COMPACT_BREAKPOINT: f32 = 1100.0;
/// Sidebar padding: 18px top, 12px x, 14px bottom.
pub const SIDEBAR_PADDING_TOP: f32 = 18.0;
pub const SIDEBAR_PADDING_X: f32 = 8.0;
pub const SIDEBAR_PADDING_BOTTOM: f32 = 10.0;
/// Left icon rail width inside the sidebar.
pub const SIDEBAR_RAIL_WIDTH: f32 = 48.0;
/// Tighter ChatGPT-aligned sidebar typography.
pub const SIDEBAR_TITLE_SIZE: f32 = 13.5;
pub const SIDEBAR_HEADER_SIZE: f32 = 12.0;
/// Standard `.row` metrics: gap 8, padding 5.5px 8px, radius 8.
pub const ROW_GAP: f32 = 8.0;
pub const ROW_PADDING_X: f32 = 8.0;
pub const ROW_PADDING_Y: f32 = 5.5;
pub const ROW_RADIUS: f32 = crate::theme::RadiusTokens::CHIP;
/// New chat row bottom margin.
pub const NEW_CHAT_MARGIN_BOTTOM: f32 = 6.0;
/// New chat row icon in px.
pub const NEW_CHAT_ICON: f32 = 14.5;
/// Search button icon in px.
pub const SEARCH_PADDING_X: f32 = 12.0;
pub const SEARCH_PADDING_Y: f32 = 7.0;
pub const SEARCH_GAP: f32 = 10.0;
pub const SEARCH_MARGIN_BOTTOM: f32 = 8.0;
pub const SEARCH_ICON: f32 = 15.0;
/// Project/session row icons: folder, chevrons, feature icons.
pub const PROJECT_ICON: f32 = 15.0;
pub const CHEVRON_ICON: f32 = 13.0;
pub const FEATURE_ICON: f32 = 18.0;
/// Single-level indent for project child sessions (aligns under folder label).
pub const SESSION_ROW_INDENT: f32 = 22.0;
pub const SESSION_ROW_HEIGHT: f32 = 27.0;
pub const SESSION_SLOT: f32 = 16.0;
/// Running project dot (`.pl`) diameter.
pub const RUNNING_DOT: f32 = 7.0;
/// Account footer: padding 8px 4px 0, gap 8, avatar 26 circle.
pub const ACCOUNT_PADDING_TOP: f32 = 8.0;
pub const ACCOUNT_PADDING_X: f32 = 4.0;
pub const ACCOUNT_GAP: f32 = 8.0;
pub const AVATAR: f32 = 26.0;

/// Mockup `ctrl K` (Windows/Linux) / `cmd K` (macOS) sidebar hint.
pub fn shortcut_hint_for(is_mac: bool) -> &'static str {
    if is_mac {
        "cmd K"
    } else {
        "ctrl K"
    }
}

/// The platform-aware sidebar shortcut hint.
pub fn shortcut_hint() -> &'static str {
    shortcut_hint_for(cfg!(target_os = "macos"))
}

/// Milliseconds since first paint (deterministic animation epoch).
fn spinner_epoch_ms() -> u64 {
    static EPOCH: OnceLock<std::time::Instant> = OnceLock::new();
    EPOCH
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_millis() as u64
}

/// Location/Review chip for a session row: pending approval renders the
/// mockup's accent "Review" chip; ordinary local/cloud chats omit the redundant
/// "This Mac" chip so rows stay clean.
pub fn session_chip(pending_review: bool) -> Option<(&'static str, bool)> {
    pending_review.then_some(("Review", true))
}

/// The sidebar session slot glyph: a braille spinner frame while running,
/// nothing otherwise.
pub fn session_slot_glyph(running: bool) -> Option<char> {
    if running {
        Some(motion::spinner_frame(Duration::from_millis(
            spinner_epoch_ms(),
        )))
    } else {
        None
    }
}

/// Returns `true` when a project path or stack identifies a cloud/remote repo.
pub fn is_cloud_project_location(path: &str, stack: &str) -> bool {
    let lower_path = path.trim().to_ascii_lowercase();
    let lower_stack = stack.trim().to_ascii_lowercase();
    lower_stack == "cloud"
        || lower_path.starts_with("cloud://")
        || lower_path.starts_with("remote://")
        || lower_path.starts_with("https://")
        || lower_path.starts_with("http://")
        || lower_path.starts_with("ssh://")
        || lower_path.starts_with("git@")
}

/// Icon name for a project row: `"cloud"` for cloud repos, `"folder"` otherwise.
pub fn project_icon_name(is_cloud: bool) -> &'static str {
    if is_cloud {
        "cloud"
    } else {
        "folder"
    }
}

/// Registered project entry displayed in the sidebar navigator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarProject {
    pub id: String,
    pub name: String,
    pub path: String,
    pub stack: String,
    pub is_cloud: bool,
}

/// A git worktree of the active project shown in the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarWorktree {
    pub path: String,
    pub branch: String,
    pub is_current: bool,
}

/// Click handlers wired by `ChatView` to real backend operations.
#[derive(Clone, Default)]
pub struct SidebarHandlers {
    pub on_open_agent_picker: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Populated on pre-paint with the screen bounds of the agent switcher trigger.
    pub agent_pill_bounds: Option<Rc<std::cell::Cell<Option<Bounds<Pixels>>>>>,
    pub on_new_chat: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    pub on_select_session: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    pub on_needs_you: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Open the standalone Notebooks workspace (above Teams).
    pub on_notebooks: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Open the live multi-device Teams workspace.
    pub on_teams: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Open the Extensions workspace (below Teams).
    pub on_extensions: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Open the Cloud Tasks workspace (below Extensions).
    pub on_tasks: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    pub on_search: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Close the inline sidebar chat search.
    pub on_search_close: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    pub on_settings: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    pub on_toggle_project: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Toggle collapse/expand for a specific registered project's chat list.
    pub on_toggle_project_group: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    /// Toggle `Show more` / `Show less` for the registered projects folder list.
    pub on_toggle_projects_list: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Toggle `+ Show X more` / `Show less` for a specific project's chat list.
    pub on_toggle_project_chats: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    /// Open folder picker to register/open a HEX project.
    pub on_add_project: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Switch active workspace to another registered project path.
    pub on_select_project: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    /// Remove a project entry from the registry (`~/.hex/projects.json`).
    pub on_remove_project: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    /// Right-click context menu trigger on a project row `(project_path, cursor_pos)`.
    pub on_project_context_menu: Option<Rc<dyn Fn(String, Point<Pixels>, &mut Window, &mut App)>>,
    /// Account footer click: opens the cloud account modal.
    pub on_account: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Per-session row "more" affordance: opens the session action modal.
    pub on_session_actions: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    /// Manual reconnect trigger shown when the runtime is offline.
    pub on_retry_connect: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Retry trigger shown when loading the session list fails.
    pub on_retry_sessions: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    /// Right-click context menu trigger on a session row `(session_id, cursor_pos)`.
    pub on_session_context_menu: Option<Rc<dyn Fn(String, Point<Pixels>, &mut Window, &mut App)>>,
    /// Switch the workspace to a worktree path.
    pub on_select_worktree: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    /// Open the worktree manager.
    pub on_manage_worktrees: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
}

/// State and rendering container for the mockup project navigator.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarView {
    pub workspace_name: String,
    pub git_branch: String,
    /// Registered projects fetched from `Harness` (`project/list`).
    pub projects: Vec<SidebarProject>,
    /// Git worktrees of the active project (parallel agent workspaces).
    pub worktrees: Vec<SidebarWorktree>,
    /// Canonical path of the currently active workspace, if any.
    pub active_project_path: Option<String>,
    /// Whether the active workspace is a cloud/remote repo (shows `cloud` instead of `folder`).
    pub active_project_is_cloud: bool,
    /// False before a valid project is selected (e.g., launched outside a HEX project).
    pub has_active_project: bool,
    pub session_list: SessionListView,
    pub provider_status: ProviderStatus,
    /// Active coding-agent harness displayed on the sidebar Agent switcher.
    pub active_agent_name: String,
    pub active_agent_id: String,
    /// True while the Agent switcher popover is open (keeps the trigger highlighted).
    pub agent_picker_open: bool,
    /// Number of unresolved approvals waiting for the user.
    pub pending_approvals: usize,
    /// Whether the pending approval count is shown.
    pub pending_approvals_visible: bool,
    /// Whether the settings surface/modal is currently open.
    pub settings_open: bool,
    /// Session ids with a live turn (drives slot spinners and the running dot).
    pub running_sessions: HashSet<String>,
    /// Session ids with a pending approval (drives "Review" chips).
    pub review_sessions: HashSet<String>,
    /// Whether the project group body is collapsed.
    pub projects_collapsed: bool,
    /// Whether all registered projects beyond `PROJECTS_LIST_FOLD_LIMIT` are shown.
    pub projects_list_expanded: bool,
    /// Project paths whose nested chat list is currently collapsed.
    pub collapsed_projects: HashSet<String>,
    /// Project paths whose nested chat list is expanded beyond `PROJECT_CHAT_FOLD_LIMIT`.
    pub expanded_project_chats: HashSet<String>,
    /// Animated expand/collapse progress (`0.0` collapsed .. `1.0` open) per folder key.
    pub folder_open_progress: HashMap<String, f32>,
    /// Account footer primary line (email when signed in to HEX cloud).
    pub account_label: String,
    /// Account footer secondary line (cloud/local connection state).
    pub account_sub: String,
    /// Whether the standalone Notebooks workspace is the active destination.
    pub notebooks_active: bool,
    /// Number of saved notebooks.
    pub notebooks_count: usize,
    /// Whether the live Teams workspace is the active destination.
    pub team_active: bool,
    /// Whether the Extensions workspace is the active destination.
    pub extensions_active: bool,
    /// Number of installed extensions.
    pub extensions_count: usize,
    /// Whether the Cloud Tasks workspace is the active destination.
    pub tasks_active: bool,
    /// Error shown when loading the session list fails, with a retry action.
    pub session_list_error: Option<String>,
    /// Inline sidebar chat-search state (fills the header row when open).
    pub search_open: bool,
    pub search_query: String,
    pub search_cursor: usize,
    pub search_anchor: usize,
    pub search_focus_handle: Option<gpui::FocusHandle>,
    /// 0 = collapsed, 1 = expanded. Sampled from the search spring each render.
    pub search_progress: f32,
    /// 0 = unfocused, 1 = focused. Sampled from the focus spring each render.
    pub search_focus_progress: f32,
    /// Caret x offset within the query text, in logical pixels.
    pub search_caret_x: f32,
}

impl Default for SidebarView {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarView {
    pub fn new() -> Self {
        Self {
            workspace_name: "Harness".to_string(),
            git_branch: "experimental-features".to_string(),
            projects: Vec::new(),
            worktrees: Vec::new(),
            active_project_path: None,
            active_project_is_cloud: false,
            has_active_project: true,
            session_list: SessionListView::new(),
            provider_status: ProviderStatus::default(),
            active_agent_name: "HEX Agent".to_string(),
            active_agent_id: "hex".to_string(),
            agent_picker_open: false,
            pending_approvals: 0,
            pending_approvals_visible: true,
            settings_open: false,
            running_sessions: HashSet::new(),
            review_sessions: HashSet::new(),
            projects_collapsed: false,
            projects_list_expanded: false,
            collapsed_projects: HashSet::new(),
            expanded_project_chats: HashSet::new(),
            folder_open_progress: HashMap::new(),
            account_label: "Account".to_string(),
            account_sub: "Local mode".to_string(),
            notebooks_active: false,
            notebooks_count: 0,
            team_active: false,
            extensions_active: false,
            extensions_count: 0,
            tasks_active: false,
            session_list_error: None,
            search_open: false,
            search_query: String::new(),
            search_cursor: 0,
            search_anchor: 0,
            search_focus_handle: None,
            search_progress: 0.0,
            search_focus_progress: 0.0,
            search_caret_x: 0.0,
        }
    }

    pub fn with_workspace(
        workspace_name: impl Into<String>,
        git_branch: impl Into<String>,
    ) -> Self {
        Self {
            workspace_name: workspace_name.into(),
            git_branch: git_branch.into(),
            projects: Vec::new(),
            worktrees: Vec::new(),
            active_project_path: None,
            active_project_is_cloud: false,
            has_active_project: true,
            session_list: SessionListView::new(),
            provider_status: ProviderStatus::default(),
            active_agent_name: "HEX Agent".to_string(),
            active_agent_id: "hex".to_string(),
            agent_picker_open: false,
            pending_approvals: 0,
            pending_approvals_visible: true,
            settings_open: false,
            running_sessions: HashSet::new(),
            review_sessions: HashSet::new(),
            projects_collapsed: false,
            projects_list_expanded: false,
            collapsed_projects: HashSet::new(),
            expanded_project_chats: HashSet::new(),
            folder_open_progress: HashMap::new(),
            account_label: "Account".to_string(),
            account_sub: "Local mode".to_string(),
            notebooks_active: false,
            notebooks_count: 0,
            team_active: false,
            extensions_active: false,
            extensions_count: 0,
            tasks_active: false,
            session_list_error: None,
            search_open: false,
            search_query: String::new(),
            search_cursor: 0,
            search_anchor: 0,
            search_focus_handle: None,
            search_progress: 0.0,
            search_focus_progress: 0.0,
            search_caret_x: 0.0,
        }
    }

    pub fn is_chats_mode(&self) -> bool {
        !self.notebooks_active && !self.team_active && !self.extensions_active && !self.tasks_active
    }

    /// Collapses project folders other than `keep_cwd` (or all folders when
    /// `keep_cwd` is `None`) so the ChatGPT-style Projects + Recents hierarchy
    /// stays compact without hiding the folder containing the active chat.
    pub fn collapse_projects_except(&mut self, keep_cwd: Option<&str>) {
        let keep = keep_cwd
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(std::path::Path::new);
        let active_matches = keep.is_some_and(|k| {
            self.active_project_path
                .as_deref()
                .is_some_and(|p| std::path::Path::new(p) == k)
        });
        self.projects_collapsed = !active_matches;
        for project in &self.projects {
            let matches = keep.is_some_and(|k| std::path::Path::new(&project.path) == k);
            if matches {
                self.collapsed_projects.remove(&project.path);
            } else {
                self.collapsed_projects.insert(project.path.clone());
            }
        }
    }

    /// Collapses all project folders.
    pub fn collapse_all_projects(&mut self) {
        self.collapse_projects_except(None);
    }

    /// Returns `true` when the currently active workspace is a cloud repo.
    pub fn active_project_is_cloud(&self) -> bool {
        if self.active_project_is_cloud {
            return true;
        }
        let Some(active) = self.active_project_path.as_deref() else {
            return false;
        };
        if is_cloud_project_location(active, "") {
            return true;
        }
        self.projects.iter().any(|p| {
            p.path == active && (p.is_cloud || is_cloud_project_location(&p.path, &p.stack))
        })
    }

    /// Reflect the cloud account session in the footer (email / local mode).
    pub fn set_account_status(&mut self, label: impl Into<String>, sub: impl Into<String>) {
        self.account_label = label.into();
        self.account_sub = sub.into();
    }

    /// Update the "Needs you" badge from the live approval queue.
    pub fn set_pending_approvals(&mut self, count: usize, visible: bool) {
        self.pending_approvals = count;
        self.pending_approvals_visible = visible;
    }

    /// Sync live-turn session ids (drives spinners and the running dot).
    pub fn set_running_sessions(&mut self, ids: HashSet<String>) {
        self.running_sessions = ids;
    }

    /// Sync pending-approval session ids (drives "Review" chips).
    pub fn set_review_sessions(&mut self, ids: HashSet<String>) {
        self.review_sessions = ids;
    }

    pub fn set_provider_status(&mut self, status: ProviderStatus) {
        self.provider_status = status;
    }

    pub fn set_worktrees(&mut self, worktrees: Vec<SidebarWorktree>) {
        self.worktrees = worktrees;
    }

    pub fn set_workspace(&mut self, name: impl Into<String>, branch: impl Into<String>) {
        self.workspace_name = name.into();
        self.git_branch = branch.into();
    }

    pub fn add_session(&mut self, session: SessionItem) {
        self.session_list.add_session(session);
    }

    pub fn select_session(&mut self, id: impl Into<String>) {
        self.session_list.select_session(id);
    }

    /// The mockup `.row` base: gap 10, padding 6px 10px, radius 10, hover
    /// `#1a1a1a` (.2s).
    fn mockup_row(theme: &HermesTheme) -> Div {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(ROW_GAP))
            .px(theme.space(ROW_PADDING_X))
            .py(theme.space(ROW_PADDING_Y))
            .rounded(px(ROW_RADIUS))
            .hover(|s| s.bg(theme.mockup_pill_hover))
    }

    /// Tints an SVG icon through a colored wrapper (SVGs inherit the
    /// container text color).
    fn tinted_icon(icon: &str, size: f32, tint: Rgba) -> Div {
        div()
            .flex_none()
            .text_color(tint)
            .child(crate::ui::icon_svg(icon, size))
    }

    fn switcher_display_label(&self) -> &str {
        match self.active_agent_id.as_str() {
            "hex" => "HEX",
            "claude-native" | "claude-acp" => "Claude",
            "codex" => "Codex",
            "gemini" => "Gemini",
            "kiro" => "Kiro",
            "opencode" => "OpenCode",
            _ => self.active_agent_name.as_str(),
        }
    }

    /// ChatGPT-style top header: compact `[Brand Logo + Name ⌄]` switcher on the
    /// left with Notification bell & Search beside it, above full-width `New chat`.
    fn render_top_header(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
        reduced: bool,
    ) -> Div {
        let mut agent_trigger = div()
            .id("sidebar_agent_pill")
            .debug_selector(|| "sidebar_agent_pill".to_string())
            .h(px(32.0))
            .max_w(px(164.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(7.0))
            .px(theme.space(8.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .when(self.agent_picker_open, |s| s.bg(theme.mockup_row_hover))
            .hover(|s| s.bg(theme.mockup_row_hover))
            .cursor_pointer()
            .tooltip(crate::ui::pill::text_tooltip("Switch active agent"))
            .child(crate::ui::render_agent_brand_icon(
                &self.active_agent_id,
                &self.active_agent_name,
                theme,
                16.5,
                false,
            ))
            .child({
                let is_claude = self.active_agent_id.to_ascii_lowercase().contains("claude")
                    || self
                        .active_agent_name
                        .to_ascii_lowercase()
                        .contains("claude");
                div()
                    .min_w_0()
                    .text_size(theme.font(if is_claude { 17.0 } else { 16.0 }))
                    .font_weight(if is_claude {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .when(is_claude, |d| d.font_family(theme.font_serif()[0].clone()))
                    .text_color(theme.mockup_text_bright)
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(self.switcher_display_label().to_string())
            })
            .child(Self::tinted_icon(
                "chevron-down",
                12.0,
                theme.mockup_text_dim,
            ));
        if let Some(on_open_agent_picker) = &handlers.on_open_agent_picker {
            let on_open_agent_picker = on_open_agent_picker.clone();
            agent_trigger = agent_trigger
                .on_click(move |event, window, cx| on_open_agent_picker(event, window, cx));
        }

        let agent_trigger_wrap = if let Some(bounds_cell) = &handlers.agent_pill_bounds {
            let bounds_cell = Rc::clone(bounds_cell);
            div()
                .min_w_0()
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(&bounds) = children.first() {
                        bounds_cell.set(Some(bounds));
                    }
                })
                .child(agent_trigger)
        } else {
            div().min_w_0().child(agent_trigger)
        };

        let show_bell_dot = self.pending_approvals_visible && self.pending_approvals > 0;
        let mut bell_btn = div()
            .id("sidebar_notifications")
            .debug_selector(|| "sidebar_notifications".to_string())
            .relative()
            .size(px(30.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .hover(|s| s.bg(theme.mockup_row_hover))
            .cursor_pointer()
            .tooltip(crate::ui::pill::text_tooltip(
                "Pending approvals & notifications",
            ))
            .child(Self::tinted_icon("bell", 15.5, theme.mockup_text_muted));
        if show_bell_dot {
            bell_btn = bell_btn.child(
                div()
                    .absolute()
                    .top(px(5.0))
                    .right(px(5.0))
                    .size(px(6.5))
                    .rounded_full()
                    .bg(theme.accent_blue),
            );
        }
        if let Some(on_needs_you) = &handlers.on_needs_you {
            let on_needs_you = on_needs_you.clone();
            bell_btn = bell_btn.on_click(move |event, window, cx| on_needs_you(event, window, cx));
        }

        let mut search_btn = div()
            .id("sidebar_search")
            .debug_selector(|| "sidebar_search".to_string())
            .size(px(30.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .hover(|s| s.bg(theme.mockup_row_hover))
            .cursor_pointer()
            .tooltip(crate::ui::pill::text_tooltip("Search chats"))
            .child(Self::tinted_icon(
                "search",
                SEARCH_ICON,
                theme.mockup_text_muted,
            ));
        if let Some(on_search) = &handlers.on_search {
            let on_search = on_search.clone();
            search_btn = search_btn.on_click(move |event, window, cx| on_search(event, window, cx));
        }

        let mut new_chat = div()
            .id("sidebar_new_chat")
            .debug_selector(|| "sidebar_new_chat".to_string())
            .w_full()
            .h(px(32.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(ROW_GAP))
            .px(theme.space(ROW_PADDING_X))
            .rounded(px(ROW_RADIUS))
            .hover(|s| s.bg(theme.mockup_row_hover))
            .cursor_pointer()
            .child(Self::tinted_icon(
                "pencil",
                NEW_CHAT_ICON,
                theme.mockup_text,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("New chat"),
            );
        if let Some(on_new_chat) = &handlers.on_new_chat {
            let on_new_chat = on_new_chat.clone();
            new_chat = new_chat.on_click(move |event, window, cx| on_new_chat(event, window, cx));
        }

        let progress = self.search_progress.clamp(0.0, 1.0);
        let focus = self.search_focus_progress.clamp(0.0, 1.0);
        let show_search = self.search_open || progress > 0.001;
        let show_normal = !self.search_open || progress < 0.999;

        let mut header_row = div().relative().w_full().h(px(32.0));
        if show_normal {
            header_row = header_row.child(
                div()
                    .id("sidebar_header_actions")
                    .debug_selector(|| "sidebar_header_actions".to_string())
                    .absolute()
                    .top(px(0.0))
                    .right(px(0.0))
                    .left(px(0.0))
                    .h(px(32.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(4.0))
                    .opacity((1.0 - progress).clamp(0.0, 1.0))
                    .child(agent_trigger_wrap)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(2.0))
                            .child(bell_btn)
                            .child(search_btn),
                    ),
            );
        }
        if show_search {
            header_row = header_row.child(self.render_search_bar(theme, handlers, focus, reduced));
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space(6.0))
            .mb(theme.space(SEARCH_MARGIN_BOTTOM))
            .child(header_row)
            .child(new_chat)
    }

    /// Expanded inline chat search. Crossfades/slides over the normal header row
    /// while the spring progresses, and brightens with a focus ring once active.
    fn render_search_bar(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
        focus: f32,
        reduced: bool,
    ) -> AnyElement {
        let progress = self.search_progress.clamp(0.0, 1.0);
        let focus = focus.clamp(0.0, 1.0);

        let mut close_btn = div()
            .id("sidebar_search_close")
            .debug_selector(|| "sidebar_search_close".to_string())
            .size(px(28.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .flex()
            .items_center()
            .justify_center()
            .flex_none()
            .cursor_pointer()
            .hover(|s| s.bg(theme.mockup_row_hover))
            .tooltip(crate::ui::pill::text_tooltip("Close search"))
            .child(Self::tinted_icon(
                "x",
                13.0,
                motion::lerp_hsla(
                    theme.mockup_text_dim.into(),
                    theme.mockup_text.into(),
                    focus,
                )
                .into(),
            ));
        if let Some(on_search_close) = &handlers.on_search_close {
            let on_search_close = on_search_close.clone();
            close_btn =
                close_btn.on_click(move |event, window, cx| on_search_close(event, window, cx));
        }

        let query = self.search_query.as_str();
        let has_query = !query.is_empty();
        let placeholder = "Search chats...";
        let display_text: SharedString = if has_query {
            SharedString::from(query.to_string())
        } else {
            SharedString::from(placeholder)
        };
        let selection = crate::ui::modals::text_input::selected_range(
            query,
            self.search_cursor,
            self.search_anchor,
        );
        let mut highlights = Vec::new();
        if has_query && !selection.is_empty() {
            highlights.push((
                selection.clone(),
                HighlightStyle {
                    background_color: Some(theme.selection_tint().into()),
                    ..Default::default()
                },
            ));
        }
        let text = StyledText::new(display_text).with_highlights(highlights);

        let caret = div()
            .absolute()
            .left(px(self.search_caret_x))
            .top(px(3.0))
            .bottom(px(3.0))
            .w(px(1.5))
            .bg(motion::lerp_hsla(
                theme.mockup_text_muted.into(),
                theme.accent_blue().into(),
                focus,
            ));
        let caret_el: AnyElement = if reduced {
            caret.into_any_element()
        } else {
            caret
                .with_animation(
                    ElementId::Name("sidebar_search_caret".into()),
                    Animation::new(motion::BLINK_PERIOD).repeat(),
                    |el, phase| {
                        let elapsed =
                            Duration::from_secs_f32(phase * motion::BLINK_PERIOD.as_secs_f32());
                        el.opacity(if motion::blink_visible(elapsed) {
                            1.0
                        } else {
                            0.0
                        })
                    },
                )
                .into_any_element()
        };

        let show_caret = focus > 0.5 && selection.is_empty();
        let mut field = div()
            .id("sidebar_search_input_text")
            .debug_selector(|| "sidebar_search_input_text".to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(theme.font(SIDEBAR_TITLE_SIZE))
            .text_color(if has_query {
                theme.mockup_text
            } else {
                theme.mockup_text_dim
            })
            .child(text);
        if show_caret {
            field = field.child(caret_el);
        }

        let mut bar = div()
            .id("sidebar_search_bar")
            .debug_selector(|| "sidebar_search_bar".to_string())
            .absolute()
            .top(px(0.0))
            .right(px(0.0))
            .left(px(8.0 * (1.0 - progress)))
            .h(px(32.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(8.0))
            .px(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .border_1()
            .border_color(Hsla::from(theme.mockup_accent_border).opacity(focus))
            .bg(motion::lerp_hsla(
                theme.mockup_pill.into(),
                theme.mockup_seg_active.into(),
                focus,
            ))
            .opacity(progress)
            .child(Self::tinted_icon(
                "search",
                SEARCH_ICON,
                motion::lerp_hsla(
                    theme.mockup_text_muted.into(),
                    theme.accent_blue().into(),
                    focus,
                )
                .into(),
            ))
            .child(field)
            .child(close_btn);
        if let Some(handle) = &self.search_focus_handle {
            bar = bar.track_focus(handle);
        }
        bar.into_any_element()
    }

    /// Projects header: compact muted label + `+` button to add a project directory.
    fn render_projects_header(&self, theme: &HermesTheme, handlers: &SidebarHandlers) -> Div {
        let mut add_btn = div()
            .id("sidebar_add_project")
            .debug_selector(|| "sidebar_add_project".to_string())
            .size(px(22.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(theme.mockup_row_hover))
            .child(Self::tinted_icon("plus", 13.0, theme.mockup_text_muted));
        if let Some(on_add) = &handlers.on_add_project {
            let on_add = on_add.clone();
            add_btn = add_btn.on_click(move |event, window, cx| on_add(event, window, cx));
        }

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .px(theme.space(ROW_PADDING_X))
            .pt(theme.space(4.0))
            .pb(theme.space(2.0))
            .child(
                div()
                    .flex_1()
                    .text_size(theme.font(SIDEBAR_HEADER_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("Projects"),
            )
            .child(add_btn)
    }

    /// Registered project header row: shows folder/cloud icon, name, optional
    /// running dot or chat count, hover remove button (inactive projects), and
    /// collapse chevron. Tech stack badge is intentionally omitted.
    #[allow(clippy::too_many_arguments)]
    fn render_registered_project_row(
        &self,
        theme: &HermesTheme,
        project: &SidebarProject,
        is_active: bool,
        is_collapsed: bool,
        session_count: usize,
        any_running: bool,
        reduced: bool,
        handlers: &SidebarHandlers,
    ) -> Stateful<Div> {
        let icon_color = if is_active && !is_collapsed {
            theme.accent_blue
        } else if is_active {
            theme.mockup_text
        } else {
            theme.mockup_text_dim
        };
        let text_color = if is_active {
            theme.mockup_text
        } else {
            theme.mockup_session_inactive
        };

        let is_cloud = project.is_cloud || is_cloud_project_location(&project.path, &project.stack);
        let open_progress = self
            .folder_open_progress
            .get(&project.path)
            .copied()
            .unwrap_or(if is_collapsed { 0.0 } else { 1.0 })
            .clamp(0.0, 1.0);
        let folder_visual: AnyElement = if is_cloud {
            Self::tinted_icon("cloud", PROJECT_ICON, icon_color).into_any_element()
        } else {
            div()
                .relative()
                .size(px(PROJECT_ICON))
                .flex_none()
                .when(open_progress < 0.99, |el| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .opacity(1.0 - open_progress)
                            .child(Self::tinted_icon("folder", PROJECT_ICON, icon_color)),
                    )
                })
                .when(open_progress > 0.01, |el| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .opacity(open_progress)
                            .mt(theme.space(-(1.0 - open_progress)))
                            .child(Self::tinted_icon("folder-open", PROJECT_ICON, icon_color)),
                    )
                })
                .into_any_element()
        };

        let mut row = Self::mockup_row(theme)
            .id(SharedString::from(format!("sidebar_proj_{}", project.id)))
            .group("sidebar_project_group")
            .cursor_pointer()
            .child(folder_visual);

        if let Some(on_ctx) = &handlers.on_project_context_menu {
            let on_ctx = on_ctx.clone();
            let path = project.path.clone();
            row = row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                on_ctx(path.clone(), event.position, window, cx);
            });
        }

        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                .text_color(text_color)
                .child(project.name.clone()),
        );

        if !is_active {
            row = row.child(
                div()
                    .flex_none()
                    .opacity(0.0)
                    .group_hover("sidebar_project_group", |s| s.opacity(1.0))
                    .child({
                        let mut remove = div()
                            .id(SharedString::from(format!(
                                "sidebar_proj_rm_{}",
                                project.id
                            )))
                            .size(px(18.0))
                            .rounded(px(crate::theme::RadiusTokens::XS))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .tooltip(crate::ui::pill::text_tooltip("Remove project"))
                            .hover(|s| s.bg(theme.mockup_hover))
                            .child(Self::tinted_icon("x", 11.0, theme.mockup_text_dim));
                        if let Some(on_remove) = &handlers.on_remove_project {
                            let on_remove = on_remove.clone();
                            let path = project.path.clone();
                            remove = remove.on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                on_remove(path.clone(), event, window, cx);
                            });
                        }
                        remove
                    }),
            );
        }

        if any_running {
            let dot = div()
                .size(px(RUNNING_DOT))
                .rounded_full()
                .bg(theme.accent_blue);
            let indicator = if reduced {
                dot.into_any_element()
            } else {
                dot.with_animation(
                    SharedString::from(format!("sidebar_proj_pl_{}", project.id)),
                    Animation::new(motion::PULSE_PERIOD).repeat(),
                    |el, phase| {
                        let elapsed =
                            Duration::from_secs_f32(phase * motion::PULSE_PERIOD.as_secs_f32());
                        el.opacity(motion::pulse_opacity(elapsed))
                    },
                )
                .into_any_element()
            };
            row = row.child(indicator);
        } else {
            let _ = session_count;
        }

        if let Some(on_toggle) = &handlers.on_toggle_project_group {
            let on_toggle = on_toggle.clone();
            let key = project.path.clone();
            row = row.on_click(move |event, window, cx| on_toggle(key.clone(), event, window, cx));
        } else if let Some(on_select) = &handlers.on_select_project {
            let on_select = on_select.clone();
            let path = project.path.clone();
            row = row.on_click(move |event, window, cx| on_select(path.clone(), event, window, cx));
        }
        row
    }

    fn render_project_show_more_row(
        theme: &HermesTheme,
        element_id: &str,
        toggle_key: &str,
        remaining: usize,
        expanded: bool,
        handlers: &SidebarHandlers,
    ) -> Stateful<Div> {
        let label = if expanded {
            "Show less".to_string()
        } else {
            format!("+ Show {remaining} more")
        };
        let mut row = div()
            .id(SharedString::from(format!(
                "sidebar_proj_more_{element_id}"
            )))
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .pl(theme.space(SESSION_ROW_INDENT))
            .pr(theme.space(ROW_PADDING_X))
            .h(px(SESSION_ROW_HEIGHT))
            .rounded(px(ROW_RADIUS))
            .cursor_pointer()
            .hover(|s| s.bg(theme.mockup_row_hover))
            .text_size(theme.font(12.5))
            .text_color(theme.mockup_text_dim)
            .child(label);
        if let Some(on_toggle_chats) = &handlers.on_toggle_project_chats {
            let on_toggle_chats = on_toggle_chats.clone();
            let key = toggle_key.to_string();
            row = row.on_click(move |event, window, cx| {
                on_toggle_chats(key.clone(), event, window, cx);
            });
        }
        row
    }

    /// Empty-project CTA row when no HEX project is active yet.
    fn render_no_project_row(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
    ) -> Stateful<Div> {
        let mut row = Self::mockup_row(theme)
            .id("sidebar_empty_add_project")
            .cursor_pointer()
            .bg(theme.mockup_row_hover)
            .child(Self::tinted_icon("plus", PROJECT_ICON, theme.accent_blue))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                    .text_color(theme.mockup_text)
                    .child("Add a project..."),
            );
        if let Some(on_add) = &handlers.on_add_project {
            let on_add = on_add.clone();
            row = row.on_click(move |event, window, cx| on_add(event, window, cx));
        }
        row
    }

    /// Project `.row`: folder 16 (`#e6e6e6` expanded / `#9a9a9a` collapsed) ·
    /// name flex-1 · count 13 `#858585` or pulsing 7px accent dot when a
    /// session is running · chevron 14. Clicking toggles the group.
    fn render_project_row(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
        session_count: usize,
        any_running: bool,
        reduced: bool,
    ) -> Stateful<Div> {
        let running_indicator = if any_running {
            let dot = div()
                .size(px(RUNNING_DOT))
                .rounded_full()
                .bg(theme.accent_blue);
            if reduced {
                Some(dot.into_any_element())
            } else {
                Some(
                    dot.with_animation(
                        "sidebar_project_pl",
                        Animation::new(motion::PULSE_PERIOD).repeat(),
                        |el, phase| {
                            let elapsed =
                                Duration::from_secs_f32(phase * motion::PULSE_PERIOD.as_secs_f32());
                            el.opacity(motion::pulse_opacity(elapsed))
                        },
                    )
                    .into_any_element(),
                )
            }
        } else {
            let _ = session_count;
            None
        };

        let active_icon = project_icon_name(self.active_project_is_cloud());
        let mut row = Self::mockup_row(theme)
            .id("sidebar_project_row")
            .cursor_pointer()
            .child(Self::tinted_icon(
                active_icon,
                PROJECT_ICON,
                if self.projects_collapsed {
                    theme.mockup_text_muted
                } else {
                    theme.mockup_text
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                    .text_color(theme.mockup_text)
                    .child(self.workspace_name.clone()),
            )
            .when_some(running_indicator, |r, dot| r.child(dot));
        if let Some(on_toggle_project) = &handlers.on_toggle_project {
            let on_toggle_project = on_toggle_project.clone();
            row = row.on_click(move |event, window, cx| on_toggle_project(event, window, cx));
        }
        row
    }

    /// Session `.row`, padding-left 18: 16px leading slot (empty, or braille
    /// spinner mono 13 `#7aa7ff` centered when running) · title 14.5 ellipsis
    /// (`#e6e6e6` on the `.act` row, else `#bdbdbd`) · chip right.
    fn render_session_row(
        &self,
        theme: &HermesTheme,
        session: &SessionItem,
        handlers: &SidebarHandlers,
        reduced: bool,
    ) -> Stateful<Div> {
        self.render_session_row_inner(theme, session, handlers, reduced, true)
    }

    fn render_recent_session_row(
        &self,
        theme: &HermesTheme,
        session: &SessionItem,
        handlers: &SidebarHandlers,
        reduced: bool,
    ) -> Stateful<Div> {
        self.render_session_row_inner(theme, session, handlers, reduced, false)
    }

    fn render_session_row_inner(
        &self,
        theme: &HermesTheme,
        session: &SessionItem,
        handlers: &SidebarHandlers,
        reduced: bool,
        indented: bool,
    ) -> Stateful<Div> {
        let is_active = self.session_list.selected_session_id.as_deref() == Some(&session.id);
        let running = self.running_sessions.contains(&session.id);
        let chip = session_chip(self.review_sessions.contains(&session.id));
        let hover_bg = if is_active {
            theme.mockup_seg_active
        } else {
            theme.mockup_pill_hover
        };

        let slot = if running {
            let glyph = div()
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme.font_mono()[0].clone())
                .text_size(theme.font(MockupTypeScale::SPINNER_SIZE))
                .text_color(theme.accent_blue);
            if reduced {
                glyph
                    .child(motion::spinner_frame(Duration::ZERO).to_string())
                    .into_any_element()
            } else {
                glyph
                    .with_animation(
                        ElementId::Name(SharedString::from(format!("sidebar_sp_{}", session.id))),
                        Animation::new(motion::SPIN_PERIOD).repeat(),
                        |el, phase| {
                            let elapsed =
                                Duration::from_secs_f32(phase * motion::SPIN_PERIOD.as_secs_f32());
                            el.child(motion::spinner_frame(elapsed).to_string())
                        },
                    )
                    .into_any_element()
            }
        } else {
            div().into_any_element()
        };

        let mut row = Self::mockup_row(theme)
            .id(SharedString::from(format!(
                "sidebar_session_{}",
                session.id
            )))
            .group("sidebar_session_row")
            .relative()
            .overflow_hidden()
            .h(px(SESSION_ROW_HEIGHT))
            .py(theme.space(0.0))
            .cursor_pointer()
            .when(indented, |s| s.pl(theme.space(16.0)))
            .when(is_active, |s| s.bg(theme.mockup_seg_active))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                    .when(is_active, |s| s.text_color(theme.mockup_text))
                    .when(!is_active, |s| s.text_color(theme.mockup_session_inactive))
                    .when(session.is_pinned, |s| s.font_weight(FontWeight::MEDIUM))
                    .child(session.title.clone()),
            )
            .when(session.has_draft, |s| {
                let draft_selector = format!("sidebar_session_draft_{}", session.id);
                s.child(
                    div()
                        .id(SharedString::from(draft_selector.clone()))
                        .debug_selector(move || draft_selector.clone())
                        .size(px(6.0))
                        .rounded_full()
                        .flex_none()
                        .bg(theme.accent_blue())
                        .tooltip(crate::ui::pill::text_tooltip("Unsaved draft")),
                )
            })
            .when(running, |s| {
                s.child(
                    div()
                        .w(px(SESSION_SLOT))
                        .h(px(SESSION_SLOT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .child(slot),
                )
            })
            .child(
                // Hover gradient + action button overlay: takes zero layout width
                // until hovered, then fades the right edge of the title smoothly.
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .opacity(0.0)
                    .group_hover("sidebar_session_row", |s| s.opacity(1.0))
                    .child(div().w(px(28.0)).h_full().bg(linear_gradient(
                        90.0,
                        linear_color_stop(gpui::Hsla::from(hover_bg).opacity(0.0), 0.0),
                        linear_color_stop(hover_bg, 1.0),
                    )))
                    .child(
                        div()
                            .h_full()
                            .pl(theme.space(2.0))
                            .pr(theme.space(8.0))
                            .rounded_r(px(ROW_RADIUS))
                            .bg(hover_bg)
                            .flex()
                            .flex_row()
                            .items_center()
                            .child({
                                let mut more = div()
                                    .id(SharedString::from(format!("sidebar_more_{}", session.id)))
                                    .cursor_pointer()
                                    .child(Self::tinted_icon(
                                        "more",
                                        CHEVRON_ICON,
                                        theme.mockup_text_dim,
                                    ));
                                if let Some(on_session_actions) = &handlers.on_session_actions {
                                    let on_session_actions = on_session_actions.clone();
                                    let id = session.id.clone();
                                    more = more.on_click(move |event, window, cx| {
                                        cx.stop_propagation();
                                        on_session_actions(id.clone(), event, window, cx);
                                    });
                                }
                                more
                            }),
                    ),
            )
            .when(session.is_cloud, |r| {
                r.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .child(Self::tinted_icon("cloud", 13.0, theme.mockup_text_dim)),
                )
            })
            .when_some(chip, |r, (chip_label, chip_accent)| {
                r.child(
                    div()
                        .flex_none()
                        .text_size(theme.font(MockupTypeScale::CHIP_SIZE))
                        .line_height(px(MockupTypeScale::CHIP_LINE_HEIGHT))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .px_2()
                        .when(chip_accent, |c| {
                            c.text_color(theme.accent_blue)
                                .bg(theme.mockup_accent_chip_bg)
                        })
                        .when(!chip_accent, |c| {
                            c.text_color(theme.mockup_text_muted).bg(theme.mockup_chip)
                        })
                        .child(chip_label),
                )
            });
        if let Some(on_select_session) = &handlers.on_select_session {
            let on_select_session = on_select_session.clone();
            let id = session.id.clone();
            row = row.on_click(move |event, window, cx| {
                on_select_session(id.clone(), event, window, cx)
            });
        }
        if let Some(on_ctx) = &handlers.on_session_context_menu {
            let on_ctx = on_ctx.clone();
            let id = session.id.clone();
            row = row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                on_ctx(id.clone(), event.position, window, cx);
            });
        }
        row
    }

    /// Archived sessions keep their transcripts but leave the active list;
    /// the only action is unarchive.
    fn render_archived_row(
        &self,
        theme: &HermesTheme,
        session: &SessionItem,
        handlers: &SidebarHandlers,
    ) -> Stateful<Div> {
        let mut row = Self::mockup_row(theme)
            .id(SharedString::from(format!(
                "sidebar_archived_{}",
                session.id
            )))
            .group("sidebar_archived_row")
            .cursor_pointer()
            .pl(theme.space(SESSION_ROW_INDENT))
            .opacity(0.7)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                    .text_color(theme.mockup_session_inactive)
                    .child(session.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .opacity(0.0)
                    .group_hover("sidebar_archived_row", |s| s.opacity(1.0))
                    .child(Self::tinted_icon(
                        "retry",
                        CHEVRON_ICON,
                        theme.mockup_text_dim,
                    )),
            );
        if let Some(on_session_actions) = &handlers.on_session_actions {
            let on_session_actions = on_session_actions.clone();
            let id = session.id.clone();
            row = row.on_click(move |event, window, cx| {
                on_session_actions(id.clone(), event, window, cx)
            });
        }
        row
    }

    /// Left 48px icon rail for top-level app modes (Chats, Notebooks, Teams,
    /// Extensions, Tasks) and the Needs-you alert bell.
    fn render_icon_rail(&self, theme: &HermesTheme, handlers: &SidebarHandlers) -> Stateful<Div> {
        let chats_active = !self.notebooks_active
            && !self.team_active
            && !self.extensions_active
            && !self.tasks_active;

        let chats_btn = self.rail_icon_button(
            theme,
            "sidebar_rail_chats",
            "chat",
            "Chats",
            chats_active,
            false,
            handlers.on_new_chat.clone(),
        );
        let notebooks_btn = self.rail_icon_button(
            theme,
            "feature_notebooks",
            "notebooks",
            "Notebooks",
            self.notebooks_active,
            false,
            handlers.on_notebooks.clone(),
        );
        let teams_btn = self.rail_icon_button(
            theme,
            "feature_teams",
            "team",
            "Teams",
            self.team_active,
            false,
            handlers.on_teams.clone(),
        );
        let extensions_btn = self.rail_icon_button(
            theme,
            "feature_extensions",
            "extensions",
            "Extensions",
            self.extensions_active,
            false,
            handlers.on_extensions.clone(),
        );
        let tasks_btn = self.rail_icon_button(
            theme,
            "feature_tasks",
            "bolt",
            "Tasks",
            self.tasks_active,
            false,
            handlers.on_tasks.clone(),
        );
        let needs_you_btn = self.rail_icon_button(
            theme,
            "feature_needs_you_row",
            "bell",
            "Needs you",
            false,
            self.pending_approvals_visible && self.pending_approvals > 0,
            handlers.on_needs_you.clone(),
        );

        let mut bottom = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space(4.0))
            .child(needs_you_btn);
        if !self.is_chats_mode() {
            let settings_btn = self.rail_icon_button(
                theme,
                "sidebar_settings_gear",
                "settings",
                "Settings",
                self.settings_open,
                false,
                handlers.on_settings.clone(),
            );
            let account_btn = self.rail_icon_button(
                theme,
                "sidebar_account_gear",
                "device",
                "Account",
                false,
                false,
                handlers.on_account.clone(),
            );
            bottom = bottom.child(settings_btn).child(account_btn);
        }

        div()
            .id("sidebar_icon_rail")
            .debug_selector(|| "sidebar_icon_rail".to_string())
            .w(px(SIDEBAR_RAIL_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .py(theme.space(SIDEBAR_PADDING_TOP))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(theme.space(4.0))
                    .child(chats_btn)
                    .child(notebooks_btn)
                    .child(teams_btn)
                    .child(extensions_btn)
                    .child(tasks_btn),
            )
            .child(bottom)
    }

    fn rail_icon_button(
        &self,
        theme: &HermesTheme,
        id: &str,
        icon: &str,
        tooltip_label: &str,
        active: bool,
        badge_dot: bool,
        on_click: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    ) -> Stateful<Div> {
        let debug_id = id.to_string();
        let tooltip_label = tooltip_label.to_string();
        let tint = if active {
            theme.mockup_text_bright
        } else {
            theme.mockup_text_dim
        };
        let mut btn = div()
            .id(SharedString::from(debug_id.clone()))
            .debug_selector(move || debug_id)
            .tooltip(crate::ui::pill::text_tooltip(tooltip_label))
            .relative()
            .size(px(36.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(active, |this| this.bg(theme.mockup_seg_active))
            .when(!active, |this| this.hover(|s| s.bg(theme.mockup_row_hover)))
            .child(Self::tinted_icon(icon, FEATURE_ICON, tint));
        if badge_dot {
            btn = btn.child(
                div()
                    .absolute()
                    .top(px(5.0))
                    .right(px(5.0))
                    .size(px(7.0))
                    .rounded_full()
                    .bg(theme.accent_blue),
            );
        }
        if let Some(on_click) = on_click {
            btn = btn.on_click(move |event, window, cx| on_click(event, window, cx));
        }
        btn
    }

    /// Account footer: padding 12px 8px 0, gap 10: avatar 30 circle `#262626`
    /// letter 13 · column lh18 (name 14 `#e6e6e6`, sub 12 `#858585`) · gear 16.
    fn render_account_footer(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
    ) -> Stateful<Div> {
        let avatar_content =
            if self.account_label.trim().is_empty() || self.account_label == "Account" {
                Self::tinted_icon("device", 14.0, theme.mockup_text_muted).into_any_element()
            } else {
                let initial = self
                    .account_label
                    .chars()
                    .find(|c| c.is_alphanumeric())
                    .map(|c| c.to_ascii_uppercase().to_string())
                    .unwrap_or_else(|| "H".to_string());
                div().child(initial).into_any_element()
            };

        let mut gear = div()
            .id("sidebar_account_footer_settings")
            .debug_selector(|| "sidebar_account_footer_settings".to_string())
            .tooltip(crate::ui::pill::text_tooltip("Settings"))
            .flex_none()
            .p(theme.space(6.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .cursor_pointer()
            .hover(|s| {
                s.bg(theme.mockup_row_hover)
                    .text_color(theme.mockup_text_bright)
            })
            .active(|s| s.opacity(0.72))
            .child(Self::tinted_icon("settings", 18.0, theme.mockup_text_dim));
        if let Some(on_settings) = &handlers.on_settings {
            let on_settings = on_settings.clone();
            gear = gear
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    on_settings(event, window, cx);
                });
        }

        let mut row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(ACCOUNT_GAP))
            .px(theme.space(ACCOUNT_PADDING_X))
            .pt(theme.space(ACCOUNT_PADDING_TOP))
            .id("sidebar_account_gear")
            .debug_selector(|| "sidebar_account_gear".to_string())
            .tooltip(crate::ui::pill::text_tooltip("Account & settings"))
            .cursor_pointer()
            .child(
                div()
                    .size(px(AVATAR))
                    .rounded_full()
                    .bg(theme.mockup_seg_active)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(theme.font(MockupTypeScale::AVATAR_SIZE))
                    .text_color(theme.mockup_text_base)
                    .child(avatar_content),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(MockupTypeScale::ACCOUNT_LINE_HEIGHT))
                    .child(
                        div()
                            .text_size(theme.font(MockupTypeScale::ACCOUNT_NAME_SIZE))
                            .text_color(theme.mockup_text)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.account_label.clone()),
                    )
                    .child(
                        div()
                            .text_size(theme.font(MockupTypeScale::ACCOUNT_SUB_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(self.account_sub.clone()),
                    ),
            )
            .child(gear);
        if let Some(on_account) = &handlers.on_account {
            let on_account = on_account.clone();
            row = row.on_click(move |event, window, cx| on_account(event, window, cx));
        } else if let Some(on_settings) = &handlers.on_settings {
            let on_settings = on_settings.clone();
            row = row.on_click(move |event, window, cx| on_settings(event, window, cx));
        }
        row
    }

    /// Renders the mockup 296px sidebar.
    pub fn render(&self, theme: &HermesTheme) -> Div {
        self.render_with_width(theme, &SidebarHandlers::default(), SIDEBAR_WIDTH, true)
    }

    /// Renders the sidebar with the interactive handlers `ChatView` wires to
    /// real backend operations.
    pub fn render_with_actions(&self, theme: &HermesTheme, handlers: &SidebarHandlers) -> Div {
        self.render_with_width(theme, handlers, SIDEBAR_WIDTH, true)
    }

    /// Standalone 48px icon rail, kept permanently visible on the left edge.
    pub fn render_rail(&self, theme: &HermesTheme, handlers: &SidebarHandlers) -> Stateful<Div> {
        self.render_icon_rail(theme, handlers)
    }

    /// Standalone project/chat drawer (without the 48px icon rail).
    pub fn render_drawer_with_width(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
        drawer_width: f32,
        reduced: bool,
    ) -> Div {
        let mut root = div()
            .debug_selector(|| "sidebar_drawer".to_string())
            .w(px(drawer_width))
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .flex_none()
            .overflow_hidden()
            // Backdrop comes from workspace_row/sidebar_content so the main card's
            // left shadow blur isn't painted over below HEADER_HEIGHT.
            .font_family(theme.font_sans()[0].clone());

        if !self.is_chats_mode() {
            return root;
        }

        // Active rows honor the live search query and exclude archived
        // sessions (both driven by SessionListView::filter_sessions).
        let mut ordered: Vec<&SessionItem> = self.session_list.filter_sessions();
        ordered.sort_by(|a, b| {
            b.is_pinned
                .cmp(&a.is_pinned)
                .then_with(|| b.effective_timestamp().cmp(&a.effective_timestamp()))
                .then_with(|| a.id.cmp(&b.id))
        });
        let archived: Vec<&SessionItem> = if self
            .session_list
            .sessions
            .iter()
            .any(|s| s.is_archived && self.session_list.harness_allows(s))
        {
            self.session_list
                .sessions
                .iter()
                .filter(|s| s.is_archived && self.session_list.harness_allows(s))
                .collect()
        } else {
            Vec::new()
        };

        let project_list =
            self.render_project_list_inner(theme, handlers, ordered, archived, reduced);

        let mut drawer = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .pt(theme.space(4.0))
            .px(theme.space(SIDEBAR_PADDING_X))
            .pb(theme.space(SIDEBAR_PADDING_BOTTOM))
            .child(self.render_top_header(theme, handlers, reduced))
            .child(project_list);
        if let Some(status_bar) = self.render_connection_status_strip(theme, handlers) {
            drawer = drawer.child(status_bar);
        }
        drawer = drawer.child(self.render_account_footer(theme, handlers));
        root = root.child(drawer);
        root
    }

    fn render_connection_status_strip(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
    ) -> Option<Stateful<Div>> {
        if !matches!(
            self.provider_status.state,
            ProviderState::Reconnecting | ProviderState::Offline
        ) {
            return None;
        }
        let is_offline = self.provider_status.state == ProviderState::Offline;
        let label = if is_offline {
            "Runtime offline"
        } else {
            "Reconnecting…"
        };
        let mut strip = div()
            .id("sidebar_connection_status")
            .debug_selector(|| "sidebar_connection_status".to_string())
            .w_full()
            .mt(theme.space(4.0))
            .px(theme.space(8.0))
            .py(theme.space(5.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(theme.space(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(6.0))
                    .min_w_0()
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .flex_none()
                            .bg(self.provider_status.state.dot_color(theme)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text_muted)
                            .child(label),
                    ),
            );
        if is_offline {
            if let Some(on_retry) = &handlers.on_retry_connect {
                let on_retry = on_retry.clone();
                strip = strip.child(
                    div()
                        .id("sidebar_retry_connect")
                        .debug_selector(|| "sidebar_retry_connect".to_string())
                        .px(theme.space(6.0))
                        .py(theme.space(2.0))
                        .rounded(px(crate::theme::RadiusTokens::SM))
                        .bg(theme.mockup_pill)
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.mockup_pill_hover))
                        .on_click(move |event, window, cx| on_retry(event, window, cx))
                        .child("Retry"),
                );
            }
        }
        Some(strip)
    }

    fn render_project_list_inner(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
        ordered: Vec<&SessionItem>,
        archived: Vec<&SessionItem>,
        reduced: bool,
    ) -> Stateful<Div> {
        let mut project_list = div()
            .id("sidebar_project_list")
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(theme.space(1.0))
            .overflow_y_scroll()
            .child(self.render_projects_header(theme, handlers));

        if let Some(error) = &self.session_list_error {
            let mut retry_row = div()
                .id("sidebar_sessions_retry")
                .debug_selector(|| "sidebar_sessions_retry".to_string())
                .w_full()
                .px(theme.space(ROW_PADDING_X))
                .py(theme.space(6.0))
                .rounded(px(ROW_RADIUS))
                .bg(theme.mockup_diff_del_bg)
                .border_1()
                .border_color(theme.mockup_border)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(theme.space(6.0))
                .tooltip(crate::ui::pill::text_tooltip(error.clone()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(11.5))
                        .text_color(theme.rose_fg())
                        .child("Could not load chats"),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(theme.font(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent_blue())
                        .child("Retry"),
                );
            if let Some(on_retry) = &handlers.on_retry_sessions {
                let on_retry = on_retry.clone();
                retry_row = retry_row
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| on_retry(event, window, cx));
            }
            project_list = project_list.child(retry_row);
        }

        let ordered_empty = ordered.is_empty();
        if ordered_empty && !self.session_list.search_query.trim().is_empty() {
            project_list = project_list.child(
                div()
                    .id("sidebar_no_search_results")
                    .debug_selector(|| "sidebar_no_search_results".to_string())
                    .w_full()
                    .px(theme.space(ROW_PADDING_X))
                    .py(theme.space(8.0))
                    .rounded(px(ROW_RADIUS))
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_dim)
                    .child("No matching chats"),
            );
        }
        let mut recents: Vec<&SessionItem> = Vec::new();
        if !self.projects.is_empty() {
            let active_path = self.active_project_path.as_deref();
            fn norm_path(p: &str) -> &str {
                let t = p.trim();
                let s = t.trim_end_matches('/');
                if s.is_empty() && !t.is_empty() {
                    "/"
                } else {
                    s
                }
            }
            let mut path_to_idx: HashMap<&str, usize> = HashMap::with_capacity(self.projects.len());
            let mut grouped: Vec<(&SidebarProject, bool, Vec<&SessionItem>)> =
                Vec::with_capacity(self.projects.len());

            for (idx, project) in self.projects.iter().enumerate() {
                let is_active = active_path == Some(project.path.as_str())
                    || (active_path.is_none() && project.name == self.workspace_name);
                path_to_idx.insert(norm_path(&project.path), idx);
                grouped.push((project, is_active, Vec::new()));
            }

            for s in ordered {
                let cwd = norm_path(s.cwd.as_deref().unwrap_or(""));
                if !cwd.is_empty() {
                    if let Some(&idx) = path_to_idx.get(cwd) {
                        grouped[idx].2.push(s);
                        continue;
                    }
                }
                recents.push(s);
            }

            let visible_projects = if self.projects_list_expanded {
                grouped.len()
            } else {
                grouped.len().min(PROJECTS_LIST_FOLD_LIMIT)
            };

            for (project, is_active, project_sessions) in grouped.into_iter().take(visible_projects)
            {
                let proj_running = project_sessions
                    .iter()
                    .any(|s| self.running_sessions.contains(&s.id));
                let is_collapsed = self.collapsed_projects.contains(&project.path);
                let is_expanded = self.expanded_project_chats.contains(&project.path);

                project_list = project_list.child(self.render_registered_project_row(
                    theme,
                    project,
                    is_active,
                    is_collapsed,
                    project_sessions.len(),
                    proj_running,
                    reduced,
                    handlers,
                ));

                let open_progress = self
                    .folder_open_progress
                    .get(&project.path)
                    .copied()
                    .unwrap_or(if is_collapsed { 0.0 } else { 1.0 });

                if open_progress > 0.01 && !project_sessions.is_empty() {
                    let visible_limit = if is_expanded {
                        project_sessions.len()
                    } else {
                        project_sessions.len().min(PROJECT_CHAT_FOLD_LIMIT)
                    };
                    let has_more = project_sessions.len() > PROJECT_CHAT_FOLD_LIMIT;
                    let total_rows = visible_limit + usize::from(has_more);
                    let full_height = total_rows as f32 * SESSION_ROW_HEIGHT
                        + total_rows.saturating_sub(1) as f32 * 1.0;
                    let mut children_box = div()
                        .w_full()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap(theme.space(1.0));
                    if open_progress < 0.999 {
                        children_box = children_box
                            .max_h(px(full_height * open_progress))
                            .opacity(open_progress);
                    }
                    for session in project_sessions.iter().take(visible_limit) {
                        children_box = children_box
                            .child(self.render_session_row(theme, session, handlers, reduced));
                    }
                    if has_more {
                        let remaining = project_sessions.len() - PROJECT_CHAT_FOLD_LIMIT;
                        children_box = children_box.child(Self::render_project_show_more_row(
                            theme,
                            &project.id,
                            &project.path,
                            remaining,
                            is_expanded,
                            handlers,
                        ));
                    }
                    project_list = project_list.child(children_box);
                } else if open_progress > 0.01
                    && project_sessions.is_empty()
                    && self.session_list.search_query.is_empty()
                {
                    let mut empty_row = div()
                        .id(SharedString::from(format!(
                            "sidebar_proj_empty_{}",
                            project.id
                        )))
                        .debug_selector({
                            let id = project.id.clone();
                            move || format!("sidebar_proj_empty_{id}")
                        })
                        .w_full()
                        .h(px(SESSION_ROW_HEIGHT))
                        .pl(theme.space(SESSION_ROW_INDENT))
                        .pr(theme.space(ROW_PADDING_X))
                        .rounded(px(ROW_RADIUS))
                        .flex()
                        .flex_row()
                        .items_center()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_dim)
                        .child("No chats yet — start one");
                    if is_active {
                        if let Some(on_new_chat) = &handlers.on_new_chat {
                            let on_new_chat = on_new_chat.clone();
                            empty_row = empty_row
                                .cursor_pointer()
                                .hover(|s| {
                                    s.bg(theme.mockup_row_hover).text_color(theme.mockup_text)
                                })
                                .on_click(move |event, window, cx| on_new_chat(event, window, cx));
                        }
                    }
                    project_list = project_list.child(empty_row);
                }
            }

            if self.projects.len() > PROJECTS_LIST_FOLD_LIMIT {
                let mut more_projects = Self::mockup_row(theme)
                    .id("sidebar_projects_show_more")
                    .cursor_pointer()
                    .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child(if self.projects_list_expanded {
                        "Show less"
                    } else {
                        "Show more"
                    });
                if let Some(on_toggle_list) = &handlers.on_toggle_projects_list {
                    let on_toggle_list = on_toggle_list.clone();
                    more_projects = more_projects.on_click(move |event, window, cx| {
                        on_toggle_list(event, window, cx);
                    });
                }
                project_list = project_list.child(more_projects);
            }
        } else if !self.has_active_project {
            project_list = project_list.child(self.render_no_project_row(theme, handlers));
            recents = ordered;
        } else {
            let mut project_sessions: Vec<&SessionItem> = Vec::new();
            for s in ordered {
                if s.cwd.as_deref().unwrap_or("").trim().is_empty() {
                    recents.push(s);
                } else {
                    project_sessions.push(s);
                }
            }
            let proj_running = project_sessions
                .iter()
                .any(|s| self.running_sessions.contains(&s.id));
            project_list = project_list.child(self.render_project_row(
                theme,
                handlers,
                project_sessions.len(),
                proj_running,
                reduced,
            ));
            let open_progress = self
                .folder_open_progress
                .get("__active__")
                .copied()
                .unwrap_or(if self.projects_collapsed { 0.0 } else { 1.0 });
            if open_progress > 0.01 && !project_sessions.is_empty() {
                let is_expanded = self.expanded_project_chats.contains("__active__");
                let visible_limit = if is_expanded {
                    project_sessions.len()
                } else {
                    project_sessions.len().min(PROJECT_CHAT_FOLD_LIMIT)
                };
                let has_more = project_sessions.len() > PROJECT_CHAT_FOLD_LIMIT;
                let total_rows = visible_limit + usize::from(has_more);
                let full_height = total_rows as f32 * SESSION_ROW_HEIGHT
                    + total_rows.saturating_sub(1) as f32 * 1.0;
                let mut children_box = div()
                    .w_full()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(theme.space(1.0));
                if open_progress < 0.999 {
                    children_box = children_box
                        .max_h(px(full_height * open_progress))
                        .opacity(open_progress);
                }
                for session in project_sessions.iter().take(visible_limit) {
                    children_box = children_box
                        .child(self.render_session_row(theme, session, handlers, reduced));
                }
                if has_more {
                    let remaining = project_sessions.len() - PROJECT_CHAT_FOLD_LIMIT;
                    children_box = children_box.child(Self::render_project_show_more_row(
                        theme,
                        "__active__",
                        "__active__",
                        remaining,
                        is_expanded,
                        handlers,
                    ));
                }
                project_list = project_list.child(children_box);
            }
        }

        if !self.worktrees.is_empty() {
            let mut block = div()
                .w_full()
                .mt(theme.space(crate::theme::SpaceTokens::MD))
                .flex()
                .flex_col()
                .gap(theme.space(crate::theme::SpaceTokens::XS))
                .child(
                    div()
                        .w_full()
                        .px(theme.space(ROW_PADDING_X))
                        .pb(theme.space(crate::theme::SpaceTokens::XS))
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_size(theme.font(SIDEBAR_HEADER_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child("Worktrees")
                        .when(handlers.on_manage_worktrees.is_some(), |row| {
                            let on_manage = handlers.on_manage_worktrees.clone();
                            row.child(
                                div()
                                    .id("sidebar_worktrees_manage")
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme.mockup_text))
                                    .child("Manage")
                                    .when_some(on_manage, |button, on_manage| {
                                        button.on_click(move |event, window, cx| {
                                            on_manage(event, window, cx)
                                        })
                                    }),
                            )
                        }),
                );
            for worktree in &self.worktrees {
                let on_select = handlers.on_select_worktree.clone();
                let path = worktree.path.clone();
                let selector = format!(
                    "sidebar_worktree_{}",
                    worktree.path.replace(['/', ' '], "_")
                );
                let debug_selector = selector.clone();
                let mut row = Self::mockup_row(theme)
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug_selector.clone())
                    .flex()
                    .items_center()
                    .gap(theme.space(crate::theme::SpaceTokens::SM))
                    .when(worktree.is_current, |row| row.bg(theme.mockup_row_hover))
                    .child(
                        icon_svg("git-branch", crate::theme::IconSizeTokens::SM).text_color(
                            if worktree.is_current {
                                theme.accent_blue()
                            } else {
                                theme.mockup_text_dim
                            },
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font(SIDEBAR_TITLE_SIZE))
                            .text_color(if worktree.is_current {
                                theme.mockup_text_bright
                            } else {
                                theme.mockup_text
                            })
                            .child(worktree.branch.clone()),
                    );
                if worktree.is_current {
                    row = row.child(
                        div()
                            .text_size(theme.font(crate::theme::MockupTypeScale::HINT_SIZE))
                            .text_color(theme.sage_fg())
                            .child("current"),
                    );
                } else if let Some(on_select) = on_select {
                    row = row
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.mockup_row_hover))
                        .on_click(move |event, window, cx| {
                            on_select(path.clone(), event, window, cx)
                        });
                }
                block = block.child(row);
            }
            project_list = project_list.child(block);
        }

        if !recents.is_empty() {
            project_list = project_list.child(
                div()
                    .w_full()
                    .mt(theme.space(8.0))
                    .px(theme.space(ROW_PADDING_X))
                    .pb(theme.space(2.0))
                    .text_size(theme.font(SIDEBAR_HEADER_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("Recents"),
            );
            for session in recents {
                project_list = project_list
                    .child(self.render_recent_session_row(theme, session, handlers, reduced));
            }
        }
        if ordered_empty && !self.session_list.search_query.is_empty() {
            project_list = project_list.child(
                div()
                    .debug_selector(|| "sidebar_search_empty".to_string())
                    .w_full()
                    .px(theme.space(ROW_PADDING_X))
                    .py(theme.space(10.0))
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_dim)
                    .child("No matching chats"),
            );
        }
        if !archived.is_empty() {
            let mut archived_block = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(theme.space(2.0))
                .mt(theme.space(8.0))
                .child(
                    div()
                        .px(theme.space(ROW_PADDING_X))
                        .pl(theme.space(SESSION_ROW_INDENT))
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text_dim)
                        .child("ARCHIVED"),
                );
            for session in &archived {
                archived_block =
                    archived_block.child(self.render_archived_row(theme, session, handlers));
            }
            project_list = project_list.child(archived_block);
        }

        project_list
    }

    pub fn render_with_width(
        &self,
        theme: &HermesTheme,
        handlers: &SidebarHandlers,
        width: f32,
        reduced: bool,
    ) -> Div {
        let drawer_w = (width - SIDEBAR_RAIL_WIDTH).max(0.0);
        let mut root = div()
            .debug_selector(|| "sidebar_content".to_string())
            .w(px(if self.is_chats_mode() {
                width
            } else {
                SIDEBAR_RAIL_WIDTH
            }))
            .h_full()
            .min_w_0()
            .flex()
            .flex_row()
            .flex_none()
            .overflow_hidden()
            .bg(theme.mockup_sidebar)
            .font_family(theme.font_sans()[0].clone())
            .child(self.render_icon_rail(theme, handlers));

        if self.is_chats_mode() {
            root = root.child(self.render_drawer_with_width(theme, handlers, drawer_w, reduced));
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_provider_state_and_colors() {
        let theme = HermesTheme::default();

        let conn = ProviderState::Connected;
        assert_eq!(conn.status_label(), "Connected");
        assert_eq!(conn.dot_color(&theme), theme.sage_fg());

        let gen = ProviderState::Generating;
        assert_eq!(gen.status_label(), "Generating");
        assert_eq!(gen.dot_color(&theme), theme.warning_amber());

        let off = ProviderState::Offline;
        assert_eq!(off.status_label(), "Offline");
        assert_eq!(off.dot_color(&theme), theme.rose_fg());
    }

    #[test]
    fn test_sidebar_initialization_and_workspace() {
        let mut sidebar = SidebarView::with_workspace("Harness", "experimental-features");
        assert_eq!(sidebar.workspace_name, "Harness");
        assert_eq!(sidebar.git_branch, "experimental-features");

        sidebar.set_workspace("hex-agent", "main");
        assert_eq!(sidebar.workspace_name, "hex-agent");
        assert_eq!(sidebar.git_branch, "main");

        let status = ProviderStatus::new(ProviderState::Generating, "OpenAI", "o3-mini");
        assert_eq!(status.display_label(), "OpenAI o3-mini");
        sidebar.set_provider_status(status);
        assert_eq!(sidebar.provider_status.state, ProviderState::Generating);
    }

    #[test]
    fn test_pending_approval_badge_visibility() {
        let mut sidebar = SidebarView::with_workspace("Harness", "main");
        assert_eq!(sidebar.pending_approvals, 0);
        assert!(sidebar.pending_approvals_visible);

        sidebar.set_pending_approvals(3, true);
        assert_eq!(sidebar.pending_approvals, 3);
        assert!(sidebar.pending_approvals_visible);

        sidebar.set_pending_approvals(3, false);
        assert_eq!(sidebar.pending_approvals, 3);
        assert!(!sidebar.pending_approvals_visible);
    }

    #[test]
    fn test_sidebar_metric_tokens_match_mockup() {
        assert_eq!(SIDEBAR_WIDTH, 296.0);
        assert_eq!(SIDEBAR_RAIL_WIDTH, 48.0);
        assert_eq!(SIDEBAR_MIN_WIDTH, 220.0);
        assert_eq!(SIDEBAR_MAX_WIDTH, 440.0);
        assert_eq!(SIDEBAR_PADDING_TOP, 18.0);
        assert_eq!(SIDEBAR_PADDING_X, 8.0);
        assert_eq!(SIDEBAR_PADDING_BOTTOM, 10.0);
        assert_eq!(SIDEBAR_TITLE_SIZE, 13.5);
        assert_eq!(SIDEBAR_HEADER_SIZE, 12.0);
        assert_eq!(ROW_GAP, 8.0);
        assert_eq!(ROW_PADDING_X, 8.0);
        assert_eq!(ROW_PADDING_Y, 5.5);
        assert_eq!(ROW_RADIUS, crate::theme::RadiusTokens::CHIP);
        assert_eq!(NEW_CHAT_MARGIN_BOTTOM, 6.0);
        assert_eq!(NEW_CHAT_ICON, 14.5);
        assert_eq!(SEARCH_PADDING_X, 12.0);
        assert_eq!(SEARCH_PADDING_Y, 7.0);
        assert_eq!(SEARCH_GAP, 10.0);
        assert_eq!(SEARCH_MARGIN_BOTTOM, 8.0);
        assert_eq!(SEARCH_ICON, 15.0);
        assert_eq!(PROJECT_ICON, 15.0);
        assert_eq!(CHEVRON_ICON, 13.0);
        assert_eq!(FEATURE_ICON, 18.0);
        assert_eq!(SESSION_ROW_INDENT, 22.0);
        assert_eq!(SESSION_SLOT, 16.0);
        assert_eq!(RUNNING_DOT, 7.0);
        assert_eq!(ACCOUNT_PADDING_TOP, 8.0);
        assert_eq!(ACCOUNT_PADDING_X, 4.0);
        assert_eq!(ACCOUNT_GAP, 8.0);
        assert_eq!(AVATAR, 26.0);
    }

    #[test]
    fn test_sidebar_tones_match_mockup() {
        let theme = HermesTheme::default();
        // Sidebar bg #101010, border #222, search/hover #1a1a1a, inactive
        // titles #bdbdbd, account avatar #262626, letter #d9d9d9.
        assert_eq!(theme.mockup_sidebar, rgb(0x1c1c1c));
        assert_eq!(theme.mockup_border, rgb(0x222222));
        assert_eq!(theme.mockup_row_hover, rgb(0x1a1a1a));
        assert_eq!(theme.mockup_session_inactive, rgb(0xbdbdbd));
        assert_eq!(theme.mockup_seg_active, rgb(0x262626));
        assert_eq!(theme.mockup_text_base, rgb(0xd9d9d9));
        assert_eq!(theme.mockup_accent_chip_bg, rgba(0x7aa7ff24));
    }

    #[test]
    fn test_session_chip_mapping() {
        assert_eq!(session_chip(false), None);
        assert_eq!(session_chip(true), Some(("Review", true)));
    }

    #[test]
    fn test_session_slot_glyph_integration() {
        // Not running: empty slot. Running: a braille spinner frame from the
        // real spinner cycle (first frame is U+280B '⠋').
        assert_eq!(session_slot_glyph(false), None);
        let glyph = session_slot_glyph(true).expect("running session must show a spinner");
        assert_eq!(glyph, motion::spinner_frame(Duration::ZERO));
        assert!(('\u{2800}'..='\u{28FF}').contains(&glyph));
    }

    #[test]
    fn test_spinner_frame_cycles_ten_steps() {
        let mut seen = Vec::new();
        for step in 0..10 {
            seen.push(motion::spinner_frame(Duration::from_millis(step * 90)));
        }
        let unique: HashSet<char> = seen.iter().copied().collect();
        assert_eq!(unique.len(), 10, "spinner must cycle 10 distinct frames");
    }

    #[test]
    fn test_shortcut_hint_platform_aware() {
        assert_eq!(shortcut_hint_for(true), "cmd K");
        assert_eq!(shortcut_hint_for(false), "ctrl K");
        let expected = if cfg!(target_os = "macos") {
            "cmd K"
        } else {
            "ctrl K"
        };
        assert_eq!(shortcut_hint(), expected);
    }

    #[test]
    fn test_sidebar_multi_project_list_and_add_handler() {
        let mut sidebar = SidebarView::new();
        sidebar.has_active_project = true;
        sidebar.workspace_name = "Harness".into();
        sidebar.active_project_path = Some("/tmp/Harness".into());
        sidebar.projects = vec![
            SidebarProject {
                id: "proj_1".into(),
                name: "Harness".into(),
                path: "/tmp/Harness".into(),
                stack: "python".into(),
                is_cloud: false,
            },
            SidebarProject {
                id: "proj_2".into(),
                name: "ApiHub".into(),
                path: "/tmp/ApiHub".into(),
                stack: "rust".into(),
                is_cloud: false,
            },
        ];
        assert_eq!(sidebar.projects.len(), 2);
        assert_eq!(sidebar.active_project_path.as_deref(), Some("/tmp/Harness"));
        assert!(!sidebar.active_project_is_cloud());
    }

    #[test]
    fn test_cloud_project_uses_cloud_icon() {
        assert!(is_cloud_project_location(
            "https://github.com/org/repo",
            "rust"
        ));
        assert!(is_cloud_project_location(
            "cloud://workspace/demo",
            "generic"
        ));
        assert!(is_cloud_project_location("/tmp/local", "cloud"));
        assert!(!is_cloud_project_location("/Users/dev/Hex-App", "rust"));

        assert_eq!(project_icon_name(false), "folder");
        assert_eq!(project_icon_name(true), "cloud");

        let mut sidebar = SidebarView::new();
        sidebar.active_project_path = Some("cloud://org/repo".into());
        assert!(sidebar.active_project_is_cloud());
    }

    #[test]
    fn test_sidebar_notebooks_state_defaults() {
        let mut sidebar = SidebarView::new();
        assert!(!sidebar.notebooks_active);
        assert_eq!(sidebar.notebooks_count, 0);
        sidebar.notebooks_active = true;
        sidebar.notebooks_count = 3;
        assert!(sidebar.notebooks_active);
        assert_eq!(sidebar.notebooks_count, 3);
    }

    #[test]
    fn test_collapse_all_projects_folds_active_and_registered_folders() {
        let mut sidebar = SidebarView::new();
        sidebar.projects = vec![SidebarProject {
            id: "p1".into(),
            name: "Hex-App".into(),
            path: "/tmp/Hex-App".into(),
            stack: "rust".into(),
            is_cloud: false,
        }];
        assert!(!sidebar.projects_collapsed);
        assert!(sidebar.collapsed_projects.is_empty());

        sidebar.collapse_all_projects();
        assert!(sidebar.projects_collapsed);
        assert!(sidebar.collapsed_projects.contains("/tmp/Hex-App"));
    }

    #[test]
    fn test_sidebar_worktree_section_state() {
        let mut sidebar = SidebarView::new();
        sidebar.set_worktrees(vec![
            SidebarWorktree {
                path: "/repo".into(),
                branch: "main".into(),
                is_current: true,
            },
            SidebarWorktree {
                path: "/repo-feature".into(),
                branch: "feature/x".into(),
                is_current: false,
            },
        ]);
        assert_eq!(sidebar.worktrees.len(), 2);
        assert!(sidebar.worktrees[0].is_current);
        assert_eq!(sidebar.worktrees[1].branch, "feature/x");

        sidebar.set_worktrees(Vec::new());
        assert!(sidebar.worktrees.is_empty());
    }
}
