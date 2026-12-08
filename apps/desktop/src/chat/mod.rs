//! Interactive chat root view for HEX Desktop (F02 vertical slice).
//!
//! `ChatView` is the real application root opened by `main`. Unlike the static
//! `AppShell` component previews, it owns:
//! - a focusable multiline composer driven by the platform input system
//!   (`EntityInputHandler` + `window.handle_input`, mirroring gpui's canonical
//!   text input pattern),
//! - the live `AcpBridge` connection (connect on startup, create a session on
//!   the first prompt, then `session/prompt`, `session/cancel`, `session/approvalDecision`),
//! - per-session feeds and composer drafts so switching sessions preserves
//!   conversation state (Hermes `use-composer-submit.ts` draft semantics),
//! - authoritative turn completion from the `session/prompt` response, with
//!   honest system notices for cancelled/failed/error states.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::harness::HarnessRegistry;
use crate::ui::home;
use crate::ui::home::ContinueRow;

mod backend;
mod composer_editor;
use composer_editor::{ComposerElement, ComposerVariant};
mod modals;
#[path = "../notebook_controller.rs"]
mod notebook_controller;
mod render_surfaces;
mod sessions;
mod sidebar_search;
mod tabs;
mod titlebar;
mod turns;
mod workbench;

use gpui::prelude::FluentBuilder;
use gpui::*;
use tokio::runtime::{Handle, Runtime};
use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

use hex_protocol::error::AcpError;
use hex_protocol::models::{
    ApprovalDecisionResponse, ClarifyRequestNotification, ClarifyResponseParams, CloudAuthStatus,
    CloudUpdatePlan, ExtensionPresentation, ModelCatalog, PagedSessionLoad, PlanArtifact,
    SessionMode, SessionNewResponse, SessionPromptParams, SessionPromptResponse,
    TeamBlackboardNoteParams, TeamContractChangeParams, TeamPeerQueryParams, TeamRuntimeStatus,
    TeamScopeClaimParams, TeamScopeReleaseParams, TeamScopeRenewParams, TeamTaskClaimParams,
    TeamTaskOfferParams, TodoItem, ToolDefinition, ToolsPolicyResponse, VaultStatus,
    VaultTransferParams,
};

use crate::acp_bridge::{AcpBridge, AcpEvent};
use crate::drafts::DraftStore;
use crate::fonts;
use crate::git_checkpoints;
use crate::git_review;
use crate::menu::init_menus;
use crate::platform;
use crate::preferences::DesktopPreferences;
use crate::prompt_queue::PromptQueue;
use crate::session_fork::{self, ForkTurn};
use crate::shortcuts::{
    self, init_shortcuts, About, CloseWindow, CycleSessionMode, Hide, Quit, Redo, Undo,
};
use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::composer::{
    context_bar, glow_card_with_bloom, matching_slash_commands, parse_slash_dispatch,
    SlashDispatch, COMPOSER_COLUMN_GAP, SESSION_PLACEHOLDER,
};
use crate::ui::feed::{ApprovalCard, ApprovalCardState, ApprovalVisual, MessageFeed, MessageItem};
use crate::ui::find::{ConversationFind, FindAction, FindHandler};
use crate::ui::message::{ActionBarHandlers, AssistantMessageView};
use crate::ui::modals::account::{AccountAction, AccountHandler};
use crate::ui::modals::agent_picker::{
    AgentPickerHandler, AgentPickerInteraction, AgentPickerModal, AgentPickerRow,
    AGENT_PICKER_WIDTH,
};
use crate::ui::modals::approval::{
    ApprovalHandler, ApprovalInteraction, ToolApprovalChoice, ToolApprovalResult,
};
use crate::ui::modals::changes::{ChangesKey, ChangesModal};
use crate::ui::modals::checkpoints::{CheckpointsInteraction, CheckpointsKey, CheckpointsModal};
use crate::ui::modals::model_picker::{
    model_display_name, ModelEffortDragStartHandler, ModelEffortHoverHandler, ModelPickerActions,
    ModelPickerModal, ModelPickerStage, ModelRetryHandler, ModelSelectHandler,
    ModelStageSwitchHandler, EFFORT_CARD_WIDTH, MODEL_PICKER_CARD_WIDTH, MODEL_PICKER_LIST_HEIGHT,
    REASONING_EFFORT_OPTIONS,
};
use crate::ui::modals::palette::PaletteActionHandler;
use crate::ui::modals::processes::{
    gateway_error_text, parse_process_list, parse_terminal_output, parse_tool_ack, ProcessEntry,
    ProcessState, ProcessesInteraction, ProcessesKey, ProcessesModal, PROCESS_OUTPUT_TAIL_CHARS,
};
use crate::ui::modals::quick_ask::{
    QuickAskAnswer, QuickAskInteraction, QuickAskKey, QuickAskModal,
};
use crate::ui::modals::session_actions::{
    SessionActionHandler, SessionActionModal, SessionActionMode, SessionActionOutcome,
    SessionSearchModal,
};
use crate::ui::modals::settings::{
    tool_policy_wire_mode, SettingField, SettingsAction, SettingsHandler, SettingsInteraction,
    SettingsModal, SKILLS_SESSION_REQUIRED,
};
use crate::ui::modals::text_input::{delete_target, move_target, TextUnit};
use crate::ui::modals::{
    popover_geometry, render_about_with_context, render_close_confirm, render_modal_container,
    render_popover_container, render_settings_panel_container, render_shortcuts_modal,
    render_top_popover_container, top_left_popover_geometry, AccountModal, ActiveModal,
    BranchAction, BranchActionHandler, BranchPickerModal, CloseConfirmHandler, CloseConfirmModal,
    CloseConfirmTarget, CreateProjectAction, CreateProjectActionHandler, CreateProjectModal,
    ExtensionsHandler, ExtensionsInteraction, ExtensionsModal, ModalMotion, ModelEntry,
    PaletteAction, ProjectAction, ProjectActionHandler, ProjectPickerModal, ProjectPickerRow,
    ShortcutsCloseHandler, ToolApprovalModal, PROJECT_PICKER_WIDTH,
};
use crate::ui::model_pill::{render_model_brand_icon, SendButton};
use crate::ui::motion;
use crate::ui::pill::{
    mockup_icon_button, mockup_icon_button_motion, mockup_pill_chevron, text_tooltip,
};
use crate::ui::planning::{
    default_todos_expanded, is_planning_tool, render_todo_stack_collapsible, todos_all_complete,
    ClarificationHandlers, ClarifyCard, ClarifyOutcome, PlanAction, PlanActionHandler,
    PlanArtifactCard, PlanningState,
};
use crate::ui::right_sidebar::{
    RightContextInfo, RightContextStatus, RightProcessEntry, RightProcessStatus,
};
use crate::ui::session_list::SessionItem;
use crate::ui::shell::AppShell;
use crate::ui::sidebar::{ProviderState, SidebarHandlers, SidebarProject, SIDEBAR_WIDTH};
use crate::ui::tasks::{
    CloudTasksView, TaskAction, TaskActionHandler, TaskField, TaskFieldHandler,
};
use crate::ui::teams::{
    SetupField, TeamAction, TeamActionHandler, TeamCommandResult, TeamFieldHandler, TeamWorkspace,
};
use crate::ui::token_gauge::{format_token_number, GaugeThreshold};
use crate::ui::tool_card::ToolCallCard;
use crate::window::WindowConfig;

enum PreparedTeamRequest {
    Runtime(TeamAction),
    Claim(TeamScopeClaimParams),
    Release(TeamScopeReleaseParams),
    Renew(TeamScopeRenewParams),
    Note(TeamBlackboardNoteParams),
    Contract(TeamContractChangeParams),
    Query(TeamPeerQueryParams),
    OfferTask(TeamTaskOfferParams),
    ClaimTask(TeamTaskClaimParams),
    VaultPush(VaultTransferParams),
    VaultPull(VaultTransferParams),
    VaultActivate(String),
    Conflicts,
    Connect {
        device_record_id: String,
        transport: String,
    },
}

fn extension_error(action: &str, error: &AcpError) -> String {
    if error.is_extension_revision_conflict() {
        "The extension catalog changed. Refresh and retry the action.".to_string()
    } else {
        let mut msg = error.to_string();
        for prefix in [
            "JSON-RPC error: ",
            "JSON-RPC error -32000: ",
            "JSON-RPC error -32602: ",
        ] {
            while let Some(rest) = msg.strip_prefix(prefix) {
                msg = rest.to_string();
            }
        }
        if msg.is_empty() {
            format!("{action} failed.")
        } else {
            msg
        }
    }
}

async fn team_loaded(
    bridge: &AcpBridge,
    session_id: &str,
    status: TeamRuntimeStatus,
) -> Result<TeamCommandResult, AcpError> {
    let tasks = bridge
        .team_task_list(session_id, 20)
        .await
        .ok()
        .map(|list| list.offers);
    let vault = bridge.vault_status().await.ok().unwrap_or(VaultStatus {
        providers: Vec::new(),
        keychain_available: false,
    });
    Ok(TeamCommandResult::Loaded {
        status,
        tasks: tasks.unwrap_or_default(),
        vault,
    })
}

gpui::actions!(
    hex_chat,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Up,
        Down,
        InsertNewline,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        DocumentStart,
        DocumentEnd,
        SelectDocumentStart,
        SelectDocumentEnd,
        DeleteWordLeft,
        DeleteWordRight,
        DeleteLineStart,
    ]
);

fn editor_keybindings(context: &'static str) -> Vec<KeyBinding> {
    let mut bindings = vec![
        KeyBinding::new("backspace", Backspace, Some(context)),
        KeyBinding::new("delete", Delete, Some(context)),
        KeyBinding::new("left", Left, Some(context)),
        KeyBinding::new("right", Right, Some(context)),
        KeyBinding::new("shift-left", SelectLeft, Some(context)),
        KeyBinding::new("shift-right", SelectRight, Some(context)),
        KeyBinding::new("home", Home, Some(context)),
        KeyBinding::new("end", End, Some(context)),
        KeyBinding::new("shift-home", SelectHome, Some(context)),
        KeyBinding::new("shift-end", SelectEnd, Some(context)),
        KeyBinding::new("up", Up, Some(context)),
        KeyBinding::new("down", Down, Some(context)),
        KeyBinding::new("secondary-a", shortcuts::SelectAll, Some(context)),
        KeyBinding::new("secondary-c", shortcuts::Copy, Some(context)),
        KeyBinding::new("secondary-x", shortcuts::Cut, Some(context)),
        KeyBinding::new("secondary-v", shortcuts::Paste, Some(context)),
        KeyBinding::new("secondary-z", Undo, Some(context)),
        KeyBinding::new("secondary-shift-z", Redo, Some(context)),
    ];
    if cfg!(target_os = "macos") {
        bindings.extend([
            KeyBinding::new("secondary-left", Home, Some(context)),
            KeyBinding::new("secondary-right", End, Some(context)),
            KeyBinding::new("secondary-shift-left", SelectHome, Some(context)),
            KeyBinding::new("secondary-shift-right", SelectEnd, Some(context)),
            KeyBinding::new("alt-left", WordLeft, Some(context)),
            KeyBinding::new("alt-right", WordRight, Some(context)),
            KeyBinding::new("alt-shift-left", SelectWordLeft, Some(context)),
            KeyBinding::new("alt-shift-right", SelectWordRight, Some(context)),
            KeyBinding::new("secondary-up", DocumentStart, Some(context)),
            KeyBinding::new("secondary-down", DocumentEnd, Some(context)),
            KeyBinding::new("secondary-shift-up", SelectDocumentStart, Some(context)),
            KeyBinding::new("secondary-shift-down", SelectDocumentEnd, Some(context)),
            KeyBinding::new("secondary-backspace", DeleteLineStart, Some(context)),
            KeyBinding::new("alt-backspace", DeleteWordLeft, Some(context)),
            KeyBinding::new("alt-delete", DeleteWordRight, Some(context)),
        ]);
    } else {
        bindings.extend([
            KeyBinding::new("secondary-left", WordLeft, Some(context)),
            KeyBinding::new("secondary-right", WordRight, Some(context)),
            KeyBinding::new("secondary-shift-left", SelectWordLeft, Some(context)),
            KeyBinding::new("secondary-shift-right", SelectWordRight, Some(context)),
            KeyBinding::new("secondary-home", DocumentStart, Some(context)),
            KeyBinding::new("secondary-end", DocumentEnd, Some(context)),
            KeyBinding::new("secondary-shift-home", SelectDocumentStart, Some(context)),
            KeyBinding::new("secondary-shift-end", SelectDocumentEnd, Some(context)),
            KeyBinding::new("secondary-backspace", DeleteWordLeft, Some(context)),
            KeyBinding::new("secondary-delete", DeleteWordRight, Some(context)),
            KeyBinding::new("secondary-y", Redo, Some(context)),
        ]);
    }
    bindings
}

/// Composer-scoped keybindings layered on top of the global desktop shortcuts.
pub fn composer_keybindings() -> Vec<KeyBinding> {
    let mut bindings = vec![
        KeyBinding::new("enter", shortcuts::SubmitPrompt, Some("Composer")),
        KeyBinding::new("shift-enter", InsertNewline, Some("Composer")),
        KeyBinding::new("tab", CycleSessionMode, Some("Composer")),
        KeyBinding::new("shift-tab", CycleSessionMode, Some("Composer")),
        // Modal overlay owns focus while open; the same keys drive modal
        // navigation/confirmation instead of the editor underneath.
        KeyBinding::new("enter", shortcuts::SubmitPrompt, Some("Modal")),
    ];
    bindings.extend(editor_keybindings("Composer"));
    bindings.extend(editor_keybindings("Modal"));
    bindings
}

const MAX_UNDO_HISTORY: usize = 30;
/// Fully hydrated inactive sessions retained locally for instant switching.
/// All other sessions remain available from durable backend history.
const SESSION_CACHE_CAPACITY: usize = 5;
const SESSION_TITLE_HYDRATION_CONCURRENCY: usize = 4;
/// Cap for the memoized per-assistant feed action handlers.
const ACTION_BAR_HANDLER_CACHE_CAP: usize = 256;
/// Cap for planning snapshots deferred for sessions that are not loaded
/// locally. Entries drain when their session is adopted; once a turn ends the
/// snapshot is dead weight unless the user opens that session again.
const PENDING_PLANNING_CAP: usize = 32;
/// How long the `@`-mention file index stays fresh before the next popover
/// use triggers a background rescan.
const MENTION_RESCAN_TTL: Duration = Duration::from_secs(30);
/// Freshness window for `claude auth status`. Inside it a harness switch reuses
/// the cached status instead of spawning the CLI on the switch frame.
const CLAUDE_AUTH_PROBE_TTL: Duration = Duration::from_secs(600);

#[derive(Default)]
struct KeybindCaptureTarget(Option<WeakEntity<ChatView>>);

impl Global for KeybindCaptureTarget {}

fn configure_keybindings(cx: &mut App, preferences: &DesktopPreferences) {
    cx.clear_key_bindings();
    cx.bind_keys(shortcuts::desktop_keybindings(preferences));
    cx.bind_keys(composer_keybindings());
}

/// Register embedded brand fonts, theme, menus, global shortcuts, and
/// composer bindings. Shared by the real `main` entry point and the
/// acceptance tests.
pub fn init_app(cx: &mut App) {
    if let Err(err) = fonts::load_embedded_fonts(cx) {
        log::warn!("failed to load embedded brand fonts: {err}");
    }
    HermesTheme::init(cx);
    cx.set_global(motion::MotionSystem::new());
    cx.set_global(crate::ui::TextSelectionGlobal::default());
    init_shortcuts(cx);
    init_menus(cx);
    cx.bind_keys(composer_keybindings());
    cx.set_global(KeybindCaptureTarget::default());
    cx.intercept_keystrokes(|event, _, cx| {
        let target = cx
            .try_global::<KeybindCaptureTarget>()
            .and_then(|target| target.0.clone());
        let Some(target) = target else {
            return;
        };
        let consumed = target
            .update(cx, |view, cx| {
                view.capture_keybind_keystroke(&event.keystroke, cx)
            })
            .unwrap_or(false);
        if consumed {
            cx.stop_propagation();
        }
    })
    .detach();
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_window_closed(|cx| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// Process-wide tokio runtime backing the ACP bridge (which spawns tokio tasks).
pub fn app_runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(4)
            .enable_io()
            .enable_time()
            .build()
            .expect("failed to build tokio runtime for HEX Desktop")
    })
}

/// Open the real chat window. Used by `main`; tests drive `ChatView::new`
/// through the gpui test platform with the same constructor.
pub fn open_chat_window(
    cx: &mut App,
    bridge: AcpBridge,
    rt: Handle,
    workspace: PathBuf,
    preferences: DesktopPreferences,
) -> anyhow::Result<WindowHandle<ChatView>> {
    open_chat_window_with_notice(cx, bridge, rt, workspace, preferences, None)
}

/// Open the real chat window, surfacing an optional startup notice (for example
/// when corrupt preferences were backed up and reset to defaults).
pub fn open_chat_window_with_notice(
    cx: &mut App,
    bridge: AcpBridge,
    rt: Handle,
    workspace: PathBuf,
    preferences: DesktopPreferences,
    startup_notice: Option<String>,
) -> anyhow::Result<WindowHandle<ChatView>> {
    cx.set_global(
        HermesTheme::configured_with_text_scale(
            preferences.theme,
            preferences.density,
            preferences.text_size,
        )
        .with_monospace_code(preferences.monospace_code),
    );
    cx.set_global(motion::MotionSystem::with_policy(
        preferences.motion.policy(motion::reduced_motion()),
    ));
    configure_keybindings(cx, &preferences);
    let config = WindowConfig::default();
    let bounds = if let Some(saved) = &preferences.window_bounds {
        let displays = cx.displays();
        let center_x = saved.x as f32 + (saved.width as f32 / 2.0);
        let center_y = saved.y as f32 + (saved.height as f32 / 2.0);
        let target_display = displays
            .iter()
            .find(|display| {
                let b = display.bounds();
                center_x >= f32::from(b.origin.x)
                    && center_x <= f32::from(b.origin.x + b.size.width)
                    && center_y >= f32::from(b.origin.y)
                    && center_y <= f32::from(b.origin.y + b.size.height)
            })
            .or_else(|| displays.first());
        target_display
            .map(|display| config.clamp_to_display(saved, display.bounds()))
            .or_else(|| {
                cx.primary_display()
                    .map(|d| config.centered_on_display(d.bounds()))
            })
    } else {
        cx.primary_display()
            .map(|display| config.centered_on_display(display.bounds()))
    };
    let handle = spawn_chat_window(
        cx,
        bridge,
        rt,
        workspace,
        preferences,
        bounds,
        startup_notice,
    )?;
    cx.activate(true);
    Ok(handle)
}

/// Opens an additional independent cockpit window over the shared runtime
/// bridge, so every window sees the same sessions and connection.
fn spawn_chat_window(
    cx: &mut App,
    bridge: AcpBridge,
    rt: Handle,
    workspace: PathBuf,
    preferences: DesktopPreferences,
    bounds: Option<Bounds<Pixels>>,
    startup_notice: Option<String>,
) -> anyhow::Result<WindowHandle<ChatView>> {
    let config = WindowConfig::default();
    let options = config.window_options(bounds);
    cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| {
            ChatView::with_preferences(
                bridge.clone(),
                rt.clone(),
                workspace.clone(),
                preferences.clone(),
                cx,
            )
        });
        view.update(cx, |view, cx| {
            view.start_backend(cx);
            if let Some(notice) = startup_notice.clone() {
                view.show_startup_notice(notice, cx);
            }
        });
        window.activate_window();
        view
    })
}

/// Armed edit-and-resend: the kept transcript and source session await submit.
#[derive(Debug, Clone)]
struct PendingEditResend {
    session_id: String,
    items: Vec<Rc<MessageItem>>,
    turns: Vec<ForkTurn>,
    title: String,
}

#[derive(Clone)]
pub(super) struct ContextMenuAction {
    pub(super) label: String,
    pub(super) enabled: bool,
    pub(super) handler: Rc<dyn Fn(&mut ChatView, &mut Window, &mut Context<ChatView>)>,
}

#[derive(Clone)]
pub(super) struct ContextMenuState {
    pub(super) position: Point<Pixels>,
    pub(super) items: Vec<ContextMenuAction>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ToastSeverity {
    Info,
    Success,
    Error,
}

#[derive(Clone)]
pub(super) struct ToastAction {
    pub(super) label: String,
    pub(super) handler: Rc<dyn Fn(&mut ChatView, &mut Window, &mut Context<ChatView>)>,
}

#[derive(Clone)]
pub(super) struct ToastItem {
    pub(super) message: String,
    pub(super) severity: ToastSeverity,
    pub(super) action: Option<ToastAction>,
    pub(super) dwell_ms: u64,
}

/// Saved state for an inactive session.
#[derive(Debug, Clone, Default)]
struct SessionState {
    feed: MessageFeed,
    draft: String,
    attachments: Vec<String>,
    model_id: Option<String>,
    current_model: String,
    current_provider: String,
    mode: SessionMode,
    planning: PlanningState,
    /// Feed scroll row captured when the session was set aside, so switching
    /// back to a chat resumes reading where the operator left off (P1.6).
    scroll_row: Option<usize>,
}

#[derive(Debug, Clone, Default)]
struct DeferredPlanning {
    state: PlanningState,
    plans: Vec<PlanArtifact>,
    clarify_history: Vec<ClarifyCard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UpdateBannerVisual {
    line: String,
    mandatory: bool,
}

#[derive(Debug, Clone)]
struct SessionTransition {
    outgoing: Option<MessageFeed>,
}

#[derive(Debug, Clone)]
struct ComposerSnapshot {
    content: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextEditKind {
    Insert,
    Delete,
    Replace,
}

fn find_assistant_row_mut<'a>(
    feed: &'a mut MessageFeed,
    id: &str,
) -> Option<(usize, &'a mut AssistantMessageView)> {
    let idx = feed
        .messages
        .iter()
        .rposition(|m| matches!(m.as_ref(), MessageItem::Assistant(a) if a.id == id))?;
    match feed.get_mut_item(idx) {
        Some(MessageItem::Assistant(a)) => Some((idx, a)),
        _ => None,
    }
}

fn find_assistant_mut<'a>(
    feed: &'a mut MessageFeed,
    id: &str,
) -> Option<&'a mut AssistantMessageView> {
    find_assistant_row_mut(feed, id).map(|(_, assistant)| assistant)
}

fn truncate_minimap_text(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = normalized.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Release platform tag sent to `cloud/update/check`, e.g. `darwin-arm64`.
fn platform_tag() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

fn session_title_from_prompt(text: &str) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let title: String = normalized.chars().take(48).collect();
    if title.trim().is_empty() {
        "Untitled chat".to_string()
    } else {
        title
    }
}

/// Flattens a feed slice into the user/assistant turns a fork recap carries.
fn collect_fork_turns<'a>(items: impl IntoIterator<Item = &'a Rc<MessageItem>>) -> Vec<ForkTurn> {
    items
        .into_iter()
        .filter_map(|item| match item.as_ref() {
            MessageItem::User(card) => Some(ForkTurn::user(card.content.clone())),
            MessageItem::Assistant(view) => {
                let text = view.content.trim();
                (!text.is_empty() && !view.is_streaming)
                    .then(|| ForkTurn::assistant(text.to_string()))
            }
            _ => None,
        })
        .collect()
}

fn is_placeholder_session_title(title: &str) -> bool {
    matches!(title.trim(), "Untitled chat" | "New Chat" | "Resumed Chat")
}

/// Replace the turn's streamed preview with the authoritative final text (B31).
///
/// The final answer wins even when the preview is non-empty: lost or truncated
/// deltas must never be presented as the completed answer.
fn apply_authoritative_final(
    feed: &mut MessageFeed,
    assistant_id: Option<&str>,
    text: &str,
    model_name: &str,
) {
    if text.is_empty() {
        return;
    }
    match assistant_id.and_then(|id| find_assistant_mut(feed, id)) {
        Some(assistant) => {
            assistant.content = text.to_string();
            assistant.finish_work(None);
            assistant.model_name = model_name.to_string();
            feed.mark_changed();
        }
        None => {
            feed.add_assistant_message(text.to_string());
            if let Some(MessageItem::Assistant(a)) = feed.last_mut_item() {
                a.is_streaming = false;
                a.model_name = model_name.to_string();
            }
        }
    }
}

/// Rebuild a feed from durable history, fetching canonical pages for any
/// turn whose inline preview was truncated (B28 recovery / resume).
async fn build_restored_feed(
    bridge: &AcpBridge,
    rt: &Handle,
    load: &PagedSessionLoad,
) -> MessageFeed {
    let mut feed = MessageFeed::new();
    let mut incomplete = false;
    for paged in &load.page.history {
        let prompt = match full_history_field(
            bridge,
            rt,
            &load.session_id,
            paged.turn_index,
            "prompt",
            paged.prompt_chars,
            &paged.turn.prompt,
        )
        .await
        {
            Some(text) => text,
            None => {
                incomplete = true;
                paged.turn.prompt.clone()
            }
        };
        if !prompt.is_empty() {
            feed.add_user_message(prompt);
        }
        let response = match full_history_field(
            bridge,
            rt,
            &load.session_id,
            paged.turn_index,
            "response",
            paged.response_chars,
            &paged.turn.response,
        )
        .await
        {
            Some(text) => text,
            None => {
                incomplete = true;
                paged.turn.response.clone()
            }
        };
        if !response.is_empty() {
            feed.add_assistant_message(response.clone());
            if let Some(secs) = paged.turn.duration.filter(|d| *d >= 0.0) {
                if let Some(MessageItem::Assistant(a)) = feed.last_mut_item() {
                    a.work_duration_secs = Some(secs);
                }
            }
            for plan in extract_restored_plans(&load.cwd, &response) {
                feed.add_plan_artifact(PlanArtifactCard::new(plan));
            }
        }
    }
    if incomplete {
        feed.add_system_notice(
            "Some restored turns may be incomplete: canonical history pages could not be validated.",
        );
    }
    MessageFeed::with_messages(feed.messages)
}

/// Extract any `.hex/plans/*.md` artifacts referenced in a restored turn and
/// hydrate their Markdown content from the workspace when still present on disk.
fn extract_restored_plans(cwd: &str, response: &str) -> Vec<PlanArtifact> {
    let workspace = std::path::Path::new(cwd);
    let mut seen = HashSet::new();
    let mut plans = Vec::new();
    let mut search_from = 0;
    while let Some(rel_idx) = response[search_from..].find(".hex/plans/") {
        let start = search_from + rel_idx;
        let rest = &response[start..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '/' | '.' | '_' | '-'))
            .unwrap_or(rest.len());
        let candidate = &rest[..end];
        search_from = start + end.max(1);
        if !candidate.ends_with(".md") || !seen.insert(candidate.to_string()) {
            continue;
        }
        let probe = PlanArtifactCard::new(PlanArtifact {
            path: candidate.to_string(),
            title: String::new(),
            markdown: None,
        });
        let Some(disk_path) = probe.confined_workspace_path(workspace) else {
            continue;
        };
        let Ok(markdown) = std::fs::read_to_string(&disk_path) else {
            continue;
        };
        let title = markdown
            .lines()
            .find_map(|line| line.trim().strip_prefix("# ").map(str::trim))
            .filter(|t| !t.is_empty())
            .unwrap_or("Implementation Plan")
            .to_string();
        plans.push(PlanArtifact {
            path: candidate.to_string(),
            title,
            markdown: Some(markdown),
        });
    }
    plans
}

/// Fetch and validate every page of one turn field; None on any inconsistency.
async fn full_history_field(
    bridge: &AcpBridge,
    rt: &Handle,
    session_id: &str,
    turn_index: usize,
    field: &str,
    total: usize,
    preview: &str,
) -> Option<String> {
    if preview.chars().count() >= total {
        return Some(preview.to_string());
    }
    let mut text = String::new();
    let mut offset = 0usize;
    loop {
        let b = bridge.clone();
        let sid = session_id.to_string();
        let fld = field.to_string();
        let page = rt
            .spawn(async move { b.history_content_page(&sid, turn_index, &fld, offset).await })
            .await
            .ok()?
            .ok()?;
        let end = offset.checked_add(page.content.chars().count())?;
        if page.total_chars != total
            || end > total
            || (end < total && end == offset)
            || page.next_offset != (end < total).then_some(end)
        {
            return None;
        }
        text.push_str(&page.content);
        if end == total {
            return Some(text);
        }
        offset = end;
    }
}

enum SettingsToolsResult {
    List(Vec<ToolDefinition>),
    Policy(ToolsPolicyResponse),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NavTarget {
    Home,
    Session(String),
    Notebooks,
    Teams,
    Extensions,
    Tasks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HomeTransitionDir {
    ToChat,
    ToHome,
}

#[derive(Debug, Clone)]
struct HarnessTransitionState {
    from_id: String,
    from_name: String,
    to_id: String,
    to_name: String,
    from_theme: HermesTheme,
    to_theme: HermesTheme,
    active_theme: HermesTheme,
    needs_start: bool,
    progress: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MentionScope {
    Files,
    Directories,
    Conversations,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum MentionEntryKind {
    Scope(MentionScope),
    File(String),
    Directory(String),
    Conversation { id: String, title: String },
    TerminalContext,
    Extension { name: String },
    OpenExtensions,
}

#[derive(Debug, Clone)]
struct MentionEntry {
    section: &'static str,
    icon: &'static str,
    logo: Option<(String, String)>,
    label: String,
    detail: String,
    kind: MentionEntryKind,
}

/// The interactive desktop root: sidebar + feed + composer wired to ACP.
/// The backend whose model catalog an open picker is showing.
#[derive(Debug, Clone)]
struct AdapterModelPicker {
    request_id: u64,
    instance_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BrowserTab {
    /// A Home / New Tab surface bound to a specific harness instance.
    NewTab { id: u64, harness_id: String },
    /// An open conversation session tab (runs in parallel with other tabs).
    Session { session_id: String },
}

pub struct ChatView {
    pub shell: AppShell,
    focus_handle: FocusHandle,
    modal_focus_handle: FocusHandle,
    find_focus_handle: FocusHandle,
    sidebar_search_focus_handle: FocusHandle,
    modal_focus_ring: Vec<FocusHandle>,
    modal_close_focus_handle: FocusHandle,
    modal_primary_focus_handle: FocusHandle,
    modal_return_focus: Option<FocusHandle>,
    last_modal_open: bool,
    rendered_modal: Option<(u64, ActiveModal)>,
    outgoing_modals: Vec<(u64, ActiveModal)>,
    next_modal_instance: u64,

    // Composer editor state (utf8 byte offsets, mirroring gpui examples/input.rs).
    content: String,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<Vec<WrappedLine>>,
    last_bounds: Option<Bounds<Pixels>>,
    last_line_height: Pixels,
    last_scroll_y: Pixels,
    is_selecting: bool,
    composer_undo: Vec<ComposerSnapshot>,
    composer_redo: Vec<ComposerSnapshot>,
    composer_edit_group: Option<(TextEditKind, Instant)>,
    composer_undo_break: bool,
    slash_selected: usize,
    modal_undo: Vec<ActiveModal>,
    modal_redo: Vec<ActiveModal>,
    modal_edit_group: Option<(TextEditKind, Instant)>,
    modal_undo_break: bool,
    modal_marked_range: Option<Range<usize>>,
    modal_ime_snapshot: Option<ActiveModal>,

    bridge: AcpBridge,
    /// Harness boundary: instance resolution, capability gating, and the
    /// session catalog. `bridge` is the hex adapter's transport handle, kept
    /// for the hex-only protocol surfaces the trait does not model.
    harness: HarnessRegistry,
    rt: Handle,
    workspace: PathBuf,
    preferences: DesktopPreferences,
    persist_preferences: bool,
    /// Project path armed by the first click on its remove control; the second
    /// click confirms removal. Prevents one-click destructive project removal.
    pending_project_remove: Option<String>,

    sessions: lru::LruCache<String, SessionState>,
    /// Open background tabs kept pinned outside the LRU so parallel agents
    /// never lose feed/streaming state regardless of tab count.
    tab_sessions: HashMap<String, SessionState>,
    tabs: Vec<BrowserTab>,
    closed_tabs: Vec<BrowserTab>,
    active_tab_index: usize,
    next_tab_id: u64,
    pending_restore_session: Option<String>,
    unread_tabs: HashSet<String>,
    session_load_generation: u64,
    session_list_generation: u64,
    model_picker_generation: u64,
    /// Set while the open model picker belongs to a non-HEX backend, so a
    /// selection updates that backend's default instead of the HEX session.
    adapter_model_picker: Option<AdapterModelPicker>,
    claude_auth_status: Option<crate::harness::claude::ClaudeAuthStatus>,
    /// When the cached auth status was captured; older than
    /// `CLAUDE_AUTH_PROBE_TTL` triggers a fresh probe.
    claude_auth_probed_at: Option<Instant>,
    /// A probe is already running; switching again must not spawn a second one.
    claude_auth_probe_in_flight: bool,
    qoder_auth_status: Option<crate::harness::qoder::QoderAuthStatus>,
    qoder_auth_probed_at: Option<Instant>,
    qoder_auth_probe_in_flight: bool,
    model_identity_generation: u64,
    settings_generation: u64,
    extensions_generation: u64,
    extensions_request: u64,
    /// Guards late quick-ask session creation against a closed/reopened overlay.
    quick_ask_generation: u64,
    /// Quick-ask sessions whose runtime records could not be deleted because
    /// the bridge was offline; flushed on the next reconnect.
    pending_session_discards: Vec<String>,
    /// Guards process panel results against a closed/reopened supervisor.
    processes_generation: u64,
    /// Latest process list mirrored into the right rail (survives modal close).
    sidebar_processes: Vec<RightProcessEntry>,
    sidebar_processes_rev: u64,
    worktrees: Vec<crate::git_worktrees::WorktreeInfo>,
    /// Right-side workbench (Files / Terminal / Browser / Mobile).
    workbench: crate::workbench::WorkbenchState,
    /// Focus target for workbench text fields (terminal input, address bar).
    workbench_focus_handle: FocusHandle,
    sidebar_process_poll_active: bool,
    /// Process highlighted once the supervisor's first list arrives.
    pending_process_selection: Option<String>,
    /// Latest reported context usage for one session, mirrored into the rail.
    context_usage: Option<(String, RightContextInfo)>,
    context_usage_rev: u64,
    /// Highest context threshold already announced in the feed per session.
    context_notice: HashMap<String, GaugeThreshold>,
    extension_presentation: ExtensionPresentation,
    applied_extension_theme: Option<(String, String)>,
    session_title_revisions: HashMap<String, u64>,
    title_hydration_in_flight: HashSet<String>,
    title_hydration_attempted: HashSet<String>,
    pending_inferred_session_titles: HashMap<String, String>,
    explicitly_renamed_sessions: HashSet<String>,
    llm_titled_sessions: HashSet<String>,
    creating_session: bool,
    running_turns: HashSet<String>,
    /// Assistant message id created for each session's current/most recent turn.
    /// The prompt response and the streamed `session/update` notifications race
    /// on separate paths, so all turn output reconciles into this one message.
    turn_assistants: HashMap<String, String>,
    current_model: String,
    current_provider: String,
    session_mode: SessionMode,
    last_project_mode: SessionMode,
    glow_mode_from: SessionMode,
    glow_mode_to: SessionMode,
    glow_from_color: Option<Hsla>,
    mode_text_from: SessionMode,
    mode_text_to: SessionMode,
    planning: PlanningState,
    todos_expanded: bool,
    pending_planning: HashMap<String, DeferredPlanning>,
    session_mode_options: HashMap<String, Vec<hex_harness::ModeOption>>,
    session_config_options: HashMap<String, serde_json::Value>,
    config_reapply_attempted: HashSet<String>,
    harness_diagnostics: HashMap<hex_harness::HarnessKind, Vec<String>>,
    model_id: Option<String>,
    model_catalog: Vec<ModelEntry>,
    reasoning_effort: String,
    custom_base_url: String,
    draft_model_manual: bool,
    nav_history: Vec<NavTarget>,
    nav_index: usize,
    navigating_history: bool,
    /// B28: one supervised reconnect loop at a time; re-armed on every loss.
    supervisor_active: bool,
    /// Phase 2 routing: the app opens on the Home start screen.
    show_home: bool,
    /// Prompt typed on Home before the first session exists; submitted once
    /// `adopt_session` creates the session.
    pending_home_prompt: Option<String>,
    home_connection_error: Option<String>,
    /// Whether Home's Continue list is expanded beyond `CONTINUE_DEFAULT_LIMIT`.
    home_continue_expanded: bool,
    /// Optional user-dragged sidebar width override in logical pixels.
    sidebar_width_override: Option<f32>,
    /// Active `(start_mouse_x, start_width)` while dragging the sidebar divider.
    sidebar_resize_drag: Option<(f32, f32)>,
    /// Right session-context sidebar UI state (section fold toggles).
    right_sidebar: crate::ui::RightSidebarView,
    /// Cached data snapshot for the right sidebar.
    right_sidebar_data: crate::ui::RightSidebarData,
    /// Cache key `(session_id, feed_revision, is_cloud, branch, diff_stats,
    /// subagent_version, processes_version, context_version)` to avoid
    /// re-scanning the feed every frame.
    right_sidebar_cache_key: Option<(
        Option<String>,
        u64,
        bool,
        String,
        Option<(usize, usize)>,
        u64,
        u64,
        u64,
    )>,
    /// Optional user-dragged right sidebar width override in logical pixels.
    right_sidebar_width_override: Option<f32>,
    /// Active `(start_mouse_x, start_width)` while dragging the right sidebar divider.
    right_sidebar_resize_drag: Option<(f32, f32)>,
    /// Uncommitted git diff `(additions, deletions)` for the active workspace, if in a git repo.
    git_diff_stats: Option<(usize, usize)>,
    /// Cached structured subagents per session ID from `session/subagents`.
    session_subagents: HashMap<String, Vec<hex_protocol::models::SubagentInfo>>,
    /// Monotonic counter bumped when `session_subagents` updates.
    right_sidebar_subagent_version: u64,
    /// Cached `cloud/auth/status` for the sidebar footer and header device chip.
    cloud_status: Option<CloudAuthStatus>,
    /// Project-scoped Notebooks destination state.
    show_notebooks: bool,
    notebooks_workspace: crate::ui::notebooks::NotebookWorkspace,
    notebook_cell_cancel: Option<tokio::sync::watch::Sender<bool>>,
    /// Bumped by every notebooks store load so an in-flight startup preload
    /// cannot overwrite state a later synchronous load already applied.
    notebooks_load_generation: usize,
    /// Live Teams destination and its session-scoped runtime state.
    show_teams: bool,
    team_workspace: TeamWorkspace,
    /// Full-page Extensions destination below Teams in the sidebar.
    show_extensions: bool,
    extensions_page: ExtensionsModal,
    extensions_search_request: u64,
    /// Full-page Cloud Tasks destination below Extensions in the sidebar.
    show_tasks: bool,
    /// Safari-style Tab Overview grid showing all open tabs.
    show_tab_overview: bool,
    cloud_tasks: CloudTasksView,
    cloud_tasks_generation: u64,
    cloud_tasks_poll_active: bool,
    composer_bloom_gen: u64,
    /// Latest verified update plan from `cloud/update/check` (signed in only).
    cloud_update: Option<CloudUpdatePlan>,
    /// Current or exiting banner content kept mounted until its springs settle.
    update_banner_visual: Option<UpdateBannerVisual>,
    /// Optional update line the user dismissed; a new version line re-shows it.
    update_banner_dismissed: Option<String>,
    /// Start instant of the current process, used for the cold-start metric.
    started_at: Instant,
    /// One-shot guard so an opt-in telemetry cold start is reported only once.
    telemetry_cold_start_sent: bool,
    /// Per-session turn start instants feeding the client-health metric.
    turn_started: HashMap<String, Instant>,
    /// Set once an oversize draft is reported so the notice does not repeat
    /// on every keystroke while the draft stays over the persist limit.
    draft_oversize_warned: bool,
    /// Scroll state of the bottom-anchored message list; owned here because
    /// `AppShell` derives Debug/Clone/PartialEq and `ListState` cannot.
    feed_list: ListState,
    /// Scroll state for the outgoing session crossfade layer.
    outgoing_feed_list: ListState,
    /// Feed item count currently spliced into `feed_list`.
    feed_synced_count: usize,
    /// Feed content revision whose row measurements are reflected in `feed_list`.
    feed_synced_revision: u64,
    /// Session id currently reflected in `feed_list` so session swaps reset measurements.
    feed_synced_session_id: Option<String>,
    /// Streaming row index synced into `feed_list`, preserved across turn completion so `finish_streaming` can splice instead of resetting all row heights.
    feed_synced_streaming_row: Option<usize>,
    /// Row to restore when the next feed render syncs a new session (P1.6).
    feed_scroll_target: Option<usize>,
    /// Row index whose disclosure just toggled so only that row remeasures without resetting scroll.
    feed_pending_splice_row: Option<usize>,
    /// Durable per-session composer drafts persisted beside preferences.
    drafts: DraftStore,
    /// True while a debounced draft flush is scheduled.
    draft_flush_pending: bool,
    /// Last observed window activation state, driving badge and notification decisions.
    window_is_active: bool,
    /// Turns that finished while the window was inactive (Dock badge count).
    unread_completions: usize,
    /// Dock badge count last applied to the platform, to skip redundant writes.
    dock_badge_count: usize,
    /// In-conversation find bar state (Cmd+F).
    find: ConversationFind,
    /// Feed revision the find matches were last computed against, so live
    /// feed mutations re-run the search instead of jumping to stale rows.
    find_feed_revision: u64,
    /// Prompts queued per session while a turn is running.
    queued_prompts: HashMap<String, PromptQueue>,
    /// Workspace files indexed for composer `@`-mentions.
    mention_files: Vec<String>,
    /// Unique workspace-relative directory paths derived from `mention_files`.
    mention_folders: Vec<String>,
    /// Active drill-down category in the `@`-mention menu.
    mention_scope: Option<MentionScope>,
    /// Workspace the mention index was built for.
    mention_scan_workspace: Option<PathBuf>,
    /// True while a workspace scan is running.
    mention_scan_started: bool,
    /// When the last workspace scan completed; the index rescan after a TTL.
    mention_scanned_at: Option<Instant>,
    /// Highlighted row in the mention popover.
    mention_selected: usize,
    /// Scroll handle for the mention popover so keyboard selection stays visible.
    mention_scroll: gpui::ScrollHandle,
    /// Popover child index per mention row (section headers shift row offsets).
    mention_child_indices: Vec<usize>,
    /// `@` byte offset dismissed with Escape, kept hidden until leaving that token.
    mention_dismissed: Option<usize>,
    /// Currently hovered turn index in the right-edge turn minimap.
    hovered_turn_ix: Option<usize>,
    /// Last hovered turn index kept for smooth preview fade-out.
    last_hovered_turn_ix: Option<usize>,
    /// Latest painted bounds of the turn minimap rail for continuous zone hover.
    turn_rail_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Transcript recap to prefix onto the next prompt of a forked session.
    fork_context: HashMap<String, String>,
    /// Armed edit-and-resend awaiting composer submit.
    pending_edit_resend: Option<PendingEditResend>,
    /// Outgoing feed captured by the latest completed session swap.
    pending_session_transition: Option<SessionTransition>,
    /// Outgoing feed captured while an uncached session is still loading.
    deferred_session_transition: Option<SessionTransition>,
    /// Previous session kept mounted while its crossfade exits.
    outgoing_session_feed: Option<MessageFeed>,
    /// Reused layer springs preserve momentum across rapid session switches.
    session_incoming_motion: Option<motion::RevealMotion>,
    session_outgoing_motion: Option<motion::RevealMotion>,
    /// Operator-attached local file paths pending inclusion in the next prompt.
    attachments: Vec<String>,
    /// Removed chips stay mounted until their exit springs settle.
    outgoing_attachments: Vec<String>,
    approval_visuals: HashMap<String, ApprovalVisual>,
    /// When the first reasoning chunk arrived per session, for the
    /// "Thought for Ns" header on turn completion.
    thought_starts: HashMap<String, Instant>,
    /// Connected ACP server version string (for the About modal).
    server_version: Option<String>,
    /// Latest painted bounds of the composer's `model_pill_button` for anchoring the model popover.
    model_pill_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the sidebar agent switcher for anchoring the top-left popover.
    agent_pill_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the Home dock project button for anchoring the project picker.
    project_pill_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Pre-built sidebar click callbacks reused across frames without per-render Rc allocations.
    cached_sidebar_handlers: SidebarHandlers,
    /// Latest painted bounds of the effort scrubber tray for pointer drag-to-scrub.
    effort_track_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// True while dragging along the reasoning effort scrubber tray.
    effort_drag_active: bool,
    /// Continuous normalized position `[0.0..1.0]` along the slider while dragging.
    effort_drag_t: Option<f32>,
    /// Whether the startup "Connected" top popup is actively targeting visible.
    connection_popup_visible: bool,
    /// Keeps the startup "Connected" popup mounted while its exit springs settle.
    connection_popup_mounted: bool,
    /// Ensures the startup "Connected" top popup only fires once at launch.
    connection_popup_shown_once: bool,
    /// Generation counter cancelling stale auto-dismiss timers for the popup.
    connection_popup_generation: u64,
    /// Transient toast notification queue, active item, pause state, and generation.
    toast_message: Option<String>,
    toast_generation: u64,
    /// Whether the current toast reports an error (longer dwell, error styling).
    toast_is_error: bool,
    toast_active: Option<ToastItem>,
    toast_queue: std::collections::VecDeque<ToastItem>,
    toast_paused: bool,
    /// Active floating right-click context menu.
    context_menu: Option<ContextMenuState>,
    /// Latest painted feed viewport bounds used for selection edge auto-scroll.
    feed_viewport_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Monotonic sequence & serialization mutex for non-blocking background prefs saves.
    prefs_save_seq: std::sync::Arc<std::sync::atomic::AtomicU64>,
    prefs_save_lock: std::sync::Arc<std::sync::Mutex<()>>,
    /// Last native window title pushed to the platform, to avoid redundant updates.
    last_window_title: Option<String>,
    /// Deferred `window.remove_window()` triggered from modal keyboard confirm.
    pending_close_window: bool,
    /// True when the user scrolled up away from the bottom of the feed.
    feed_scrolled_up: std::sync::Arc<std::sync::atomic::AtomicBool>,
    feed_scroll_anim: Option<(f32, f32)>,
    /// Feed row handlers depend only on `(entity, assistant id)`, so each id is
    /// built once and reused instead of allocating nine closures per repaint.
    action_bar_handlers: Rc<std::cell::RefCell<HashMap<String, ActionBarHandlers>>>,
    /// Active Home <-> Chat transition direction when animating between views.
    home_transition_dir: Option<HomeTransitionDir>,
    /// Whether the pending Home <-> Chat transition still needs its spring targets started.
    home_transition_needs_start: bool,
    /// Active soft-dissolve + theme morph transition between harnesses.
    harness_transition: Option<HarnessTransitionState>,
    /// Suppresses replaying `home_logo_rise` right after an inline harness transition finishes.
    skip_hero_entrance: bool,
    /// Latest painted bounds of the main workspace pane for Home <-> Chat interpolation.
    home_workspace_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the Home composer card.
    home_composer_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the Session docked composer wrapper.
    session_composer_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the glowing Session composer card itself
    /// (excluding context bar, todo stack, and outer padding).
    session_composer_card_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Live painted height of the Session composer slot during a ToChat transition.
    transition_session_height: Rc<std::cell::Cell<Option<f32>>>,
    /// True when the user explicitly opened the right sidebar even without session activity.
    right_sidebar_force_open: bool,
}

impl Focusable for ChatView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ChatView {
    pub fn new(bridge: AcpBridge, rt: Handle, workspace: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::build(
            bridge,
            rt,
            workspace,
            DesktopPreferences::default(),
            false,
            cx,
        )
    }

    pub fn new_with_preferences_for_test(
        bridge: AcpBridge,
        rt: Handle,
        workspace: PathBuf,
        preferences: DesktopPreferences,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(bridge, rt, workspace, preferences, false, cx)
    }

    pub fn set_show_home_for_test(&mut self, show_home: bool, cx: &mut Context<Self>) {
        self.show_home = show_home;
        cx.notify();
    }

    /// Test helper: seeds the tab strip directly, bypassing preference
    /// persistence, so restore logic can be exercised deterministically.
    #[cfg(test)]
    pub(super) fn seed_tabs_for_test(&mut self, tabs: Vec<BrowserTab>, active_index: usize) {
        self.tabs = tabs;
        self.active_tab_index = active_index.min(self.tabs.len().saturating_sub(1));
        self.next_tab_id = self
            .tabs
            .iter()
            .map(|tab| match tab {
                BrowserTab::NewTab { id, .. } => *id,
                BrowserTab::Session { .. } => 0,
            })
            .max()
            .unwrap_or(0)
            + 1;
    }

    /// Test helper: exercises the same validation applied when restoring
    /// persisted bounds on relaunch.
    #[cfg(test)]
    pub(super) fn validated_restore_bounds_for_test(
        preferences: &DesktopPreferences,
        display: Bounds<Pixels>,
    ) -> Option<Bounds<Pixels>> {
        let config = WindowConfig::default();
        preferences
            .window_bounds
            .as_ref()
            .map(|saved| config.clamp_to_display(saved, display))
            .or_else(|| Some(config.centered_on_display(display)))
    }

    fn with_preferences(
        bridge: AcpBridge,
        rt: Handle,
        workspace: PathBuf,
        preferences: DesktopPreferences,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(bridge, rt, workspace, preferences, true, cx)
    }

    fn build(
        bridge: AcpBridge,
        rt: Handle,
        workspace: PathBuf,
        preferences: DesktopPreferences,
        persist_preferences: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        // ⌘Q and other quit paths never reach on_close_window; persist drafts
        // (and queued prompts folded into them) before the process exits.
        cx.on_app_quit(|view, _cx| {
            view.fold_queues_into_drafts();
            view.flush_drafts();
            let _ = view.flush_desktop_preferences_sync();
            async {}
        })
        .detach();
        let has_workspace = !workspace.as_os_str().is_empty();
        let workspace_name = if has_workspace {
            workspace
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Workspace".to_string())
        } else {
            "No project".to_string()
        };

        // Test-driver views are built with `persist_preferences = false`; keep
        // their fixture sessions in memory so they never touch the live
        // `session_catalog.json` (or read a developer's routing choices).
        let mut harness = if persist_preferences {
            HarnessRegistry::new(bridge.clone())
        } else {
            HarnessRegistry::with_catalog_path(bridge.clone(), None)
        };
        if !preferences.harness_instance.is_empty() {
            let resolved = harness.resolve_preferred_instance_id(&preferences.harness_instance);
            harness.set_active(&resolved);
        }
        let mut shell = AppShell::new().with_acp_bridge(bridge.clone());
        shell.set_sidebar_collapsed(preferences.sidebar_collapsed);
        shell.set_right_sidebar_collapsed(preferences.right_sidebar_collapsed);
        shell.sidebar.has_active_project = has_workspace;
        shell.sidebar.active_project_path =
            has_workspace.then(|| workspace.to_string_lossy().to_string());
        // B35: the git branch is resolved off the UI thread; show a placeholder
        // until the background lookup completes instead of blocking startup.
        shell
            .sidebar
            .set_workspace(workspace_name, if has_workspace { "…" } else { "" });
        shell.sidebar.provider_status.state = if bridge.is_connected() {
            ProviderState::Connected
        } else {
            ProviderState::Offline
        };
        // Honest identity until the runtime reports the real provider/model.
        shell.sidebar.provider_status.provider_name = String::new();
        shell.sidebar.provider_status.model_name = String::new();
        shell.sidebar.active_agent_name = harness.active_instance_name();
        shell.sidebar.active_agent_id = harness.active_id().as_str().to_string();
        shell
            .sidebar
            .session_list
            .set_harness_filter(Some(harness.agent_key_for_instance(harness.active_id())));
        shell.composer.model_pill.set_loading();

        let cached_models = preferences.cached_models.clone();
        let mut team_workspace = TeamWorkspace::default();
        team_workspace.team_id = preferences.team_id.clone();
        team_workspace.project_session_id = preferences.project_session_id.clone();

        let initial_sidebar_width = preferences.sidebar_width.map(|w| w as f32);
        let initial_right_sidebar_width = preferences.right_sidebar_width.map(|w| w as f32);
        let feed_scrolled_up = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let feed_list = ListState::new(0, ListAlignment::Bottom, px(1000.));
        {
            let scrolled_flag = std::sync::Arc::clone(&feed_scrolled_up);
            feed_list.set_scroll_handler(move |event, _window, _cx| {
                let away =
                    event.is_scrolled && event.count > 0 && event.visible_range.end < event.count;
                scrolled_flag.store(away, std::sync::atomic::Ordering::Relaxed);
            });
        }

        let active_harness_id = shell.sidebar.active_agent_id.clone();
        let agent_pill_bounds = Rc::new(std::cell::Cell::new(None));
        let cached_sidebar_handlers = {
            let weak = cx.entity().downgrade();
            let (on_search, on_search_close) = sidebar_search::search_handlers(weak.clone());
            SidebarHandlers {
                on_open_agent_picker: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_agent_picker(cx)).ok();
                    })
                }),
                agent_pill_bounds: Some(Rc::clone(&agent_pill_bounds)),
                on_new_chat: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.request_new_chat(cx)).ok();
                    })
                }),
                on_select_session: Some({
                    let weak = weak.clone();
                    Rc::new(move |id, event, _, cx| {
                        let new_tab = event.modifiers().platform;
                        weak.update(cx, |this, cx| this.switch_session_tab(id, new_tab, cx))
                            .ok();
                    })
                }),
                on_needs_you: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_first_pending_approval(cx))
                            .ok();
                    })
                }),
                on_notebooks: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_notebooks(cx)).ok();
                    })
                }),
                on_teams: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_teams(cx)).ok();
                    })
                }),
                on_extensions: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_extensions(cx)).ok();
                    })
                }),
                on_tasks: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_tasks(cx)).ok();
                    })
                }),
                on_search: Some(on_search),
                on_search_close: Some(on_search_close),
                on_settings: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, window, cx| {
                        weak.update(cx, |this, cx| {
                            this.on_open_settings(&shortcuts::OpenSettings, window, cx);
                        })
                        .ok();
                    })
                }),
                on_toggle_project: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| {
                            this.shell.sidebar.projects_collapsed =
                                !this.shell.sidebar.projects_collapsed;
                            cx.notify();
                        })
                        .ok();
                    })
                }),
                on_toggle_project_group: Some({
                    let weak = weak.clone();
                    Rc::new(move |key, _, _, cx| {
                        weak.update(cx, |this, cx| {
                            if !this.shell.sidebar.collapsed_projects.remove(&key) {
                                this.shell.sidebar.collapsed_projects.insert(key);
                            }
                            cx.notify();
                        })
                        .ok();
                    })
                }),
                on_toggle_projects_list: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| {
                            this.shell.sidebar.projects_list_expanded =
                                !this.shell.sidebar.projects_list_expanded;
                            cx.notify();
                        })
                        .ok();
                    })
                }),
                on_toggle_project_chats: Some({
                    let weak = weak.clone();
                    Rc::new(move |key, _, _, cx| {
                        weak.update(cx, |this, cx| {
                            if !this.shell.sidebar.expanded_project_chats.remove(&key) {
                                this.shell.sidebar.expanded_project_chats.insert(key);
                            }
                            cx.notify();
                        })
                        .ok();
                    })
                }),
                on_add_project: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_project_picker(cx))
                            .ok();
                    })
                }),
                on_select_project: Some({
                    let weak = weak.clone();
                    Rc::new(move |path, _, _, cx| {
                        weak.update(cx, |this, cx| this.switch_project(path, cx))
                            .ok();
                    })
                }),
                on_remove_project: Some({
                    let weak = weak.clone();
                    Rc::new(move |path, _, _, cx| {
                        weak.update(cx, |this, cx| this.request_remove_project(path, cx))
                            .ok();
                    })
                }),
                on_project_context_menu: Some({
                    let weak = weak.clone();
                    Rc::new(move |path, pos, _, cx| {
                        weak.update(cx, |this, cx| {
                            this.open_project_context_menu(path.clone(), pos, cx)
                        })
                        .ok();
                    })
                }),
                on_account: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.open_account_modal(cx)).ok();
                    })
                }),
                on_session_actions: {
                    let weak = weak.clone();
                    Some(Rc::new(move |id, _, _, cx| {
                        weak.update(cx, |this, cx| this.open_session_actions(id, cx))
                            .ok();
                    }))
                },
                on_session_context_menu: {
                    let weak = weak.clone();
                    Some(Rc::new(move |id, pos, _, cx| {
                        weak.update(cx, |this, cx| {
                            this.open_session_context_menu(id.clone(), pos, cx)
                        })
                        .ok();
                    }))
                },
                on_retry_connect: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.begin_supervision(cx)).ok();
                    })
                }),
                on_retry_sessions: Some({
                    let weak = weak.clone();
                    Rc::new(move |_, _, cx| {
                        weak.update(cx, |this, cx| this.refresh_session_list(cx))
                            .ok();
                    })
                }),
            }
        };
        let (restored_tabs, restored_active_tab, next_tab_id, pending_restore_session) =
            if persist_preferences && !preferences.open_tabs.is_empty() {
                let mut tabs = Vec::with_capacity(preferences.open_tabs.len());
                let mut next_id = 1u64;
                for saved in &preferences.open_tabs {
                    match saved {
                        crate::preferences::SavedTab::Session { session_id }
                            if !session_id.trim().is_empty() =>
                        {
                            tabs.push(BrowserTab::Session {
                                session_id: session_id.clone(),
                            });
                        }
                        crate::preferences::SavedTab::NewTab { harness_id } => {
                            tabs.push(BrowserTab::NewTab {
                                id: next_id,
                                harness_id: harness_id.clone(),
                            });
                            next_id += 1;
                        }
                        crate::preferences::SavedTab::Session { .. } => {}
                    }
                }
                if tabs.is_empty() {
                    (
                        vec![BrowserTab::NewTab {
                            id: 1,
                            harness_id: active_harness_id.clone(),
                        }],
                        0,
                        2,
                        None,
                    )
                } else {
                    let active = preferences.active_tab.min(tabs.len() - 1);
                    let restore_sid = match &tabs[active] {
                        BrowserTab::Session { session_id } => Some(session_id.clone()),
                        BrowserTab::NewTab { .. } => None,
                    };
                    (tabs, active, next_id.max(2), restore_sid)
                }
            } else {
                (
                    vec![BrowserTab::NewTab {
                        id: 1,
                        harness_id: active_harness_id.clone(),
                    }],
                    0,
                    2,
                    None,
                )
            };
        let mut view = Self {
            shell,
            focus_handle: cx.focus_handle(),
            modal_focus_handle: cx.focus_handle(),
            find_focus_handle: cx.focus_handle(),
            sidebar_search_focus_handle: cx.focus_handle(),
            modal_focus_ring: Vec::new(),
            modal_close_focus_handle: cx.focus_handle(),
            modal_primary_focus_handle: cx.focus_handle(),
            modal_return_focus: None,
            last_modal_open: false,
            rendered_modal: None,
            outgoing_modals: Vec::new(),
            next_modal_instance: 0,
            content: String::new(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            last_line_height: px(20.0),
            last_scroll_y: px(0.0),
            is_selecting: false,
            drafts: DraftStore::load(),
            draft_flush_pending: false,
            window_is_active: true,
            unread_completions: 0,
            dock_badge_count: 0,
            find: ConversationFind::default(),
            find_feed_revision: 0,
            queued_prompts: HashMap::new(),
            mention_files: Vec::new(),
            mention_folders: Vec::new(),
            mention_scope: None,
            mention_scan_workspace: None,
            mention_scan_started: false,
            mention_scanned_at: None,
            mention_selected: 0,
            mention_scroll: gpui::ScrollHandle::new(),
            mention_child_indices: Vec::new(),
            mention_dismissed: None,
            hovered_turn_ix: None,
            last_hovered_turn_ix: None,
            turn_rail_bounds: Rc::new(std::cell::Cell::new(None)),
            fork_context: HashMap::new(),
            pending_edit_resend: None,
            composer_undo: Vec::new(),
            composer_redo: Vec::new(),
            composer_edit_group: None,
            composer_undo_break: false,
            slash_selected: 0,
            modal_undo: Vec::new(),
            modal_redo: Vec::new(),
            modal_edit_group: None,
            modal_undo_break: false,
            modal_marked_range: None,
            modal_ime_snapshot: None,
            bridge,
            harness,
            rt,
            workspace,
            preferences,
            persist_preferences,
            pending_project_remove: None,
            sessions: lru::LruCache::new(
                NonZeroUsize::new(SESSION_CACHE_CAPACITY)
                    .expect("session cache capacity must be non-zero"),
            ),
            tab_sessions: HashMap::new(),
            tabs: restored_tabs,
            closed_tabs: Vec::new(),
            active_tab_index: restored_active_tab,
            next_tab_id,
            pending_restore_session,
            unread_tabs: HashSet::new(),
            session_load_generation: 0,
            session_list_generation: 0,
            model_picker_generation: 0,
            adapter_model_picker: None,
            claude_auth_status: None,
            claude_auth_probed_at: None,
            claude_auth_probe_in_flight: false,
            qoder_auth_status: None,
            qoder_auth_probed_at: None,
            qoder_auth_probe_in_flight: false,
            model_identity_generation: 0,
            settings_generation: 0,
            extensions_generation: 0,
            extensions_request: 0,
            quick_ask_generation: 0,
            pending_session_discards: Vec::new(),
            processes_generation: 0,
            sidebar_processes: Vec::new(),
            sidebar_processes_rev: 0,
            worktrees: Vec::new(),
            workbench: crate::workbench::WorkbenchState::default(),
            workbench_focus_handle: cx.focus_handle(),
            sidebar_process_poll_active: false,
            pending_process_selection: None,
            context_usage: None,
            context_usage_rev: 0,
            context_notice: HashMap::new(),
            extension_presentation: ExtensionPresentation::default(),
            applied_extension_theme: None,
            session_title_revisions: HashMap::new(),
            title_hydration_in_flight: HashSet::new(),
            title_hydration_attempted: HashSet::new(),
            pending_inferred_session_titles: HashMap::new(),
            explicitly_renamed_sessions: HashSet::new(),
            llm_titled_sessions: HashSet::new(),
            creating_session: false,
            running_turns: HashSet::new(),
            turn_assistants: HashMap::new(),
            current_model: String::new(),
            current_provider: String::new(),
            session_mode: SessionMode::Agent,
            last_project_mode: SessionMode::Agent,
            glow_mode_from: SessionMode::Agent,
            glow_mode_to: SessionMode::Agent,
            glow_from_color: None,
            mode_text_from: SessionMode::Agent,
            mode_text_to: SessionMode::Agent,
            planning: PlanningState::default(),
            todos_expanded: true,
            pending_planning: HashMap::new(),
            session_mode_options: HashMap::new(),
            session_config_options: HashMap::new(),
            config_reapply_attempted: HashSet::new(),

            harness_diagnostics: HashMap::new(),
            model_id: None,
            model_catalog: cached_models,
            reasoning_effort: String::new(),
            custom_base_url: String::new(),
            draft_model_manual: false,
            nav_history: vec![NavTarget::Home],
            nav_index: 0,
            navigating_history: false,
            supervisor_active: false,
            show_home: true,
            pending_home_prompt: None,
            home_connection_error: None,
            home_continue_expanded: false,
            sidebar_width_override: initial_sidebar_width,
            sidebar_resize_drag: None,
            right_sidebar: crate::ui::RightSidebarView::new(),
            right_sidebar_data: crate::ui::RightSidebarData::default(),
            right_sidebar_cache_key: None,
            right_sidebar_width_override: initial_right_sidebar_width,
            right_sidebar_resize_drag: None,
            git_diff_stats: None,
            session_subagents: HashMap::new(),
            right_sidebar_subagent_version: 0,
            cloud_status: None,
            show_notebooks: false,
            notebooks_workspace: crate::ui::notebooks::NotebookWorkspace::new(),
            notebook_cell_cancel: None,
            notebooks_load_generation: 0,
            show_teams: false,
            team_workspace,
            show_extensions: false,
            extensions_page: ExtensionsModal::new(),
            extensions_search_request: 0,
            show_tasks: false,
            show_tab_overview: false,
            cloud_tasks: CloudTasksView::new(),
            cloud_tasks_generation: 0,
            cloud_tasks_poll_active: false,
            composer_bloom_gen: 0,
            cloud_update: None,
            update_banner_visual: None,
            update_banner_dismissed: None,
            started_at: Instant::now(),
            telemetry_cold_start_sent: false,
            turn_started: HashMap::new(),
            draft_oversize_warned: false,
            feed_list,
            outgoing_feed_list: ListState::new(0, ListAlignment::Bottom, px(1000.)),
            feed_synced_count: 0,
            feed_synced_revision: 0,
            feed_synced_session_id: None,
            feed_synced_streaming_row: None,
            feed_scroll_target: None,
            feed_pending_splice_row: None,
            pending_session_transition: None,
            deferred_session_transition: None,
            outgoing_session_feed: None,
            session_incoming_motion: None,
            session_outgoing_motion: None,
            attachments: Vec::new(),
            outgoing_attachments: Vec::new(),
            approval_visuals: HashMap::new(),
            thought_starts: HashMap::new(),
            server_version: None,
            model_pill_bounds: Rc::new(std::cell::Cell::new(None)),
            agent_pill_bounds,
            project_pill_bounds: Rc::new(std::cell::Cell::new(None)),
            cached_sidebar_handlers,
            effort_track_bounds: Rc::new(std::cell::Cell::new(None)),
            effort_drag_active: false,
            effort_drag_t: None,
            connection_popup_visible: false,
            connection_popup_mounted: false,
            connection_popup_shown_once: false,
            connection_popup_generation: 0,
            toast_message: None,
            toast_generation: 0,
            toast_is_error: false,
            toast_active: None,
            toast_queue: std::collections::VecDeque::new(),
            toast_paused: false,
            context_menu: None,
            feed_viewport_bounds: Rc::new(std::cell::Cell::new(None)),
            prefs_save_seq: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            prefs_save_lock: std::sync::Arc::new(std::sync::Mutex::new(())),
            last_window_title: None,
            pending_close_window: false,
            feed_scrolled_up,
            feed_scroll_anim: None,
            action_bar_handlers: Rc::new(std::cell::RefCell::new(HashMap::new())),
            home_transition_dir: None,
            home_transition_needs_start: false,
            harness_transition: None,
            skip_hero_entrance: false,
            home_workspace_bounds: Rc::new(std::cell::Cell::new(None)),
            home_composer_bounds: Rc::new(std::cell::Cell::new(None)),
            session_composer_bounds: Rc::new(std::cell::Cell::new(None)),
            session_composer_card_bounds: Rc::new(std::cell::Cell::new(None)),
            transition_session_height: Rc::new(std::cell::Cell::new(None)),
            right_sidebar_force_open: false,
        };
        view.sync_context_thresholds();
        cx.set_global(view.configured_extension_theme());
        if !view.harness.is_hex_active() {
            view.sync_composer_harness_model_state(cx);
            view.probe_active_harness_auth(cx);
        }
        view.start_event_pump(cx);
        view.start_git_branch_lookup(cx);
        view.preload_notebooks_store(cx);
        view.refresh_cloud_status(cx);
        view.maybe_trigger_startup_connected_popup(cx);
        if view.persist_preferences {
            let saved = view.preferences.workbench.clone();
            view.workbench.restore(&saved);
        }
        cx.set_global(KeybindCaptureTarget(Some(cx.entity().downgrade())));
        view
    }

    /// Queues a coalesced, non-blocking write of desktop preferences to disk so
    /// UI handlers never stall on synchronous file I/O.
    fn save_desktop_preferences(&mut self) -> Result<(), String> {
        if !self.persist_preferences {
            return Ok(());
        }
        let seq = self
            .prefs_save_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let latest_seq = std::sync::Arc::clone(&self.prefs_save_seq);
        let lock = std::sync::Arc::clone(&self.prefs_save_lock);
        let prefs = self.preferences.clone();
        self.rt.spawn_blocking(move || {
            let _guard = lock.lock();
            if latest_seq.load(std::sync::atomic::Ordering::SeqCst) != seq {
                return;
            }
            if let Err(error) = prefs.save() {
                log::warn!("failed to save desktop preferences asynchronously: {error}");
            }
        });
        Ok(())
    }

    /// Synchronous preference write used strictly on close/quit shutdown paths.
    pub(super) fn flush_desktop_preferences_sync(&mut self) -> Result<(), String> {
        if !self.persist_preferences {
            return Ok(());
        }
        self.prefs_save_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _guard = self.prefs_save_lock.lock();
        self.preferences.save()
    }

    fn persist_team_selection(&mut self) {
        self.preferences.team_id = self.team_workspace.team_id.clone();
        self.preferences.project_session_id = self.team_workspace.project_session_id.clone();
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save Teams selection: {error}");
        }
    }

    fn configured_extension_theme(&self) -> HermesTheme {
        let selected =
            self.applied_extension_theme
                .as_ref()
                .and_then(|(extension_id, theme_id)| {
                    self.extension_presentation
                        .themes
                        .iter()
                        .find(|theme| &theme.extension_id == extension_id && &theme.id == theme_id)
                });
        let base = HermesTheme::configured_with_text_scale(
            self.preferences.theme,
            self.preferences.density,
            self.preferences.text_size,
        );
        match selected {
            Some(ext) => base.with_extension_colors(&ext.colors),
            None if self.preferences.follow_agent_palette => {
                base.with_harness_branding(self.harness.active_id().as_str())
            }
            None => base,
        }
    }

    fn apply_extension_presentation(
        &mut self,
        presentation: ExtensionPresentation,
        cx: &mut Context<Self>,
    ) {
        self.extension_presentation = presentation;
        if self
            .applied_extension_theme
            .as_ref()
            .is_some_and(|(extension_id, theme_id)| {
                !self
                    .extension_presentation
                    .themes
                    .iter()
                    .any(|theme| &theme.extension_id == extension_id && &theme.id == theme_id)
            })
        {
            self.applied_extension_theme = None;
        }
        cx.set_global(self.configured_extension_theme());
        let update_feed = |feed: &mut MessageFeed| {
            for index in 0..feed.messages.len() {
                let Some(MessageItem::Assistant(assistant)) = feed.get_mut_item(index) else {
                    continue;
                };
                for card in &mut assistant.tool_calls {
                    card.set_presentation(
                        self.extension_presentation
                            .card_for_tool(&card.tool_name)
                            .cloned(),
                    );
                }
            }
            feed.mark_changed();
        };
        update_feed(&mut self.shell.feed);
        for (_, session) in self.sessions.iter_mut() {
            update_feed(&mut session.feed);
        }
        for (_, session) in self.tab_sessions.iter_mut() {
            update_feed(&mut session.feed);
        }
        cx.notify();
    }

    fn apply_desktop_preferences(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let result = self.save_desktop_preferences();
        if result.is_ok() {
            configure_keybindings(cx, &self.preferences);
            cx.set_global(self.configured_extension_theme());
            motion::MotionSystem::set_policy(
                cx,
                self.preferences.motion.policy(motion::reduced_motion()),
            );
            self.shell
                .set_sidebar_collapsed(self.preferences.sidebar_collapsed);
            self.sync_context_thresholds();
        }
        cx.notify();
        result
    }

    /// Applies the configured warning/critical bands to the gauge and the rail,
    /// then re-bands the last reported usage under the new thresholds.
    fn sync_context_thresholds(&mut self) {
        let (warning, critical) = self.preferences.context_thresholds();
        self.shell
            .composer
            .token_gauge
            .set_thresholds(warning, critical);
        if let Some((_, info)) = self.context_usage.as_mut() {
            info.status =
                RightContextStatus::for_usage(info.used_tokens, info.max_tokens, warning, critical);
        }
        self.context_usage_rev = self.context_usage_rev.wrapping_add(1);
        // New bands change what deserves a notice; re-arm every session.
        self.context_notice.clear();
    }

    fn reset_context_usage(&mut self) {
        self.shell
            .composer
            .token_gauge
            .set_tokens(0, self.preferences.context_limit());
        self.context_usage = None;
        self.context_usage_rev = self.context_usage_rev.wrapping_add(1);
    }

    /// Mirrors a completed turn's usage into the composer gauge and the rail.
    fn record_turn_usage(
        &mut self,
        session_id: &str,
        input_tokens: u64,
        output_tokens: u64,
        context_limit: Option<u64>,
    ) {
        if self.shell.active_session_id.as_deref() != Some(session_id) {
            return;
        }
        let (warning, critical) = self.preferences.context_thresholds();
        let limit = context_limit
            .filter(|limit| *limit > 0)
            .map(|limit| limit as usize)
            .unwrap_or_else(|| self.preferences.context_limit());
        let used = input_tokens as usize;
        let output = output_tokens as usize;
        self.shell
            .composer
            .token_gauge
            .set_thresholds(warning, critical);
        self.shell.composer.token_gauge.set_tokens(used, limit);
        self.context_usage = Some((
            session_id.to_string(),
            RightContextInfo {
                used_tokens: used,
                max_tokens: limit,
                last_output_tokens: output,
                status: RightContextStatus::for_usage(used, limit, warning, critical),
            },
        ));
        self.context_usage_rev = self.context_usage_rev.wrapping_add(1);
        self.announce_context_threshold(session_id, used, limit);
    }

    /// Announces crossing into a new band once per session; a drop back below
    /// a band (for example after runtime compaction) re-arms it.
    fn announce_context_threshold(&mut self, session_id: &str, used: usize, limit: usize) {
        let level = self.shell.composer.token_gauge.threshold();
        let previous = self
            .context_notice
            .get(session_id)
            .copied()
            .unwrap_or(GaugeThreshold::Normal);
        if level <= previous {
            self.context_notice.insert(session_id.to_string(), level);
            return;
        }
        let percentage = (used as f64 / limit.max(1) as f64 * 100.0).round() as u32;
        let message = if level == GaugeThreshold::Critical {
            format!(
                "Context {percentage}% full ({} / {}) — consider starting a fresh session.",
                format_token_number(used),
                format_token_number(limit)
            )
        } else {
            format!(
                "Context {percentage}% full ({} / {}).",
                format_token_number(used),
                format_token_number(limit)
            )
        };
        self.shell.feed.add_system_notice(message);
        self.context_notice.insert(session_id.to_string(), level);
    }

    fn toggle_sidebar_and_save(&mut self, cx: &mut Context<Self>) {
        self.shell.toggle_sidebar();
        self.preferences.sidebar_collapsed = self.shell.sidebar_collapsed;
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save desktop preferences: {error}");
        }
        cx.notify();
    }

    fn is_right_sidebar_visible(&self) -> bool {
        !self.shell.right_sidebar_collapsed
            && (self.right_sidebar_data.has_activity() || self.right_sidebar_force_open)
    }

    fn toggle_right_sidebar_and_save(&mut self, cx: &mut Context<Self>) {
        let currently_visible = self.is_right_sidebar_visible();
        if currently_visible {
            self.shell.set_right_sidebar_collapsed(true);
            self.right_sidebar_force_open = false;
        } else {
            self.shell.set_right_sidebar_collapsed(false);
            self.right_sidebar_force_open = true;
        }
        self.preferences.right_sidebar_collapsed = self.shell.right_sidebar_collapsed;
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save desktop preferences: {error}");
        }
        cx.notify();
    }

    /// Start, refresh, flush, or stop the explicitly selected Teams session.
    fn run_team_action(&mut self, action: &str, cx: &mut Context<Self>) {
        let action = match action {
            "start" => TeamAction::Start,
            "stop" => TeamAction::Stop,
            "flush" => TeamAction::Flush,
            _ => TeamAction::Refresh,
        };
        self.run_team_command(action, cx);
    }

    fn prepare_team_request(&self, action: TeamAction) -> Result<PreparedTeamRequest, String> {
        match action {
            TeamAction::Start
            | TeamAction::Refresh
            | TeamAction::Stop
            | TeamAction::Flush
            | TeamAction::Disconnect(_)
            | TeamAction::Handoff(_)
            | TeamAction::Approve(_)
            | TeamAction::Deny(_) => Ok(PreparedTeamRequest::Runtime(action)),
            TeamAction::Connect => {
                let (device_record_id, transport) = self.team_workspace.connect_params()?;
                Ok(PreparedTeamRequest::Connect {
                    device_record_id,
                    transport,
                })
            }
            TeamAction::Claim => self
                .team_workspace
                .claim_params()
                .map(PreparedTeamRequest::Claim),
            TeamAction::Release { task_id, claim_id } => {
                Ok(PreparedTeamRequest::Release(TeamScopeReleaseParams {
                    task_id,
                    claim_id,
                    paths: None,
                    symbols: None,
                }))
            }
            TeamAction::Renew { task_id, claim_id } => self
                .team_workspace
                .renew_params(&task_id, &claim_id)
                .map(PreparedTeamRequest::Renew),
            TeamAction::Note => self
                .team_workspace
                .note_params()
                .map(PreparedTeamRequest::Note),
            TeamAction::Contract => self
                .team_workspace
                .contract_params()
                .map(PreparedTeamRequest::Contract),
            TeamAction::Query => self
                .team_workspace
                .query_params(None)
                .map(PreparedTeamRequest::Query),
            TeamAction::QueryPeer(device_record_id) => self
                .team_workspace
                .query_params(Some(&device_record_id))
                .map(PreparedTeamRequest::Query),
            TeamAction::OfferTask => self
                .team_workspace
                .task_offer_params()
                .map(PreparedTeamRequest::OfferTask),
            TeamAction::ClaimTask { task_id } => self
                .team_workspace
                .claim_task_params(&task_id)
                .map(PreparedTeamRequest::ClaimTask),
            TeamAction::VaultPush { device_record_id } => self
                .team_workspace
                .vault_params(&device_record_id)
                .map(PreparedTeamRequest::VaultPush),
            TeamAction::VaultPull { device_record_id } => self
                .team_workspace
                .vault_params(&device_record_id)
                .map(PreparedTeamRequest::VaultPull),
            TeamAction::VaultActivate(provider) => Ok(PreparedTeamRequest::VaultActivate(provider)),
            TeamAction::CheckConflicts => Ok(PreparedTeamRequest::Conflicts),
            TeamAction::TogglePin | TeamAction::ToggleBlackboard | TeamAction::Open => {
                Err("This Teams action is handled locally.".into())
            }
        }
    }

    pub fn run_team_command(&mut self, action: TeamAction, cx: &mut Context<Self>) {
        if matches!(action, TeamAction::Open) {
            self.open_teams(cx);
            return;
        }
        if self.team_workspace.busy {
            return;
        }
        match &action {
            TeamAction::TogglePin => {
                self.team_workspace.toggle_pin();
                cx.notify();
                return;
            }
            TeamAction::ToggleBlackboard => {
                self.team_workspace.toggle_blackboard();
                cx.notify();
                return;
            }
            TeamAction::QueryPeer(device_record_id) => {
                self.team_workspace.select_peer(device_record_id.clone());
            }
            _ => {}
        }
        let request = match self.prepare_team_request(action) {
            Ok(request) => request,
            Err(error) => {
                self.team_workspace.error = Some(error);
                cx.notify();
                return;
            }
        };
        let session_id = self.team_workspace.project_session_id.clone();
        let team_id = self.team_workspace.team_id.clone();
        if session_id.trim().is_empty()
            || session_id.contains('\0')
            || (matches!(request, PreparedTeamRequest::Runtime(TeamAction::Start))
                && (team_id.trim().is_empty() || team_id.contains('\0')))
        {
            self.team_workspace.error = Some("Enter both a team ID and project session ID.".into());
            cx.notify();
            return;
        }
        self.persist_team_selection();
        self.team_workspace.busy = true;
        self.team_workspace.error = None;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let selected_session_id = session_id.clone();
        let selected_team_id = team_id.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    match request {
                        PreparedTeamRequest::Runtime(action) => match action {
                            TeamAction::Start => {
                                bridge.team_start(&team_id, &session_id).await?;
                                let status = bridge.team_status(&session_id).await?;
                                team_loaded(&bridge, &session_id, status).await
                            }
                            TeamAction::Refresh => {
                                let status = bridge.team_status(&session_id).await?;
                                team_loaded(&bridge, &session_id, status).await
                            }
                            TeamAction::Stop => {
                                bridge.team_stop(&session_id).await?;
                                Ok(TeamCommandResult::Stopped)
                            }
                            TeamAction::Flush => {
                                bridge.team_flush(&session_id).await?;
                                let status = bridge.team_status(&session_id).await?;
                                team_loaded(&bridge, &session_id, status).await
                            }
                            TeamAction::Disconnect(device_record_id) => {
                                bridge
                                    .team_disconnect(&session_id, &device_record_id)
                                    .await?;
                                Ok(TeamCommandResult::Mutated)
                            }
                            TeamAction::Handoff(target_device_id) => {
                                let status = bridge
                                    .team_handoff(hex_protocol::models::TeamHandoffParams {
                                        project_session_id: session_id.clone(),
                                        target_device_id,
                                    })
                                    .await?;
                                team_loaded(&bridge, &session_id, status).await
                            }
                            TeamAction::Approve(ref request_id)
                            | TeamAction::Deny(ref request_id) => {
                                let decision = if matches!(action, TeamAction::Approve(_)) {
                                    "APPROVE"
                                } else {
                                    "DENY"
                                };
                                bridge
                                    .team_approval_respond(
                                        hex_protocol::models::TeamApprovalRespondParams {
                                            project_session_id: session_id.clone(),
                                            request_id: request_id.clone(),
                                            decision: decision.into(),
                                        },
                                    )
                                    .await?;
                                Ok(TeamCommandResult::Mutated)
                            }
                            _ => unreachable!("fast-lane actions are prepared separately"),
                        },
                        PreparedTeamRequest::Claim(params) => {
                            bridge.team_scope_claim(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Release(params) => {
                            bridge.team_scope_release(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Renew(params) => {
                            bridge.team_scope_renew(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Note(params) => {
                            bridge.team_blackboard_note(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Contract(params) => {
                            bridge.team_contract_change(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Query(params) => bridge
                            .team_peer_query(&session_id, params)
                            .await
                            .map(TeamCommandResult::Query),
                        PreparedTeamRequest::OfferTask(params) => {
                            bridge.team_task_offer(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::ClaimTask(params) => bridge
                            .team_task_claim(&session_id, params)
                            .await
                            .map(TeamCommandResult::Claim),
                        PreparedTeamRequest::VaultPush(params) => bridge
                            .vault_push(params)
                            .await
                            .map(TeamCommandResult::Transfer),
                        PreparedTeamRequest::VaultPull(params) => bridge
                            .vault_pull(params)
                            .await
                            .map(TeamCommandResult::Transfer),
                        PreparedTeamRequest::VaultActivate(provider) => {
                            bridge.vault_activate(&provider).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Conflicts => bridge
                            .team_conflict_report(&session_id)
                            .await
                            .map(TeamCommandResult::Conflicts),
                        PreparedTeamRequest::Connect {
                            device_record_id,
                            transport,
                        } => {
                            bridge
                                .team_connect(&session_id, &device_record_id, &transport)
                                .await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                view.team_workspace.busy = false;
                if !view
                    .team_workspace
                    .matches_selection(&selected_team_id, &selected_session_id)
                {
                    return;
                }
                match result {
                    Ok(Ok(TeamCommandResult::Status(status))) => {
                        view.team_workspace.apply_status(status)
                    }
                    Ok(Ok(TeamCommandResult::Loaded {
                        status,
                        tasks,
                        vault,
                    })) => {
                        view.team_workspace.apply_status(status);
                        view.team_workspace.set_task_queue(tasks);
                        view.team_workspace.set_vault_status(vault);
                    }
                    Ok(Ok(TeamCommandResult::Stopped)) => view.team_workspace.mark_stopped(),
                    Ok(Ok(TeamCommandResult::Mutated)) => view.run_team_action("refresh", cx),
                    Ok(Ok(TeamCommandResult::Query(result))) => {
                        view.team_workspace.set_query_result(result);
                        view.run_team_action("refresh", cx);
                    }
                    Ok(Ok(TeamCommandResult::Claim(result))) => {
                        view.team_workspace.set_claim_result(result);
                        view.run_team_action("refresh", cx);
                    }
                    Ok(Ok(TeamCommandResult::Transfer(result))) => {
                        view.team_workspace.set_transfer_result(result);
                        view.run_team_action("refresh", cx);
                    }
                    Ok(Ok(TeamCommandResult::Conflicts(report))) => {
                        view.team_workspace.set_conflict_report(report);
                    }
                    Ok(Err(error)) => {
                        view.team_workspace.error = Some(error.to_string());
                    }
                    Err(error) => {
                        view.team_workspace.error = Some(error.to_string());
                    }
                }
                view.populate_agent_settings_rows();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Read-only access to the Teams workspace state (desktop shell + tests).
    pub fn team_workspace(&self) -> &TeamWorkspace {
        &self.team_workspace
    }

    /// Focus one Teams setup field and type text into it.
    pub fn team_edit(&mut self, field: SetupField, text: &str) {
        self.team_workspace.focus_field(field);
        self.team_workspace.insert_text(text);
    }

    pub fn select_team_session(
        &mut self,
        team_id: impl Into<String>,
        project_session_id: impl Into<String>,
    ) {
        self.team_workspace.team_id = team_id.into();
        self.team_workspace.project_session_id = project_session_id.into();
    }

    pub fn open_teams(&mut self, cx: &mut Context<Self>) {
        if self.show_notebooks {
            self.close_notebooks(cx);
        }
        if self.show_extensions {
            self.show_extensions = false;
            self.shell.sidebar.extensions_active = false;
        }
        if self.show_tasks {
            self.show_tasks = false;
            self.shell.sidebar.tasks_active = false;
        }
        self.show_teams = true;
        self.show_home = false;
        self.shell.sidebar.team_active = true;
        if !self.team_workspace.project_session_id.is_empty() {
            self.run_team_action("refresh", cx);
        }
        cx.notify();
    }

    pub fn close_teams(&mut self, cx: &mut Context<Self>) {
        self.persist_team_selection();
        self.show_teams = false;
        self.shell.sidebar.team_active = false;
        cx.notify();
    }

    pub fn open_extensions(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::Approval(_)) {
            self.open_extensions_modal(cx);
            return;
        }
        if self.show_notebooks {
            self.persist_active_notebook();
            self.show_notebooks = false;
            self.shell.sidebar.notebooks_active = false;
        }
        if self.show_teams {
            self.persist_team_selection();
            self.show_teams = false;
            self.shell.sidebar.team_active = false;
        }
        if self.show_tasks {
            self.show_tasks = false;
            self.shell.sidebar.tasks_active = false;
        }
        self.shell.dismiss_modal();
        self.clear_modal_history();
        self.show_home = false;
        self.show_extensions = true;
        self.shell.sidebar.extensions_active = true;
        self.extensions_generation = self.extensions_generation.wrapping_add(1);
        self.extensions_request = self.extensions_request.wrapping_add(1);
        if !self.bridge.is_connected() {
            self.extensions_page
                .set_error("Runtime offline — connect HEX to manage extensions.");
        } else {
            self.extensions_page.clear_feedback();
            let needs_discovery = !self.extensions_page.discovery_loaded;
            self.refresh_extensions(cx);
            if needs_discovery {
                self.search_extensions(false, cx);
            }
        }
        cx.notify();
    }

    pub fn close_extensions(&mut self, cx: &mut Context<Self>) {
        self.extensions_generation = self.extensions_generation.wrapping_add(1);
        self.extensions_request = self.extensions_request.wrapping_add(1);
        self.show_extensions = false;
        self.shell.sidebar.extensions_active = false;
        self.show_home = self.shell.active_session_id.is_none();
        cx.notify();
    }

    #[doc(hidden)]
    pub fn show_extensions_for_test(&self) -> bool {
        self.show_extensions
    }

    pub fn open_tasks(&mut self, cx: &mut Context<Self>) {
        if self.show_notebooks {
            self.persist_active_notebook();
            self.show_notebooks = false;
            self.shell.sidebar.notebooks_active = false;
        }
        if self.show_teams {
            self.persist_team_selection();
            self.show_teams = false;
            self.shell.sidebar.team_active = false;
        }
        if self.show_extensions {
            self.close_extensions(cx);
        }
        self.shell.dismiss_modal();
        self.clear_modal_history();
        self.show_home = false;
        self.show_tasks = true;
        self.shell.sidebar.tasks_active = true;
        self.cloud_tasks_generation = self.cloud_tasks_generation.wrapping_add(1);
        let account = self.cloud_account_key();
        let account_changed = self.cloud_tasks.set_account(account);
        if account_changed {
            self.cloud_tasks_generation = self.cloud_tasks_generation.wrapping_add(1);
        }
        if !self.cloud_tasks.signed_in {
            self.cloud_tasks.clear_feedback();
        } else if !self.bridge.is_connected() {
            self.cloud_tasks
                .fail("Runtime offline — connect HEX to inspect cloud tasks.".to_string());
        } else {
            self.cloud_tasks.clear_feedback();
            self.refresh_cloud_tasks(cx);
        }
        cx.notify();
    }

    pub fn close_tasks(&mut self, cx: &mut Context<Self>) {
        self.cloud_tasks_generation = self.cloud_tasks_generation.wrapping_add(1);
        self.show_tasks = false;
        self.shell.sidebar.tasks_active = false;
        self.show_home = self.shell.active_session_id.is_none();
        cx.notify();
    }

    #[doc(hidden)]
    pub fn show_tasks_for_test(&self) -> bool {
        self.show_tasks
    }

    #[doc(hidden)]
    pub fn cloud_tasks_for_test(&self) -> &CloudTasksView {
        &self.cloud_tasks
    }

    #[doc(hidden)]
    pub fn cloud_tasks_for_test_mut(&mut self) -> &mut CloudTasksView {
        &mut self.cloud_tasks
    }

    #[doc(hidden)]
    pub fn set_tasks_signed_in_for_test(&mut self, signed_in: bool) {
        self.cloud_tasks.set_signed_in(signed_in);
    }

    #[doc(hidden)]
    pub fn refresh_tasks_for_test(&mut self, cx: &mut Context<Self>) {
        self.refresh_cloud_tasks(cx);
    }

    #[doc(hidden)]
    pub fn type_into_tasks_for_test(&mut self, text: &str) {
        self.cloud_tasks.insert_text(text);
    }

    fn refresh_cloud_tasks(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.cloud_tasks
                .fail("Runtime offline — connect HEX to inspect cloud tasks.".to_string());
            cx.notify();
            return;
        }
        let generation = self.cloud_tasks_generation.wrapping_add(1);
        self.cloud_tasks_generation = generation;
        let expected_account = self.cloud_tasks.account_key.clone();
        self.cloud_tasks.begin_load();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.cloud_tasks_list().await })
                .await;
            this.update(cx, |view, cx| {
                if view.cloud_tasks_generation != generation
                    || !view.show_tasks
                    || view.cloud_tasks.account_key != expected_account
                {
                    return;
                }
                match result {
                    Ok(Ok(response)) => {
                        view.cloud_tasks.finish_load(response.tasks);
                        view.ensure_cloud_tasks_poll(cx);
                    }
                    Ok(Err(error)) => view.cloud_tasks.fail(error.to_string()),
                    Err(error) => view
                        .cloud_tasks
                        .fail(format!("Cloud task fetch aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn should_poll_cloud_tasks(&self) -> bool {
        self.show_tasks
            && self.bridge.is_connected()
            && self.cloud_tasks.signed_in
            && crate::ui::tasks::any_active(&self.cloud_tasks.tasks)
    }

    /// Polls the task queue every few seconds while any listed task can still
    /// change state, so statuses settle without a manual refresh.
    fn ensure_cloud_tasks_poll(&mut self, cx: &mut Context<Self>) {
        if self.cloud_tasks_poll_active || !self.should_poll_cloud_tasks() {
            return;
        }
        self.cloud_tasks_poll_active = true;
        cx.spawn(async move |this, cx| loop {
            let keep = this
                .update(cx, |view, cx| {
                    if !view.should_poll_cloud_tasks() {
                        view.cloud_tasks_poll_active = false;
                        return false;
                    }
                    view.poll_cloud_tasks(cx);
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(5)).await;
        })
        .detach();
    }

    /// One quiet queue refresh: no busy spinner, no offline error banner.
    fn poll_cloud_tasks(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let generation = self.cloud_tasks_generation;
        let expected_account = self.cloud_tasks.account_key.clone();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.cloud_tasks_list().await })
                .await;
            this.update(cx, |view, cx| {
                if view.cloud_tasks_generation != generation
                    || !view.show_tasks
                    || view.cloud_tasks.account_key != expected_account
                {
                    return;
                }
                if let Ok(Ok(response)) = result {
                    view.cloud_tasks.finish_quiet_load(response.tasks);
                }
                view.ensure_cloud_tasks_poll(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn submit_cloud_task(&mut self, cx: &mut Context<Self>) {
        if !self.show_tasks || self.shell.active_modal.is_open() {
            return;
        }
        // Enter with no draft open is a no-op, not an error banner.
        if self.cloud_tasks.draft.is_none() {
            return;
        }
        let params = match self.cloud_tasks.draft_params() {
            Ok(params) => params,
            Err(message) => {
                self.cloud_tasks.error = Some(message);
                cx.notify();
                return;
            }
        };
        if !self.bridge.is_connected() {
            self.cloud_tasks
                .fail("Runtime offline — connect HEX to queue cloud tasks.".to_string());
            cx.notify();
            return;
        }
        if !self.cloud_tasks.begin_submit() {
            return;
        }
        let generation = self.cloud_tasks_generation;
        let expected_account = self.cloud_tasks.account_key.clone();
        let submitted_draft_id = self.cloud_tasks.draft_id;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.cloud_task_submit(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.cloud_tasks.account_key != expected_account {
                    return;
                }
                let same_view_session =
                    view.cloud_tasks_generation == generation && view.show_tasks;
                match result {
                    Ok(Ok(response)) => {
                        view.cloud_tasks.finish_submit_for_draft(
                            submitted_draft_id,
                            response.task,
                            same_view_session,
                        );
                        if view.show_tasks {
                            view.ensure_cloud_tasks_poll(cx);
                        }
                    }
                    Ok(Err(error)) if same_view_session => {
                        view.cloud_tasks.fail(error.to_string());
                    }
                    Err(error) if same_view_session => view
                        .cloud_tasks
                        .fail(format!("Cloud task submit aborted: {error}")),
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn cancel_cloud_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        if !self.show_tasks || self.shell.active_modal.is_open() || self.cloud_tasks.busy {
            return;
        }
        if !self.bridge.is_connected() {
            self.cloud_tasks
                .fail("Runtime offline — connect HEX to cancel cloud tasks.".to_string());
            cx.notify();
            return;
        }
        self.cloud_tasks.confirm_cancel = None;
        self.cloud_tasks.begin_cancel(&task_id);
        let generation = self.cloud_tasks_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.cloud_task_cancel(&task_id).await })
                .await;
            this.update(cx, |view, cx| {
                if view.cloud_tasks_generation != generation || !view.show_tasks {
                    return;
                }
                match result {
                    Ok(Ok(response)) => {
                        view.cloud_tasks.finish_cancel(response.task);
                        view.ensure_cloud_tasks_poll(cx);
                    }
                    Ok(Err(error)) => view.cloud_tasks.fail(error.to_string()),
                    Err(error) => view
                        .cloud_tasks
                        .fail(format!("Cloud task cancel aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn execute_task_action(&mut self, action: TaskAction, cx: &mut Context<Self>) {
        match action {
            TaskAction::Refresh => self.refresh_cloud_tasks(cx),
            TaskAction::OpenAccount => self.open_account_modal(cx),
            TaskAction::BeginSubmit => {
                self.cloud_tasks.open_draft();
                cx.notify();
            }
            TaskAction::CancelDraft => {
                self.cloud_tasks.close_draft();
                cx.notify();
            }
            TaskAction::Submit => self.submit_cloud_task(cx),
            TaskAction::SetPriority(priority) => {
                self.cloud_tasks.set_priority(&priority);
                cx.notify();
            }
            TaskAction::SetWall(seconds) => {
                self.cloud_tasks.set_wall(seconds);
                cx.notify();
            }
            TaskAction::SetTokens(tokens) => {
                self.cloud_tasks.set_tokens(tokens);
                cx.notify();
            }
            TaskAction::ToggleNetwork => {
                self.cloud_tasks.toggle_network();
                cx.notify();
            }
            TaskAction::CancelTask(task_id) => {
                self.cloud_tasks.request_cancel(task_id);
                cx.notify();
            }
            TaskAction::ConfirmCancel => {
                if let Some(task_id) = self.cloud_tasks.confirm_cancel.clone() {
                    self.cancel_cloud_task(task_id, cx);
                }
            }
            TaskAction::DismissCancel => {
                self.cloud_tasks.dismiss_confirm();
                cx.notify();
            }
        }
    }

    #[doc(hidden)]
    pub fn extensions_marketplace_len_for_test(&self) -> usize {
        self.extensions_page.marketplace.len()
    }

    fn current_nav_target(&self) -> NavTarget {
        if self.show_tasks {
            NavTarget::Tasks
        } else if self.show_extensions {
            NavTarget::Extensions
        } else if self.show_teams {
            NavTarget::Teams
        } else if self.show_notebooks {
            NavTarget::Notebooks
        } else if self.show_home {
            NavTarget::Home
        } else if let Some(sid) = &self.shell.active_session_id {
            NavTarget::Session(sid.clone())
        } else {
            NavTarget::Home
        }
    }

    fn sync_nav_history(&mut self) {
        let current = self.current_nav_target();
        if self.navigating_history {
            if self.nav_history.get(self.nav_index) == Some(&current) {
                self.navigating_history = false;
            }
            return;
        }
        if self.nav_history.get(self.nav_index) == Some(&current) {
            return;
        }
        self.nav_history.truncate(self.nav_index + 1);
        self.nav_history.push(current);
        if self.nav_history.len() > 64 {
            self.nav_history.remove(0);
        }
        self.nav_index = self.nav_history.len().saturating_sub(1);
    }

    fn can_go_back(&self) -> bool {
        self.nav_index > 0
    }

    fn can_go_forward(&self) -> bool {
        self.nav_index + 1 < self.nav_history.len()
    }

    fn navigate_to_history_index(&mut self, target_index: usize, cx: &mut Context<Self>) {
        let Some(target) = self.nav_history.get(target_index).cloned() else {
            return;
        };
        self.nav_index = target_index;
        self.navigating_history = true;
        match target {
            NavTarget::Home => {
                self.show_teams = false;
                self.shell.sidebar.team_active = false;
                self.show_notebooks = false;
                self.shell.sidebar.notebooks_active = false;
                self.show_extensions = false;
                self.shell.sidebar.extensions_active = false;
                self.show_tasks = false;
                self.shell.sidebar.tasks_active = false;
                self.request_new_chat(cx);
                self.navigating_history = false;
            }
            NavTarget::Notebooks => {
                self.open_notebooks(cx);
                self.navigating_history = false;
            }
            NavTarget::Teams => {
                self.open_teams(cx);
                self.navigating_history = false;
            }
            NavTarget::Extensions => {
                self.open_extensions(cx);
                self.navigating_history = false;
            }
            NavTarget::Tasks => {
                self.open_tasks(cx);
                self.navigating_history = false;
            }
            NavTarget::Session(id) => {
                self.show_teams = false;
                self.shell.sidebar.team_active = false;
                self.show_notebooks = false;
                self.shell.sidebar.notebooks_active = false;
                self.show_extensions = false;
                self.shell.sidebar.extensions_active = false;
                self.show_tasks = false;
                self.shell.sidebar.tasks_active = false;
                self.switch_session(id, cx);
                if matches!(self.current_nav_target(), NavTarget::Session(_))
                    && self.nav_history.get(self.nav_index) == Some(&self.current_nav_target())
                {
                    self.navigating_history = false;
                }
            }
        }
    }

    fn navigate_back(&mut self, cx: &mut Context<Self>) {
        if self.can_go_back() {
            self.navigate_to_history_index(self.nav_index - 1, cx);
        }
    }

    fn navigate_forward(&mut self, cx: &mut Context<Self>) {
        if self.can_go_forward() {
            self.navigate_to_history_index(self.nav_index + 1, cx);
        }
    }

    fn refresh_model_config(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.get_config().await }).await;
            this.update(cx, |view, cx| {
                if let Ok(Ok(cfg)) = res {
                    if let Some(model) = &cfg.config.model {
                        view.apply_runtime_model_settings(model);
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply_runtime_model_settings(&mut self, model: &hex_protocol::models::ModelSettings) {
        let effort = model
            .reasoning_effort
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        self.reasoning_effort = effort.clone();
        if self.harness.is_hex_active() {
            self.shell.composer.model_pill.set_reasoning_effort(effort);
        }
        self.custom_base_url = model
            .cloud_base_url
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_string();
    }

    fn cloud_account_key(&self) -> Option<String> {
        let status = self.cloud_status.as_ref()?;
        if !status.logged_in {
            return None;
        }
        Some(
            status
                .email
                .as_deref()
                .map(str::trim)
                .filter(|email| !email.is_empty())
                .unwrap_or("__signed_in__")
                .to_string(),
        )
    }

    /// Fetch the local cloud account/device status for the footer + device chip.
    /// Mirrors the current cloud sign-in state into the Tasks page so an
    /// in-app sign-out (or sign-in) can't leave it showing the stale state.
    fn sync_tasks_signed_in(&mut self, cx: &mut Context<Self>) {
        let account = self.cloud_account_key();
        let account_changed = self.cloud_tasks.set_account(account);
        if account_changed {
            self.cloud_tasks_generation = self.cloud_tasks_generation.wrapping_add(1);
        }
        if !self.cloud_tasks.signed_in {
            self.cloud_tasks.clear_feedback();
        } else if self.show_tasks
            && self.bridge.is_connected()
            && !self.cloud_tasks.loaded
            && !self.cloud_tasks.busy
        {
            self.refresh_cloud_tasks(cx);
        }
    }

    fn refresh_cloud_status(&mut self, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.cloud_auth_status().await })
                .await;
            this.update(cx, |view, cx| {
                if let Ok(Ok(status)) = res {
                    view.cloud_status = Some(status.clone());
                    view.sync_tasks_signed_in(cx);
                    if status.logged_in {
                        view.shell.sidebar.set_account_status(
                            status.email.clone().unwrap_or_else(|| "Account".into()),
                            "Cloud connected",
                        );
                        view.refresh_cloud_update(cx);
                        view.maybe_record_cold_start(cx);
                    } else {
                        view.shell
                            .sidebar
                            .set_account_status("Account", "Local mode");
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Signed-in update check: the banner only appears for verified plans;
    /// signed-out or backend-down errors simply clear it.
    fn refresh_cloud_update(&mut self, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let channel = self.preferences.update_channel.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::CloudUpdateCheckParams {
                installed_versions: std::collections::BTreeMap::from([(
                    "hex-desktop".to_string(),
                    env!("CARGO_PKG_VERSION").to_string(),
                )]),
                channel: Some(channel),
                platform: Some(platform_tag()),
            };
            let res = rt
                .spawn(async move { bridge.cloud_update_check_with(params).await })
                .await;
            this.update(cx, |view, cx| {
                view.cloud_update = match res {
                    Ok(Ok(plan)) => Some(plan),
                    _ => None,
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fire-and-forget telemetry gated on the opt-in preference. Metrics never
    /// carry prompts, responses, code, or paths.
    fn record_telemetry(
        &self,
        event: hex_protocol::models::CloudTelemetryEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.preferences.telemetry_opt_in {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |_this, _cx| {
            let _ = rt
                .spawn(async move { bridge.cloud_telemetry_record(event).await })
                .await;
        })
        .detach();
    }

    fn telemetry_event(
        kind: &str,
        metrics: std::collections::BTreeMap<String, serde_json::Value>,
    ) -> hex_protocol::models::CloudTelemetryEvent {
        hex_protocol::models::CloudTelemetryEvent {
            kind: kind.to_string(),
            metrics,
            component: Some("hex-desktop".to_string()),
            version: Some(env!("CARGO_PKG_VERSION").to_string()),
            os: Some(platform_tag()),
            enabled: Some(true),
        }
    }

    /// Reports a single cold-start duration per process once signed in with
    /// telemetry enabled.
    fn maybe_record_cold_start(&mut self, cx: &mut Context<Self>) {
        if !self.preferences.telemetry_opt_in || self.telemetry_cold_start_sent {
            return;
        }
        self.telemetry_cold_start_sent = true;
        let duration_ms = self.started_at.elapsed().as_millis() as u64;
        let event = Self::telemetry_event(
            "cold_start",
            std::collections::BTreeMap::from([(
                "duration_ms".to_string(),
                serde_json::json!(duration_ms),
            )]),
        );
        self.record_telemetry(event, cx);
    }

    /// Pending approval modals (active + queued), mirroring the render badge.
    fn pending_approval_count(&self) -> usize {
        matches!(self.shell.active_modal, ActiveModal::Approval(_)) as usize
            + self
                .shell
                .modal_queue
                .iter()
                .filter(|m| matches!(m, ActiveModal::Approval(_)))
                .count()
    }

    /// Tracks window activation; clearing unread completions when the user
    /// returns keeps the Dock badge and header counts consistent.
    fn update_window_activation(&mut self, active: bool) {
        self.window_is_active = active;
        if active {
            self.unread_completions = 0;
        }
        self.sync_dock_badge();
    }

    /// Mirrors pending approvals plus unseen finished turns onto the Dock tile.
    /// Honors the approval-badge preference, matching the bell badge.
    fn sync_dock_badge(&mut self) {
        let approvals = if self.preferences.approval_badges {
            self.pending_approval_count()
        } else {
            0
        };
        let total = self.unread_completions + approvals;
        if total == self.dock_badge_count {
            return;
        }
        if total == 0 {
            platform::set_dock_badge(None);
        } else {
            platform::set_dock_badge(Some(&total.min(99).to_string()));
        }
        self.dock_badge_count = total;
    }

    /// Background-completion signal: badge, Dock bounce, and a local
    /// notification when the window is not frontmost.
    fn notify_turn_finished(&mut self, session_id: &str) {
        if self.window_is_active {
            return;
        }
        self.unread_completions += 1;
        self.sync_dock_badge();
        platform::request_attention();
        let title = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .map(|session| session.title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| "HEX Desktop".to_string());
        platform::post_notification("hex-turn-finished", "Turn finished", &title);
    }

    fn notify_approval_needed(
        &mut self,
        tool_name: &str,
        command: &str,
        description: Option<&str>,
    ) {
        if self.window_is_active {
            return;
        }
        self.sync_dock_badge();
        platform::request_attention();
        let detail = if command.trim().is_empty() {
            description.unwrap_or_default()
        } else {
            command
        };
        platform::post_notification(
            "hex-approval-needed",
            &format!("Approval needed: {tool_name}"),
            &detail.chars().take(180).collect::<String>(),
        );
    }

    /// Aggregate notification count driving the header bell badge.
    #[cfg(test)]
    fn notification_count(&self) -> usize {
        let approvals = if self.preferences.approval_badges {
            self.pending_approval_count()
        } else {
            0
        };
        let updates = if self.preferences.update_badges && self.update_notification_line().is_some()
        {
            1
        } else {
            0
        };
        approvals + updates
    }

    fn update_notification_line(&self) -> Option<(String, bool)> {
        let plan = self.cloud_update.as_ref()?;
        if plan.apply_allowed == Some(false) {
            return Some((
                "Incompatible update set — HEX components are out of sync".to_string(),
                true,
            ));
        }
        let updates = plan.updates.as_ref()?;
        if updates.is_empty() {
            return None;
        }
        let mandatory = plan.mandatory_upgrade_required == Some(true)
            || updates.iter().any(|u| u.mandatory == Some(true));
        let names: Vec<String> = updates
            .iter()
            .map(|u| {
                format!(
                    "{} {} → {}",
                    u.component,
                    u.installed_version.as_deref().unwrap_or("?"),
                    u.target_version.as_deref().unwrap_or("?")
                )
            })
            .collect();
        Some((names.join(", "), mandatory))
    }

    /// One-line banner summary for the verified update plan, if any:
    /// `(text, mandatory)`.
    fn update_banner_line(&self) -> Option<(String, bool)> {
        let (line, mandatory) = self.update_notification_line()?;
        (mandatory || self.preferences.update_banners).then_some((line, mandatory))
    }

    fn open_branch_picker(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.open_project_picker(cx);
            return;
        }
        let current = self.shell.sidebar.git_branch.clone();
        self.shell
            .open_branch_picker(BranchPickerModal::loading(current));
        cx.notify();

        let rt = self.rt.clone();
        let ws = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn_blocking(move || {
                    let current = std::process::Command::new("git")
                        .args(["rev-parse", "--abbrev-ref", "HEAD"])
                        .current_dir(&ws)
                        .output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_default();
                    let list_out = std::process::Command::new("git")
                        .args(["branch", "--format=%(refname:short)"])
                        .current_dir(&ws)
                        .output();
                    match list_out {
                        Ok(o) if o.status.success() => {
                            let mut branches: Vec<String> = String::from_utf8_lossy(&o.stdout)
                                .lines()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .collect();
                            if !current.is_empty() {
                                branches.sort_by(|a, b| {
                                    (b == &current).cmp(&(a == &current)).then_with(|| a.cmp(b))
                                });
                            }
                            Ok((branches, current))
                        }
                        Ok(o) => Err(String::from_utf8_lossy(&o.stderr).trim().to_string()),
                        Err(err) => Err(err.to_string()),
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::BranchPicker(modal) = &mut view.shell.active_modal {
                    match result {
                        Ok(Ok((branches, current))) => {
                            modal.set_branches(branches, current);
                        }
                        Ok(Err(err)) => {
                            modal.loading = false;
                            modal.error = Some(if err.is_empty() {
                                "Failed to list git branches.".to_string()
                            } else {
                                err
                            });
                        }
                        Err(err) => {
                            modal.loading = false;
                            modal.error = Some(err.to_string());
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn execute_branch_action(&mut self, action: BranchAction, cx: &mut Context<Self>) {
        match action {
            BranchAction::ToggleCreateMode => {
                if let ActiveModal::BranchPicker(modal) = &mut self.shell.active_modal {
                    if modal.create_mode {
                        modal.exit_create_mode();
                    } else {
                        modal.enter_create_mode();
                    }
                    cx.notify();
                }
            }
            BranchAction::Checkout(ref branch) | BranchAction::Create(ref branch) => {
                let create = matches!(action, BranchAction::Create(_));
                let ws = self.workspace.clone();
                let ws_name = self.shell.sidebar.workspace_name.clone();
                let rt = self.rt.clone();
                let target_branch = branch.clone();
                if let ActiveModal::BranchPicker(modal) = &mut self.shell.active_modal {
                    modal.loading = true;
                    modal.error = None;
                }
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn_blocking(move || {
                            let mut cmd = std::process::Command::new("git");
                            cmd.arg("checkout");
                            if create {
                                cmd.arg("-b");
                            }
                            cmd.arg(&target_branch).current_dir(&ws);
                            match cmd.output() {
                                Ok(o) if o.status.success() => Ok(target_branch),
                                Ok(o) => {
                                    let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                                    Err(if err.is_empty() {
                                        "Git checkout failed.".to_string()
                                    } else {
                                        err
                                    })
                                }
                                Err(err) => Err(err.to_string()),
                            }
                        })
                        .await;
                    this.update(cx, |view, cx| match res {
                        Ok(Ok(checked_out)) => {
                            view.shell.sidebar.set_workspace(ws_name, checked_out);
                            if matches!(view.shell.active_modal, ActiveModal::BranchPicker(_)) {
                                view.shell.dismiss_modal();
                            }
                            cx.notify();
                        }
                        Ok(Err(err)) => {
                            if let ActiveModal::BranchPicker(modal) = &mut view.shell.active_modal {
                                modal.loading = false;
                                modal.error = Some(err);
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            if let ActiveModal::BranchPicker(modal) = &mut view.shell.active_modal {
                                modal.loading = false;
                                modal.error = Some(err.to_string());
                            }
                            cx.notify();
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Resolve the git branch on a blocking pool instead of the UI thread (B35).
    fn start_git_branch_lookup(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.git_diff_stats = None;
            return;
        }
        let rt = self.rt.clone();
        let ws = self.workspace.clone();
        let name = self.shell.sidebar.workspace_name.clone();
        cx.spawn(async move |this, cx| {
            let (branch, diff_stats) = rt
                .spawn_blocking(move || {
                    let branch = std::process::Command::new("git")
                        .args(["rev-parse", "--abbrev-ref", "HEAD"])
                        .current_dir(&ws)
                        .output()
                        .ok()
                        .filter(|o| o.status.success())
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_else(|| "no git".to_string());
                    let diff_stats = if branch != "no git" {
                        Some(compute_git_diff_stats(&ws))
                    } else {
                        None
                    };
                    (branch, diff_stats)
                })
                .await
                .unwrap_or_else(|_| ("no git".to_string(), None));
            this.update(cx, |view, cx| {
                view.shell.sidebar.set_workspace(name, branch);
                view.git_diff_stats = diff_stats;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Session fork / edit-and-resend
    // ------------------------------------------------------------------

    fn fork_title_for(&self, session_id: &str, fallback: &str) -> String {
        let base = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|session| session.id == session_id)
            .map(|session| session.title.clone())
            .filter(|title| !title.trim().is_empty() && !is_placeholder_session_title(title))
            .unwrap_or_else(|| fallback.to_string());
        format!("{base} (fork)").chars().take(64).collect()
    }

    fn session_fork_items(&mut self, session_id: &str) -> Vec<Rc<MessageItem>> {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.shell.feed.messages.clone()
        } else {
            self.sessions
                .get(session_id)
                .map(|state| state.feed.messages.clone())
                .unwrap_or_default()
        }
    }

    /// Forks the whole conversation into a fresh runtime session.
    fn fork_session(&mut self, session_id: String, cx: &mut Context<Self>) {
        if self.running_turns.contains(&session_id) {
            self.shell
                .feed
                .add_system_notice("Wait for the running turn to finish before forking the chat.");
            cx.notify();
            return;
        }
        let items = self.session_fork_items(&session_id);
        let turns = collect_fork_turns(items.iter());
        if turns.is_empty() {
            self.shell
                .feed
                .add_system_notice("Nothing to fork yet — send a prompt first.");
            cx.notify();
            return;
        }
        let title = self.fork_title_for(&session_id, "New Chat");
        self.create_fork(items, turns, None, title, cx);
    }

    /// Arms edit-and-resend: loads the prompt back into the composer; the next
    /// submit forks the chat from just before that message.
    fn begin_edit_resend(&mut self, message_id: &str, cx: &mut Context<Self>) {
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        if self.running_turns.contains(&session_id) {
            self.shell
                .feed
                .add_system_notice("Wait for the current turn to finish before editing a prompt.");
            cx.notify();
            return;
        }
        let Some(index) = self.shell.feed.messages.iter().position(
            |item| matches!(item.as_ref(), MessageItem::User(card) if card.id == message_id),
        ) else {
            return;
        };
        let (content, attachments) = match self.shell.feed.messages[index].as_ref() {
            MessageItem::User(card) => (card.content.clone(), card.attachments.clone()),
            _ => return,
        };
        let items: Vec<Rc<MessageItem>> = self.shell.feed.messages[..index].to_vec();
        let turns = collect_fork_turns(items.iter());
        let title = self.fork_title_for(&session_id, "New Chat");
        self.pending_edit_resend = Some(PendingEditResend {
            session_id,
            items,
            turns,
            title,
        });
        if !self.content.trim().is_empty() {
            // The edited prompt replaces whatever is in the composer; flush
            // the previous draft first so the user knows it is overwritten.
            self.sync_draft(true, cx);
            self.shell
                .feed
                .add_system_notice("The edited prompt replaces your unsent composer draft.");
        }
        self.attachments = attachments;
        self.set_editor_content(content, cx);
        self.shell.feed.add_system_notice(
            "Editing an earlier prompt — sending forks this chat from here. Press Esc to cancel.",
        );
        cx.notify();
    }

    fn create_fork(
        &mut self,
        items: Vec<Rc<MessageItem>>,
        turns: Vec<ForkTurn>,
        prompt: Option<(String, Vec<String>)>,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.creating_session {
            return;
        }
        let source_session_id = self.shell.active_session_id.clone();
        let source_adapter = source_session_id
            .as_deref()
            .map(|id| self.harness.adapter_for_session(id))
            .unwrap_or_else(|| self.harness.active_adapter());
        if source_adapter.kind() != hex_harness::HarnessKind::Hex {
            let Some(source_id) = source_session_id else {
                return;
            };
            if !source_adapter.capabilities().session_fork {
                self.shell.feed.add_system_notice(format!(
                    "{} does not support conversation forking.",
                    source_adapter.instance().name
                ));
                cx.notify();
                return;
            }
            let native_id = self
                .harness
                .resume_target(&source_id)
                .map(|entry| entry.native_session_id)
                .unwrap_or_else(|| source_id.clone());
            let instance_id = source_adapter.instance().id.clone();
            let instance_name = source_adapter.instance().name.clone();
            let can_resume = source_adapter.capabilities().session_resume;
            let seed = session_fork::build_seed(&turns, session_fork::SEED_BODY_LIMIT);
            self.creating_session = true;
            let generation = self.begin_session_navigation();
            let rt = self.rt.clone();
            let workspace = self.workspace.clone();
            let cwd = workspace.to_string_lossy().to_string();
            let prompt_for_restore = prompt.clone();
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move {
                        if !source_adapter.is_connected() {
                            source_adapter.connect(&workspace).await?;
                        }
                        let target = hex_harness::SessionRef::new(instance_id.clone(), native_id);
                        source_adapter
                            .fork_session(&target)
                            .await
                            .map(|forked| (instance_id, forked))
                    })
                    .await;
                this.update(cx, |view, cx| {
                    view.creating_session = false;
                    if view.session_load_generation != generation {
                        return;
                    }
                    match res {
                        Ok(Ok((instance_id, forked))) => {
                            let forked_id = forked.native_session_id.clone();
                            view.harness.record_session_on(
                                &instance_id,
                                &forked_id,
                                &forked_id,
                                can_resume,
                            );
                            let resp = SessionNewResponse {
                                session_id: forked_id,
                                cwd,
                                model: String::new(),
                                mode: None,
                                provider: Some(instance_name),
                                tools_count: None,
                                skills_count: None,
                                cow_backend: None,
                                splash_text: None,
                            };
                            view.adopt_forked_session(resp, items, seed, prompt, title, cx);
                        }
                        Ok(Err(err)) => {
                            view.shell.feed.add_system_notice(format!(
                                "Could not fork the chat: {}",
                                err.detail()
                            ));
                            if let Some((text, attachments)) = prompt_for_restore {
                                view.attachments = attachments;
                                view.set_editor_content(text, cx);
                                view.sync_draft(false, cx);
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            view.shell
                                .feed
                                .add_system_notice(format!("Fork task aborted: {err}"));
                            if let Some((text, attachments)) = prompt_for_restore {
                                view.attachments = attachments;
                                view.set_editor_content(text, cx);
                                view.sync_draft(false, cx);
                            }
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        if !self.bridge.is_connected() {
            self.shell
                .feed
                .add_system_notice("Not connected to the HEX runtime — cannot fork the chat.");
            cx.notify();
            return;
        }
        let seed = session_fork::build_seed(&turns, session_fork::SEED_BODY_LIMIT);
        self.creating_session = true;
        let generation = self.begin_session_navigation();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let cwd = self.workspace.to_string_lossy().to_string();
        let model = self.model_id.clone();
        let prompt_for_restore = prompt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.new_session_full(Some(&cwd), model.as_deref()).await })
                .await;
            this.update(cx, |view, cx| {
                view.creating_session = false;
                if view.session_load_generation != generation {
                    return;
                }
                match res {
                    Ok(Ok(resp)) => view.adopt_forked_session(resp, items, seed, prompt, title, cx),
                    Ok(Err(err)) => {
                        view.shell
                            .feed
                            .add_system_notice(format!("Could not fork the chat: {err}"));
                        // The composer was already cleared; give the prompt
                        // back so the typed text is not lost.
                        if let Some((text, attachments)) = prompt_for_restore {
                            view.attachments = attachments;
                            view.set_editor_content(text, cx);
                            view.sync_draft(false, cx);
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        view.shell
                            .feed
                            .add_system_notice(format!("Fork task aborted: {err}"));
                        if let Some((text, attachments)) = prompt_for_restore {
                            view.attachments = attachments;
                            view.set_editor_content(text, cx);
                            view.sync_draft(false, cx);
                        }
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn adopt_forked_session(
        &mut self,
        resp: SessionNewResponse,
        items: Vec<Rc<MessageItem>>,
        seed: Option<String>,
        prompt: Option<(String, Vec<String>)>,
        title: String,
        cx: &mut Context<Self>,
    ) {
        self.find.reset();
        let was_home = self.show_home;
        self.pending_session_transition = Some(self.capture_session_transition(!was_home));
        self.begin_session_navigation();
        self.deferred_session_transition = None;
        self.save_active_session();
        let id = resp.session_id.clone();
        let mut feed = MessageFeed::new();
        feed.messages = items;
        feed.auto_scroll_bottom = true;
        self.shell.feed = feed;
        self.force_feed_resync();
        self.adopt_planning_updates(&id);
        self.reset_editor(cx);
        self.pending_edit_resend = None;
        self.shell.sidebar.add_session(
            SessionItem::new(id.clone(), title.clone())
                .with_model(resp.model.clone())
                .with_owner_agent(self.harness.agent_key_for_session(&id)),
        );
        self.upsert_session_tab(id.clone(), true);
        self.shell.select_session(id.clone());
        self.reset_context_usage();
        let provider =
            self.provider_for_model(&resp.model, resp.provider.clone().unwrap_or_default());
        self.update_model_identity(resp.model.clone(), provider);
        self.session_mode = resp.mode.unwrap_or(SessionMode::Agent);
        if let Some(seed) = seed {
            self.fork_context.insert(id.clone(), seed);
        }
        self.home_connection_error = None;
        self.show_home = false;
        if let Some((text, attachments)) = prompt {
            self.start_turn(id.clone(), text, attachments, cx);
        }
        // Keep the runtime's session title in step with the sidebar.
        self.apply_session_rename(&id, &title, cx);
        self.sync_transport_state();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Quick ask overlay
    // ------------------------------------------------------------------

    fn open_quick_ask_modal(&mut self, cx: &mut Context<Self>) {
        if self.shell.active_modal.is_open() {
            return;
        }
        self.quick_ask_generation = self.quick_ask_generation.wrapping_add(1);
        self.shell.open_quick_ask(QuickAskModal::new());
        cx.notify();
    }

    fn on_open_quick_ask(
        &mut self,
        _: &shortcuts::QuickAsk,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.shell.active_modal, ActiveModal::QuickAsk(_)) {
            self.dismiss_quick_ask(cx);
            return;
        }
        self.open_quick_ask_modal(cx);
    }

    fn on_new_window(
        &mut self,
        _: &shortcuts::NewWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = window.bounds();
        let bounds = Bounds {
            origin: current.origin + point(px(28.0), px(28.0)),
            size: current.size,
        };
        if let Err(err) = spawn_chat_window(
            cx,
            self.bridge.clone(),
            self.rt.clone(),
            self.workspace.clone(),
            self.preferences.clone(),
            Some(bounds),
            None,
        ) {
            self.shell
                .feed
                .add_system_notice(format!("Could not open a new window: {err}"));
            cx.notify();
        }
    }

    /// Resolve what the overlay should display for its live session: the newest
    /// non-empty assistant answer, or a terminal notice when the turn yielded
    /// none (failure, cancel).
    fn quick_ask_answer(&self, modal: &QuickAskModal) -> (String, bool, Option<String>) {
        let Some(session_id) = modal.session_id.as_deref() else {
            return (String::new(), false, None);
        };
        let streaming = self.running_turns.contains(session_id);
        let Some(state) = self.cached_session_peek(session_id) else {
            return (String::new(), streaming, None);
        };
        let answer = state
            .feed
            .messages
            .iter()
            .rev()
            .find_map(|item| match item.as_ref() {
                MessageItem::Assistant(view) if !view.content.trim().is_empty() => {
                    Some(view.content.clone())
                }
                _ => None,
            });
        if let Some(text) = answer {
            return (text, streaming, None);
        }
        let notice = if streaming {
            None
        } else {
            state
                .feed
                .messages
                .iter()
                .rev()
                .find_map(|item| match item.as_ref() {
                    MessageItem::SystemNotice(notice) => Some(notice.clone()),
                    _ => None,
                })
        };
        (String::new(), streaming, notice)
    }

    fn quick_ask_revision(&self) -> u64 {
        match &self.shell.active_modal {
            ActiveModal::QuickAsk(modal) => modal
                .session_id
                .as_deref()
                .and_then(|id| self.cached_session_peek(id))
                .map(|state| state.feed.revision())
                .unwrap_or(0),
            _ => 0,
        }
    }

    fn ask_quick_ask(&mut self, cx: &mut Context<Self>) {
        let (prompt, can_submit) = match &self.shell.active_modal {
            ActiveModal::QuickAsk(modal) => (modal.input.trim().to_string(), modal.can_submit()),
            _ => return,
        };
        if !can_submit {
            return;
        }
        if !self.bridge.is_connected() {
            if let ActiveModal::QuickAsk(modal) = &mut self.shell.active_modal {
                modal.set_failed("Not connected to the HEX runtime — cannot ask right now.");
            }
            cx.notify();
            return;
        }
        if let ActiveModal::QuickAsk(modal) = &mut self.shell.active_modal {
            modal.set_ask_started();
        }
        cx.notify();
        let generation = self.quick_ask_generation;
        let cwd = self.workspace.to_string_lossy().to_string();
        let model = self.model_id.clone();
        let mode = self.session_mode;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.new_session_full(Some(&cwd), model.as_deref()).await })
                .await;
            this.update(cx, |view, cx| {
                let still_asked = matches!(view.shell.active_modal, ActiveModal::QuickAsk(_))
                    && view.quick_ask_generation == generation;
                if !still_asked {
                    // The overlay was dismissed (or replaced) while the
                    // session was starting; drop the orphaned runtime session.
                    if let Ok(Ok(resp)) = res {
                        view.discard_runtime_session(resp.session_id, false, cx);
                    }
                    return;
                }
                let resp = match res {
                    Ok(Ok(resp)) => resp,
                    Ok(Err(err)) => {
                        if let ActiveModal::QuickAsk(modal) = &mut view.shell.active_modal {
                            modal.set_failed(format!("Could not start the quick session: {err}"));
                        }
                        cx.notify();
                        return;
                    }
                    Err(err) => {
                        if let ActiveModal::QuickAsk(modal) = &mut view.shell.active_modal {
                            modal.set_failed(format!("Quick ask task aborted: {err}"));
                        }
                        cx.notify();
                        return;
                    }
                };
                let session_id = resp.session_id.clone();
                let session_mode = resp.mode.unwrap_or(mode);
                let provider =
                    view.provider_for_model(&resp.model, resp.provider.clone().unwrap_or_default());
                let mut feed = MessageFeed::new();
                feed.add_user_message(prompt.clone());
                let assistant_id = feed.start_assistant_streaming();
                view.sessions.put(
                    session_id.clone(),
                    SessionState {
                        feed,
                        draft: String::new(),
                        attachments: Vec::new(),
                        model_id: Some(resp.model.clone()),
                        current_model: resp.model.clone(),
                        current_provider: provider,
                        mode: session_mode,
                        planning: PlanningState::default(),
                        scroll_row: None,
                    },
                );
                view.turn_assistants
                    .insert(session_id.clone(), assistant_id);
                view.mark_turn_running(session_id.clone());
                if let ActiveModal::QuickAsk(modal) = &mut view.shell.active_modal {
                    modal.set_live(session_id.clone());
                }
                let params = view
                    .prompt_params(&session_id, &prompt, Vec::new())
                    .with_mode(session_mode);
                let bridge = view.bridge.clone();
                let rt = view.rt.clone();
                cx.spawn(async move |this, cx| {
                    let result = rt
                        .spawn(async move { bridge.send_prompt_params(params).await })
                        .await;
                    this.update(cx, |view, cx| view.finish_turn(&session_id, result, cx))
                        .ok();
                })
                .detach();
                view.sync_transport_state();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Promote the quick exchange into the main chat view. If the answer is
    /// still streaming it keeps streaming there under the same runtime session.
    fn open_quick_ask_in_chat(&mut self, cx: &mut Context<Self>) {
        let session_id = match &self.shell.active_modal {
            ActiveModal::QuickAsk(modal) => modal.session_id.clone(),
            _ => return,
        };
        let Some(session_id) = session_id else {
            return;
        };
        let Some(state) = self.pop_cached_session(&session_id) else {
            self.shell.dismiss_modal();
            cx.notify();
            return;
        };
        let title = state
            .feed
            .messages
            .iter()
            .find_map(|item| match item.as_ref() {
                MessageItem::User(card) => Some(session_title_from_prompt(&card.content)),
                _ => None,
            })
            .unwrap_or_else(|| "Quick ask".to_string());
        let model = if state.current_model.trim().is_empty() {
            self.current_model.clone()
        } else {
            state.current_model.clone()
        };
        self.quick_ask_generation = self.quick_ask_generation.wrapping_add(1);
        self.shell.dismiss_modal();
        self.find.reset();
        let was_home = self.show_home;
        self.pending_session_transition = Some(self.capture_session_transition(!was_home));
        self.begin_session_navigation();
        self.deferred_session_transition = None;
        self.save_active_session();
        self.shell.feed = state.feed;
        self.force_feed_resync();
        self.adopt_planning_updates(&session_id);
        self.reset_editor(cx);
        self.shell.sidebar.add_session(
            SessionItem::new(session_id.clone(), title)
                .with_model(model.clone())
                .with_owner_agent(self.harness.agent_key_for_session(&session_id)),
        );
        self.shell.select_session(session_id.clone());
        self.upsert_session_tab(session_id, false);
        self.reset_context_usage();
        self.update_model_identity(model, state.current_provider.clone());
        self.session_mode = state.mode;
        self.home_connection_error = None;
        self.show_home = false;
        self.sync_transport_state();
        cx.notify();
    }

    /// Close the overlay and discard its throwaway session: cancel a running
    /// turn, then delete the runtime session so it never shows in history.
    fn dismiss_quick_ask(&mut self, cx: &mut Context<Self>) {
        let session_id = match &self.shell.active_modal {
            ActiveModal::QuickAsk(modal) => modal.session_id.clone(),
            _ => return,
        };
        self.quick_ask_generation = self.quick_ask_generation.wrapping_add(1);
        self.shell.dismiss_modal();
        if let Some(id) = session_id {
            let was_running = self.mark_turn_finished(&id);
            self.pop_cached_session(&id);
            self.turn_assistants.remove(&id);
            self.discard_runtime_session(id, was_running, cx);
        }
        cx.notify();
    }

    fn discard_runtime_session(
        &mut self,
        session_id: String,
        cancel: bool,
        cx: &mut Context<Self>,
    ) {
        self.harness.forget_session(&session_id);
        if !self.bridge.is_connected() {
            self.pending_session_discards.push(session_id);
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |_this, _cx| {
            rt.spawn(async move {
                if cancel {
                    let _ = bridge.cancel_session(&session_id).await;
                }
                let _ = bridge.delete_session(&session_id).await;
            })
            .await
            .ok();
        })
        .detach();
    }

    fn execute_quick_ask_interaction(
        &mut self,
        interaction: QuickAskInteraction,
        cx: &mut Context<Self>,
    ) {
        match interaction {
            QuickAskInteraction::Ask => self.ask_quick_ask(cx),
            QuickAskInteraction::OpenInChat => self.open_quick_ask_in_chat(cx),
            QuickAskInteraction::Close => self.dismiss_quick_ask(cx),
        }
    }

    // ------------------------------------------------------------------
    // Background processes
    // ------------------------------------------------------------------

    fn open_processes_modal(&mut self, cx: &mut Context<Self>) {
        self.open_processes_panel(None, cx);
    }

    /// Opens the supervisor focused on `id`, or focuses it if already open.
    fn open_processes_modal_selected(&mut self, id: String, cx: &mut Context<Self>) {
        if let ActiveModal::Processes(modal) = &mut self.shell.active_modal {
            if let Some(index) = modal.processes.iter().position(|entry| entry.id == id) {
                modal.select(index);
                self.load_process_output(id, cx);
                cx.notify();
            }
            return;
        }
        self.open_processes_panel(Some(id), cx);
    }

    fn open_processes_panel(&mut self, select: Option<String>, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.shell.feed.add_system_notice(
                "Connect to the HEX runtime before inspecting background processes.",
            );
            cx.notify();
            return;
        }
        if self.shell.active_modal.is_open() {
            return;
        }
        self.processes_generation = self.processes_generation.wrapping_add(1);
        self.pending_process_selection = select;
        self.shell.open_processes(ProcessesModal::new());
        self.reload_processes(cx);
        self.start_process_poll(cx);
    }

    fn on_open_processes(
        &mut self,
        _: &shortcuts::OpenProcesses,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.shell.active_modal, ActiveModal::Processes(_)) {
            self.dismiss_processes_modal(cx);
            return;
        }
        if self.shell.active_modal.is_open() {
            return;
        }
        self.open_processes_modal(cx);
    }

    fn dismiss_processes_modal(&mut self, cx: &mut Context<Self>) {
        self.processes_generation = self.processes_generation.wrapping_add(1);
        self.pending_process_selection = None;
        self.shell.dismiss_modal();
        cx.notify();
    }

    /// Converts a `tools/call` response into gateway JSON text, folding policy
    /// and approval denials into an error message for the panel banner.
    fn gateway_tool_text(
        res: Result<
            Result<hex_protocol::models::ToolCallResponse, hex_protocol::error::AcpError>,
            tokio::task::JoinError,
        >,
    ) -> Result<String, String> {
        match res {
            Ok(Ok(response)) => {
                let text = response.output_text();
                if response.is_error.unwrap_or(false) {
                    Err(gateway_error_text(&text))
                } else {
                    Ok(text)
                }
            }
            Ok(Err(err)) => Err(format!("Runtime request failed: {err}")),
            Err(err) => Err(format!("Runtime task aborted: {err}")),
        }
    }

    fn reload_processes(&mut self, cx: &mut Context<Self>) {
        let generation = self.processes_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_call("list_processes", serde_json::json!({}))
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                let modal_current = view.processes_generation == generation;
                view.apply_process_list(res, modal_current, cx);
            })
            .ok();
        })
        .detach();
    }

    fn apply_process_list(
        &mut self,
        res: Result<
            Result<hex_protocol::models::ToolCallResponse, hex_protocol::error::AcpError>,
            tokio::task::JoinError,
        >,
        modal_current: bool,
        cx: &mut Context<Self>,
    ) {
        let outcome = Self::gateway_tool_text(res).and_then(|text| parse_process_list(&text));
        let processes = match outcome {
            Ok(processes) => processes,
            Err(err) => {
                if modal_current {
                    if let ActiveModal::Processes(modal) = &mut self.shell.active_modal {
                        modal.set_error(err);
                        cx.notify();
                    }
                }
                return;
            }
        };

        let rail: Vec<RightProcessEntry> = processes.iter().map(sidebar_process_entry).collect();
        if rail != self.sidebar_processes {
            self.sidebar_processes = rail;
            self.sidebar_processes_rev = self.sidebar_processes_rev.wrapping_add(1);
        }
        self.ensure_sidebar_process_poll(cx);

        if !matches!(self.shell.active_modal, ActiveModal::Processes(_)) {
            self.pending_process_selection = None;
            cx.notify();
            return;
        }
        if !modal_current {
            // A stale fetch from a previous opening; keep the pending
            // selection for the list the current supervisor requested.
            cx.notify();
            return;
        }

        let pending_selection = self.pending_process_selection.take();
        let reload_output = {
            let ActiveModal::Processes(modal) = &mut self.shell.active_modal else {
                unreachable!("guard checked the process supervisor");
            };
            let previous = modal.selected_process().map(|entry| entry.id.clone());
            modal.set_processes(processes);
            if let Some(pending) = pending_selection {
                modal
                    .processes
                    .iter()
                    .position(|entry| entry.id == pending)
                    .map(|index| {
                        modal.select(index);
                        pending
                    })
            } else if modal.busy || modal.output_loading {
                None
            } else {
                let selected = modal.selected_process();
                let changed = selected.map(|entry| entry.id.clone()) != previous;
                let running = selected.is_some_and(|entry| entry.state.running());
                if changed || running {
                    selected.map(|entry| entry.id.clone())
                } else {
                    None
                }
            }
        };
        if let Some(id) = reload_output {
            self.load_process_output(id, cx);
        }
        cx.notify();
    }

    fn load_process_output(&mut self, id: String, cx: &mut Context<Self>) {
        let generation = self.processes_generation;
        let offset = {
            let ActiveModal::Processes(modal) = &mut self.shell.active_modal else {
                return;
            };
            let Some(entry) = modal.processes.iter().find(|entry| entry.id == id) else {
                return;
            };
            let output_chars = entry.output_chars;
            if modal.output_for.as_deref() != Some(id.as_str()) {
                modal.begin_output_load();
            }
            output_chars.saturating_sub(PROCESS_OUTPUT_TAIL_CHARS)
        };
        cx.notify();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let request_id = id.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_call(
                            "read_terminal",
                            serde_json::json!({
                                "process_id": request_id,
                                "offset": offset,
                                "limit": PROCESS_OUTPUT_TAIL_CHARS,
                            }),
                        )
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                if view.processes_generation != generation {
                    return;
                }
                let outcome =
                    Self::gateway_tool_text(res).and_then(|text| parse_terminal_output(&text));
                if let ActiveModal::Processes(modal) = &mut view.shell.active_modal {
                    match outcome {
                        Ok(output) => modal.set_output(&id, output),
                        Err(err) => modal.set_output_error(&id, err),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn kill_background_process(&mut self, id: String, cx: &mut Context<Self>) {
        let generation = self.processes_generation;
        let ActiveModal::Processes(modal) = &mut self.shell.active_modal else {
            return;
        };
        if modal.busy {
            return;
        }
        modal.set_busy(true);
        cx.notify();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let request_id = id.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_call(
                            "kill_process",
                            serde_json::json!({ "process_id": request_id, "force": false }),
                        )
                        .await
                })
                .await;
            let outcome = Self::gateway_tool_text(res).and_then(|text| parse_tool_ack(&text));
            this.update(cx, |view, cx| {
                if view.processes_generation != generation {
                    return;
                }
                let mut refresh = false;
                if let ActiveModal::Processes(modal) = &mut view.shell.active_modal {
                    match outcome {
                        Ok(()) => {
                            modal.set_busy(false);
                            refresh = true;
                        }
                        Err(err) => modal.set_error(err),
                    }
                }
                if refresh {
                    view.reload_processes(cx);
                    view.load_process_output(id.clone(), cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Refreshes the open supervisor every few seconds so running processes
    /// settle to a terminal state and their output tail stays current.
    fn start_process_poll(&mut self, cx: &mut Context<Self>) {
        let generation = self.processes_generation;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let keep_polling = this
                .update(cx, |view, cx| {
                    let open = view.bridge.is_connected()
                        && view.processes_generation == generation
                        && matches!(view.shell.active_modal, ActiveModal::Processes(_));
                    let busy = matches!(
                        &view.shell.active_modal,
                        ActiveModal::Processes(modal) if modal.busy
                    );
                    if open && !busy {
                        view.reload_processes(cx);
                    }
                    open
                })
                .unwrap_or(false);
            if !keep_polling {
                break;
            }
        })
        .detach();
    }

    /// The rail polls while a turn runs or a process is still alive; the
    /// supervisor modal owns polling while it is open.
    fn should_poll_sidebar_processes(&self) -> bool {
        self.bridge.is_connected()
            && !matches!(self.shell.active_modal, ActiveModal::Processes(_))
            && (self.active_turn_running()
                || self
                    .sidebar_processes
                    .iter()
                    .any(|entry| entry.status == RightProcessStatus::Running))
    }

    fn ensure_sidebar_process_poll(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_process_poll_active || !self.should_poll_sidebar_processes() {
            return;
        }
        self.sidebar_process_poll_active = true;
        cx.spawn(async move |this, cx| loop {
            let keep = this
                .update(cx, |view, cx| {
                    if !view.should_poll_sidebar_processes() {
                        view.sidebar_process_poll_active = false;
                        return false;
                    }
                    view.reload_processes(cx);
                    true
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
            cx.background_executor().timer(Duration::from_secs(3)).await;
        })
        .detach();
    }

    fn execute_processes_interaction(
        &mut self,
        interaction: ProcessesInteraction,
        cx: &mut Context<Self>,
    ) {
        match interaction {
            ProcessesInteraction::Select(index) => {
                let mut kill = None;
                let mut selected = None;
                if let ActiveModal::Processes(modal) = &mut self.shell.active_modal {
                    if modal.selected == index {
                        kill = modal.activate_kill();
                    } else {
                        modal.select(index);
                        selected = modal.selected_process().map(|entry| entry.id.clone());
                    }
                }
                if let Some(id) = kill {
                    self.kill_background_process(id, cx);
                } else if let Some(id) = selected {
                    self.load_process_output(id, cx);
                } else {
                    cx.notify();
                }
            }
            ProcessesInteraction::Refresh => {
                if let ActiveModal::Processes(modal) = &mut self.shell.active_modal {
                    if modal.busy {
                        return;
                    }
                    modal.clear_error();
                }
                self.reload_processes(cx);
                cx.notify();
            }
            ProcessesInteraction::Arm(id) => {
                if let ActiveModal::Processes(modal) = &mut self.shell.active_modal {
                    if !modal.busy
                        && modal
                            .selected_process()
                            .is_some_and(|entry| entry.id == id && entry.state.running())
                    {
                        modal.confirm = Some(id);
                    }
                }
                cx.notify();
            }
            ProcessesInteraction::Kill(id) => self.kill_background_process(id, cx),
            ProcessesInteraction::Close => {
                self.dismiss_processes_modal(cx);
            }
        }
    }

    // ------------------------------------------------------------------
    // Working-tree review (Changes modal)
    // ------------------------------------------------------------------

    // ------------------------------------------------------------------
    // Workspace checkpoints
    // ------------------------------------------------------------------

    fn checkpoint_session(&self) -> String {
        self.shell
            .active_session_id
            .clone()
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| "workspace".to_string())
    }

    /// Snapshots the work tree before each turn so the turn can be rolled
    /// back. Awaited inside the turn's spawn so the agent's first writes
    /// cannot race the capture.
    async fn capture_turn_checkpoint(session_id: &str, workspace: &std::path::Path, rt: Handle) {
        if workspace.as_os_str().is_empty() || !workspace.is_dir() {
            return;
        }
        let ws = workspace.to_path_buf();
        let session = session_id.to_string();
        let _ = rt
            .spawn_blocking(move || git_checkpoints::capture(&ws, &session, "Before turn"))
            .await;
    }

    fn open_checkpoints_modal(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.shell
                .feed
                .add_system_notice("Open a project before browsing checkpoints.");
            cx.notify();
            return;
        }
        self.shell
            .open_checkpoints(CheckpointsModal::loading(self.checkpoint_session()));
        self.reload_checkpoints(cx);
    }

    fn reload_checkpoints(&mut self, cx: &mut Context<Self>) {
        let session = match &self.shell.active_modal {
            ActiveModal::Checkpoints(modal) => modal.session.clone(),
            _ => self.checkpoint_session(),
        };
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || git_checkpoints::list(&ws, &session))
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(checkpoints)) => modal.set_checkpoints(checkpoints),
                        Ok(Err(err)) => modal.set_error(Some(err)),
                        Err(err) => modal.set_error(Some(format!("git task aborted: {err}"))),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn capture_checkpoint_now(&mut self, cx: &mut Context<Self>) {
        let session = match &mut self.shell.active_modal {
            ActiveModal::Checkpoints(modal) => {
                if modal.busy {
                    return;
                }
                modal.set_busy(true);
                modal.session.clone()
            }
            _ => return,
        };
        cx.notify();
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || {
                    git_checkpoints::capture(&ws, &session, "Manual checkpoint")
                })
                .await;
            this.update(cx, |view, cx| match res {
                Ok(Ok(checkpoint)) => {
                    let short: String = checkpoint.commit.chars().take(7).collect();
                    view.shell
                        .feed
                        .add_system_notice(format!("Captured checkpoint {short}."));
                    if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                        modal.set_busy(false);
                    }
                    view.reload_checkpoints(cx);
                }
                Ok(Err(err)) => {
                    if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                        modal.set_error(Some(err));
                    }
                }
                Err(err) => {
                    if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                        modal.set_error(Some(format!("git task aborted: {err}")));
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn restore_checkpoint(&mut self, commit: String, cx: &mut Context<Self>) {
        if self.active_turn_running() {
            self.shell.feed.add_system_notice(
                "Wait for the current turn to finish before restoring a checkpoint.",
            );
            cx.notify();
            return;
        }
        let session = match &mut self.shell.active_modal {
            ActiveModal::Checkpoints(modal) => {
                if modal.busy {
                    return;
                }
                modal.set_busy(true);
                modal.session.clone()
            }
            _ => return,
        };
        cx.notify();
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        let target = commit.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || {
                    // Restore is destructive to tracked state, so keep a
                    // pre-restore snapshot to make it undoable.
                    let safety = git_checkpoints::capture(&ws, &session, "Before restore")?;
                    git_checkpoints::restore(&ws, &target)?;
                    Ok::<_, String>(safety)
                })
                .await;
            this.update(cx, |view, cx| match res {
                Ok(Ok(safety)) => {
                    let short: String = commit.chars().take(7).collect();
                    let safety_short: String = safety.commit.chars().take(7).collect();
                    view.shell.feed.add_system_notice(format!(
                        "Restored workspace to {short} (safety checkpoint {safety_short})."
                    ));
                    if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                        modal.set_busy(false);
                    }
                    view.mention_scan_started = false;
                    view.mention_scan_workspace = None;
                    view.mention_files.clear();
                    view.start_git_branch_lookup(cx);
                    view.reload_checkpoints(cx);
                }
                Ok(Err(err)) => {
                    if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                        modal.set_error(Some(err));
                    } else {
                        view.shell
                            .feed
                            .add_system_notice(format!("Restore failed: {err}"));
                    }
                }
                Err(err) => {
                    if let ActiveModal::Checkpoints(modal) = &mut view.shell.active_modal {
                        modal.set_error(Some(format!("git task aborted: {err}")));
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn execute_checkpoints_interaction(
        &mut self,
        interaction: CheckpointsInteraction,
        cx: &mut Context<Self>,
    ) {
        match interaction {
            CheckpointsInteraction::Capture => self.capture_checkpoint_now(cx),
            CheckpointsInteraction::Select(index) => {
                let commit = match &mut self.shell.active_modal {
                    ActiveModal::Checkpoints(modal) => {
                        if modal.selected == index {
                            modal.activate_restore()
                        } else {
                            modal.select(index);
                            None
                        }
                    }
                    _ => None,
                };
                match commit {
                    Some(commit) => self.restore_checkpoint(commit, cx),
                    None => cx.notify(),
                }
            }
            CheckpointsInteraction::Restore(commit) => self.restore_checkpoint(commit, cx),
            CheckpointsInteraction::Close => {
                if let ActiveModal::Checkpoints(modal) = &self.shell.active_modal {
                    if modal.busy {
                        return;
                    }
                }
                self.shell.dismiss_modal();
                cx.notify();
            }
        }
    }

    fn refresh_session_subagents(&mut self, session_id: String, cx: &mut Context<Self>) {
        let Some(bridge) = self.shell.acp_bridge.clone() else {
            return;
        };
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .session_subagents(&session_id)
                        .await
                        .map(|v| (session_id, v))
                })
                .await;
            if let Ok(Ok((sid, subagents))) = res {
                this.update(cx, |view, cx| {
                    view.session_subagents.insert(sid, subagents);
                    view.right_sidebar_subagent_version =
                        view.right_sidebar_subagent_version.wrapping_add(1);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Session management (DX2): rename / pin / archive / delete + search.
    // ------------------------------------------------------------------

    fn open_session_actions(&mut self, session_id: String, cx: &mut Context<Self>) {
        let Some(item) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|s| s.id == session_id)
        else {
            return;
        };
        let modal = SessionActionModal::open_menu(
            session_id,
            item.title.clone(),
            item.is_pinned,
            item.is_archived,
        );
        self.shell.active_modal = ActiveModal::SessionAction(modal);
        cx.notify();
    }

    fn open_session_search(&mut self, cx: &mut Context<Self>) {
        let query = self.shell.sidebar.session_list.search_query.clone();
        self.shell.active_modal = ActiveModal::SessionSearch(SessionSearchModal::new(query));
        cx.notify();
    }

    fn open_setting(&mut self, key: String, cx: &mut Context<Self>) {
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.request_setting(&key);
            cx.notify();
            return;
        }
        self.open_settings_modal(cx);
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.request_setting(&key);
        }
        cx.notify();
    }

    fn has_extensions_surface(&self) -> bool {
        self.show_extensions || matches!(self.shell.active_modal, ActiveModal::Extensions(_))
    }

    fn active_extensions(&self) -> Option<&ExtensionsModal> {
        if let ActiveModal::Extensions(modal) = &self.shell.active_modal {
            Some(modal)
        } else if self.show_extensions {
            Some(&self.extensions_page)
        } else {
            None
        }
    }

    fn active_extensions_mut(&mut self) -> Option<&mut ExtensionsModal> {
        if let ActiveModal::Extensions(modal) = &mut self.shell.active_modal {
            Some(modal)
        } else if self.show_extensions {
            Some(&mut self.extensions_page)
        } else {
            None
        }
    }

    fn extensions_target_mut(&mut self) -> &mut ExtensionsModal {
        if let ActiveModal::Extensions(modal) = &mut self.shell.active_modal {
            modal
        } else {
            &mut self.extensions_page
        }
    }

    fn open_extensions_modal(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::Extensions(_)) {
            self.extensions_generation = self.extensions_generation.wrapping_add(1);
            self.extensions_request = self.extensions_request.wrapping_add(1);
            self.shell.dismiss_modal();
            self.clear_modal_history();
            if self.bridge.is_connected() {
                self.refresh_extensions(cx);
            } else {
                cx.notify();
            }
            return;
        }
        self.extensions_generation = self.extensions_generation.wrapping_add(1);
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let mut modal = ExtensionsModal::new();
        if !self.bridge.is_connected() {
            modal.set_error("Runtime offline — connect HEX to manage extensions.");
        }
        self.shell.show_extensions(modal);
        self.clear_modal_history();
        if self.bridge.is_connected() {
            self.refresh_extensions(cx);
        }
        cx.notify();
    }

    fn refresh_extensions(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let selected_id = self
            .active_extensions()
            .and_then(|modal| modal.selected_id.clone());
        let is_open = self.has_extensions_surface();
        if is_open && !self.extensions_target_mut().discovery_loaded {
            self.extensions_target_mut().busy = true;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let mcp_bridge = self.bridge.clone();
        let mcp_rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = mcp_rt
                .spawn(async move { mcp_bridge.mcp_servers_list().await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                match result {
                    Ok(Ok(response)) => view.extensions_target_mut().apply_mcp_servers(response),
                    Ok(Err(error)) => view.extensions_target_mut().apply_mcp_error(format!(
                        "Could not load MCP servers: {}",
                        extension_error("load MCP servers", &error)
                    )),
                    Err(error) => view
                        .extensions_target_mut()
                        .apply_mcp_error(format!("MCP server inventory task aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    let ext_fut = bridge.extensions_list();
                    let skills_fut =
                        bridge.skills_list(hex_protocol::models::SkillsListParams::default());
                    let tools_fut = bridge.tools_list();
                    tokio::join!(ext_fut, skills_fut, tools_fut)
                })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let mut refresh_detail = false;
                let mut trigger_discover = false;
                match result {
                    Ok((ext_res, skills_res, tools_res)) => {
                        match ext_res {
                            Ok(response) => {
                                let presentation = response.presentation.clone();
                                let count = response.extensions.len();
                                view.shell.sidebar.extensions_count = count;
                                let modal = view.extensions_target_mut();
                                refresh_detail = selected_id.as_ref().is_some_and(|id| {
                                    response
                                        .extensions
                                        .iter()
                                        .any(|extension| &extension.id == id)
                                });
                                modal.apply_list(response);
                                trigger_discover = !modal.discovery_loaded;
                                view.apply_extension_presentation(presentation, cx);
                            }
                            Err(error) => {
                                if view.has_extensions_surface() {
                                    view.extensions_target_mut().set_error(format!(
                                        "Could not load extensions: {}",
                                        extension_error("load extensions", &error)
                                    ));
                                }
                            }
                        }
                        if let Ok(skills_resp) = skills_res {
                            view.extensions_target_mut()
                                .apply_skills(skills_resp.skills);
                        }
                        if let Ok(tools) = tools_res {
                            view.extensions_target_mut().apply_tools(tools);
                        }
                    }
                    Err(error) => {
                        if view.has_extensions_surface() {
                            view.extensions_target_mut()
                                .set_error(format!("Extension inventory task aborted: {error}"));
                        }
                    }
                }
                if refresh_detail {
                    view.request_extension_detail(selected_id.expect("selected id"), cx);
                } else if trigger_discover && view.bridge.is_connected() {
                    view.search_extensions(false, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn request_extension_detail(&mut self, extension_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() || !self.has_extensions_surface() {
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        if let Some(modal) = self.active_extensions_mut() {
            modal.set_detail_loading(extension_id.clone());
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let requested_id = extension_id.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.extensions_get(&requested_id).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                if modal.selected_id.as_deref() != Some(extension_id.as_str()) {
                    return;
                }
                match result {
                    Ok(Ok(response)) => modal.apply_detail(response),
                    Ok(Err(error)) => modal.set_error(format!(
                        "Could not load extension details: {}",
                        extension_error("load details", &error)
                    )),
                    Err(error) => {
                        modal.set_error(format!("Extension detail task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn execute_extension_interaction(
        &mut self,
        interaction: ExtensionsInteraction,
        cx: &mut Context<Self>,
    ) {
        if self.active_extensions().is_some_and(|modal| modal.busy)
            && !matches!(interaction, ExtensionsInteraction::Close)
        {
            cx.notify();
            return;
        }
        let clears_credential_history = matches!(
            &interaction,
            ExtensionsInteraction::BeginCredential { .. }
                | ExtensionsInteraction::CancelCredential
                | ExtensionsInteraction::McpAdd
                | ExtensionsInteraction::McpEdit(_)
                | ExtensionsInteraction::McpCancel
                | ExtensionsInteraction::Close
        );
        let Some(action) = self
            .active_extensions_mut()
            .and_then(|modal| modal.handle_interaction(interaction))
        else {
            if clears_credential_history {
                self.clear_modal_history();
            }
            cx.notify();
            return;
        };
        match action {
            ExtensionsInteraction::Close => {
                self.extensions_generation = self.extensions_generation.wrapping_add(1);
                self.extensions_request = self.extensions_request.wrapping_add(1);
                if matches!(self.shell.active_modal, ActiveModal::Extensions(_)) {
                    self.shell.dismiss_modal();
                    self.clear_modal_history();
                    if self.bridge.is_connected() {
                        self.refresh_extensions(cx);
                    } else {
                        cx.notify();
                    }
                } else {
                    self.close_extensions(cx);
                }
            }
            ExtensionsInteraction::Refresh => {
                if let Some(modal) = self.active_extensions_mut() {
                    modal.clear_feedback();
                }
                self.refresh_extensions(cx);
            }
            ExtensionsInteraction::AddLocal => self.pick_extension_folder(cx),
            ExtensionsInteraction::Install(path) => self.install_extension(path, cx),
            ExtensionsInteraction::InstallMarketplace(extension_id) => {
                self.install_marketplace_extension(extension_id, cx)
            }
            ExtensionsInteraction::Search => self.search_extensions(false, cx),
            ExtensionsInteraction::LoadMore => self.search_extensions(true, cx),
            ExtensionsInteraction::CheckUpdates => self.check_extension_updates(cx),
            ExtensionsInteraction::Update(extension_id) => self.update_extension(extension_id, cx),
            ExtensionsInteraction::LockProject => self.lock_extensions(cx),
            ExtensionsInteraction::ApplyTheme {
                extension_id,
                theme_id,
            } => {
                let selected = self
                    .extension_presentation
                    .themes
                    .iter()
                    .find(|theme| theme.extension_id == extension_id && theme.id == theme_id)
                    .cloned();
                if let Some(selected) = selected {
                    self.applied_extension_theme = Some((selected.extension_id, selected.id));
                    cx.set_global(self.configured_extension_theme());
                }
                if let ActiveModal::Extensions(modal) = &mut self.shell.active_modal {
                    if self.applied_extension_theme.as_ref() == Some(&(extension_id, theme_id)) {
                        modal.set_status("Theme applied to native app colors.");
                    } else {
                        modal.set_status(
                            "Theme unavailable — refresh verified extensions before applying it.",
                        );
                    }
                }
                cx.notify();
            }
            ExtensionsInteraction::ResetTheme => {
                self.applied_extension_theme = None;
                cx.set_global(self.configured_extension_theme());
                if let ActiveModal::Extensions(modal) = &mut self.shell.active_modal {
                    modal.set_status("Restored the selected app theme.");
                }
                cx.notify();
            }
            ExtensionsInteraction::Select(extension_id) => {
                if let Some(modal) = self.active_extensions_mut() {
                    modal.clear_feedback();
                }
                self.request_extension_detail(extension_id, cx);
            }
            ExtensionsInteraction::Back => {
                if let Some(modal) = self.active_extensions_mut() {
                    modal.detail = None;
                    modal.selected_id = None;
                    modal.selected_marketplace_id = None;
                    modal.confirm_uninstall = None;
                    modal.clear_feedback();
                }
            }
            ExtensionsInteraction::Enable(extension_id) => {
                self.set_extension_enabled(extension_id, true, false, cx)
            }
            ExtensionsInteraction::Disable(extension_id) => {
                self.set_extension_enabled(extension_id, false, false, cx)
            }
            ExtensionsInteraction::ApproveAndEnable(extension_id) => {
                self.set_extension_enabled(extension_id, true, true, cx)
            }
            ExtensionsInteraction::RequestUninstall(extension_id) => {
                if let Some(modal) = self.active_extensions_mut() {
                    modal.confirm_uninstall = Some(extension_id);
                    modal.clear_feedback();
                }
            }
            ExtensionsInteraction::ConfirmUninstall(extension_id) => {
                self.uninstall_extension(extension_id, cx)
            }
            ExtensionsInteraction::SaveCredential {
                extension_id,
                key,
                credential,
            } => self.save_extension_credential(extension_id, key, credential, cx),
            ExtensionsInteraction::DeleteCredential { extension_id, key } => {
                self.delete_extension_credential(extension_id, key, cx)
            }
            ExtensionsInteraction::SetTab(_)
            | ExtensionsInteraction::ToggleInstalled
            | ExtensionsInteraction::ToggleSection(_)
            | ExtensionsInteraction::SelectMarketplace(_)
            | ExtensionsInteraction::SetCategory(_)
            | ExtensionsInteraction::FocusSearch
            | ExtensionsInteraction::ClearSearch
            | ExtensionsInteraction::CancelUninstall
            | ExtensionsInteraction::McpAdd
            | ExtensionsInteraction::McpEdit(_)
            | ExtensionsInteraction::McpRemove(_)
            | ExtensionsInteraction::McpCancelRemove
            | ExtensionsInteraction::McpSetScope(_)
            | ExtensionsInteraction::McpSetTransport(_)
            | ExtensionsInteraction::McpFocusField(_)
            | ExtensionsInteraction::McpCancel => unreachable!("local extension interaction"),
            ExtensionsInteraction::BeginCredential { .. }
            | ExtensionsInteraction::CancelCredential => {}
            ExtensionsInteraction::SubmitCredential => {
                unreachable!("credential submission must produce a save")
            }
            ExtensionsInteraction::McpSubmit => unreachable!("MCP submission must produce a save"),
            ExtensionsInteraction::McpSave(params) => self.save_mcp_server(params, cx),
            ExtensionsInteraction::McpConfirmRemove(id) => self.remove_mcp_server(id, cx),
        }
        cx.notify();
    }

    fn search_extensions(&mut self, append: bool, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot search marketplaces.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_search_request = self.extensions_search_request.wrapping_add(1);
        let request = self.extensions_search_request;
        let is_open = self.has_extensions_surface();
        let (query, cursor) = {
            let modal = self.extensions_target_mut();
            if modal.query.chars().count() > 200 {
                modal.set_error("Search is too long.");
                return;
            }
            if is_open && (!modal.discovery_loaded || !modal.query.trim().is_empty() || append) {
                modal.busy = true;
            }
            modal.clear_feedback();
            (
                modal.query.clone(),
                append.then(|| modal.next_cursor.clone()).flatten(),
            )
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionSearchParams {
                query,
                cursor,
                limit: 30,
            };
            let result = rt
                .spawn(async move { bridge.extensions_search(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation
                    || view.extensions_search_request != request
                {
                    return;
                }
                let is_open = view.has_extensions_surface();
                let modal = view.extensions_target_mut();
                match result {
                    Ok(Ok(response)) => modal.apply_search(response, append),
                    Ok(Err(error)) => {
                        if is_open {
                            modal.set_error(format!(
                                "Marketplace search failed: {}",
                                extension_error("search", &error)
                            ));
                        } else {
                            modal.busy = false;
                        }
                    }
                    Err(error) => {
                        if is_open {
                            modal.set_error(format!("Marketplace search task aborted: {error}"));
                        } else {
                            modal.busy = false;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn install_marketplace_extension(&mut self, extension_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot install an extension.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let Some((source, revision)) = (match self.active_extensions_mut() {
            Some(modal) => {
                let Some(entry) = modal
                    .marketplace
                    .iter()
                    .find(|entry| entry.id == extension_id)
                    .cloned()
                else {
                    modal.set_error("The marketplace entry changed. Search again.");
                    return;
                };
                if !entry.installable
                    || modal
                        .extensions
                        .iter()
                        .any(|extension| extension.id == extension_id)
                {
                    modal.set_error("This marketplace entry cannot be installed.");
                    return;
                }
                modal.busy = true;
                modal.clear_feedback();
                Some((entry.source, modal.revision.clone()))
            }
            None => None,
        }) else {
            return;
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionInstallParams {
                path: None,
                source: Some(source),
                enable: Some(false),
                expected_revision: (!revision.is_empty()).then_some(revision),
            };
            let result = rt.spawn(async move { bridge.extensions_install(params).await }).await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => {
                        modal.selected_id = Some(response.extension.id);
                        modal.set_status("Remote extension installed disabled. Review and approve it before enabling.");
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!("Remote install failed: {}", extension_error("install", &error))),
                    Err(error) => modal.set_error(format!("Remote install task aborted: {error}")),
                }
                cx.notify();
            }).ok();
        }).detach();
    }

    fn check_extension_updates(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot check for updates.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.clear_feedback();
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.extensions_updates_check().await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => modal.apply_updates(response.updates, response.revision),
                    Ok(Err(error)) => modal.set_error(format!(
                        "Update check failed: {}",
                        extension_error("check updates", &error)
                    )),
                    Err(error) => modal.set_error(format!("Update check task aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn update_extension(&mut self, extension_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot update an extension.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let Some(revision) = self.active_extensions().map(|modal| modal.revision.clone()) else {
            return;
        };
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.clear_feedback();
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let requested_id = extension_id.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    bridge
                        .extensions_update(
                            &requested_id,
                            (!revision.is_empty()).then_some(revision.as_str()),
                        )
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(_)) => {
                        modal.updates.retain(|update| update.id != extension_id);
                        modal
                            .set_status("Extension updated and disabled. Review and reapprove it.");
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Extension update failed: {}",
                        extension_error("update", &error)
                    )),
                    Err(error) => {
                        modal.set_error(format!("Extension update task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn lock_extensions(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot lock extensions.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let Some(revision) = self.active_extensions().map(|modal| modal.revision.clone()) else {
            return;
        };
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.clear_feedback();
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    bridge
                        .extensions_lock_write((!revision.is_empty()).then_some(revision.as_str()))
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => {
                        modal.revision = response.revision;
                        modal.set_status(format!(
                            "Locked {} extension(s) to {}.",
                            response.extension_count, response.path
                        ));
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Project lock failed: {}",
                        extension_error("lock", &error)
                    )),
                    Err(error) => modal.set_error(format!("Project lock task aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pick_extension_folder(&mut self, cx: &mut Context<Self>) {
        let generation = self.extensions_generation;
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Install HEX Extension")
            .pick_folder();
        cx.spawn(async move |this, cx| {
            let Some(folder) = dialog.await else {
                return;
            };
            let path = folder.path().to_string_lossy().to_string();
            let _ = cx.update(|cx| {
                let _ = this.update(cx, |view, cx| {
                    if view.extensions_generation == generation && view.has_extensions_surface() {
                        view.install_extension(path, cx);
                    }
                });
            });
        })
        .detach();
    }

    fn install_extension(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot install an extension.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let Some(revision) = self.active_extensions().map(|modal| modal.revision.clone()) else {
            return;
        };
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.set_status("Validating and installing the local extension…");
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionInstallParams {
                path: Some(path),
                source: None,
                enable: Some(false),
                expected_revision: (!revision.is_empty()).then_some(revision),
            };
            let result = rt
                .spawn(async move { bridge.extensions_install(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => {
                        modal.selected_id = Some(response.extension.id);
                        modal.set_status(
                            "Extension installed. Review and approve it before enabling.",
                        );
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Extension install failed: {}",
                        extension_error("install", &error)
                    )),
                    Err(error) => {
                        modal.set_error(format!("Extension install task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_extension_enabled(
        &mut self,
        extension_id: String,
        enabled: bool,
        approve: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot change extension state.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let Some(revision) = self.active_extensions().map(|modal| modal.revision.clone()) else {
            return;
        };
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.clear_feedback();
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionSetEnabledParams {
                extension_id,
                enabled,
                approve: approve.then_some(true),
                expected_revision: (!revision.is_empty()).then_some(revision),
            };
            let result = rt
                .spawn(async move { bridge.extensions_set_enabled(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(_)) => {
                        modal.set_status(if enabled {
                            "Extension enabled."
                        } else {
                            "Extension disabled."
                        });
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Extension state change failed: {}",
                        extension_error("change extension state", &error)
                    )),
                    Err(error) => modal.set_error(format!("Extension state task aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn uninstall_extension(&mut self, extension_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot uninstall an extension.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let Some(revision) = self.active_extensions().map(|modal| modal.revision.clone()) else {
            return;
        };
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.clear_feedback();
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let expected_revision = (!revision.is_empty()).then_some(revision);
            let result = rt
                .spawn(async move {
                    bridge
                        .extensions_uninstall(&extension_id, expected_revision.as_deref())
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(_)) => {
                        modal.detail = None;
                        modal.selected_id = None;
                        modal.confirm_uninstall = None;
                        modal.set_status("Extension uninstalled and credentials removed.");
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Extension uninstall failed: {}",
                        extension_error("uninstall", &error)
                    )),
                    Err(error) => {
                        modal.set_error(format!("Extension uninstall task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn save_extension_credential(
        &mut self,
        extension_id: String,
        key: String,
        credential: Zeroizing<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot save a credential.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionCredentialSetParams {
                extension_id: extension_id.clone(),
                key: key.clone(),
                credential: credential.to_string(),
            };
            let result = rt
                .spawn(async move { bridge.extensions_credential_set(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(_)) => {
                        view.request_extension_detail(extension_id, cx);
                        if let Some(modal) = view.active_extensions_mut() {
                            modal.set_status("Credential saved to the OS keychain.");
                        }
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Credential save failed: {}",
                        extension_error("save credential", &error)
                    )),
                    Err(error) => modal.set_error(format!("Credential save task aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn delete_extension_credential(
        &mut self,
        extension_id: String,
        key: String,
        cx: &mut Context<Self>,
    ) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot delete a credential.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        if let Some(modal) = self.active_extensions_mut() {
            modal.busy = true;
            modal.clear_feedback();
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionCredentialDeleteParams {
                extension_id: extension_id.clone(),
                key,
            };
            let result = rt
                .spawn(async move { bridge.extensions_credential_delete(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(_)) => {
                        view.request_extension_detail(extension_id, cx);
                        if let Some(modal) = view.active_extensions_mut() {
                            modal.set_status("Credential deleted from the OS keychain.");
                        }
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "Credential delete failed: {}",
                        extension_error("delete credential", &error)
                    )),
                    Err(error) => {
                        modal.set_error(format!("Credential delete task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn save_mcp_server(
        &mut self,
        params: hex_protocol::models::McpServerSaveParams,
        cx: &mut Context<Self>,
    ) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot save an MCP server.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.mcp_server_save(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => {
                        modal.finish_mcp_save(response);
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "MCP server save failed: {}",
                        extension_error("save MCP server", &error)
                    )),
                    Err(error) => modal.set_error(format!("MCP server save task aborted: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_mcp_server(&mut self, server_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.set_extensions_error("Runtime offline — cannot remove an MCP server.");
            return;
        }
        let generation = self.extensions_generation;
        self.extensions_request = self.extensions_request.wrapping_add(1);
        let request = self.extensions_request;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let removed_id = server_id.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.mcp_server_remove(&removed_id).await })
                .await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => {
                        modal.finish_mcp_remove(&server_id, response);
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!(
                        "MCP server removal failed: {}",
                        extension_error("remove MCP server", &error)
                    )),
                    Err(error) => {
                        modal.set_error(format!("MCP server removal task aborted: {error}"))
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn set_extensions_error(&mut self, message: impl Into<String>) {
        if let Some(modal) = self.active_extensions_mut() {
            modal.set_error(message);
        }
    }

    /// DX3: opens the editable settings modal and hydrates it from the
    /// runtime via `config/get`. Offline: the modal states that honestly
    /// instead of inventing values.
    fn open_settings_modal(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::Settings(_)) {
            self.shell.dismiss_modal();
            cx.notify();
            return;
        }
        self.settings_generation = self.settings_generation.wrapping_add(1);
        let generation = self.settings_generation;
        let mut modal = SettingsModal::loading_with_preferences(self.preferences.clone());
        self.populate_settings_harness_context(&mut modal);
        if !self.bridge.is_connected() {
            modal.mark_load_failed("Runtime offline — settings unavailable until HEX connects.");
            modal.set_tools_error("Runtime offline — connect HEX to load the tool registry.");
            modal.set_skills_error("Runtime offline — connect HEX to load the skill registry.");
            modal
                .set_providers_error("Runtime offline — connect HEX to load provider connections.");
            self.shell.active_modal = ActiveModal::Settings(modal);
            self.populate_agent_settings_rows();
            cx.notify();
            return;
        }
        let skill_session_id = self.resolve_skill_session_id();
        if skill_session_id.is_some() {
            modal.set_skills_loading();
        } else {
            modal.set_skills_error(SKILLS_SESSION_REQUIRED);
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.get_config().await }).await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                let load_error = match &res {
                    Ok(Err(err)) => Some(format!("config/get failed: {err}")),
                    Err(err) => Some(format!("config task aborted: {err}")),
                    Ok(Ok(_)) => None,
                };
                if let Some(error) = &load_error {
                    view.shell.feed.add_system_notice(error.clone());
                }
                if let Ok(Ok(cfg)) = &res {
                    if let Some(model) = &cfg.config.model {
                        view.apply_runtime_model_settings(model);
                    }
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(cfg)) => modal.apply_view(&cfg),
                        _ => modal.mark_load_failed(load_error.unwrap_or_else(|| {
                            "Could not read settings from the runtime.".to_string()
                        })),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        if let Some(session_id) = skill_session_id {
            self.request_skills_inventory(session_id, generation, false, cx);
        }

        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    if bridge.supports_feature("tools.policy.write").await {
                        bridge
                            .tools_policy_get()
                            .await
                            .map(SettingsToolsResult::Policy)
                            .map_err(|error| format!("tools/policy/get failed: {error}"))
                    } else {
                        bridge
                            .tools_list()
                            .await
                            .map(SettingsToolsResult::List)
                            .map_err(|error| format!("tools/list failed: {error}"))
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(SettingsToolsResult::Policy(policy))) => {
                            modal.set_tool_policy(policy)
                        }
                        Ok(Ok(SettingsToolsResult::List(tools))) => modal.set_tools(tools),
                        Ok(Err(error)) => modal.set_tools_error(error),
                        Err(err) => {
                            modal.set_tools_error(format!("Tool inventory task aborted: {err}"))
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        self.refresh_settings_providers(cx);
        self.request_storage_breakdown(generation, cx);
        self.shell.active_modal = ActiveModal::Settings(modal);
        self.populate_agent_settings_rows();
        cx.notify();
    }

    fn request_storage_breakdown(&mut self, generation: u64, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.storage_breakdown().await })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(breakdown)) => modal.set_storage_breakdown(breakdown),
                        Ok(Err(err)) => {
                            modal.fail_maintenance(format!("Storage scan failed: {err}"))
                        }
                        Err(err) => {
                            modal.fail_maintenance(format!("Storage scan task aborted: {err}"))
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_settings_providers(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let generation = self.settings_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.providers_list().await }).await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(providers)) => modal.set_providers(providers),
                        Ok(Err(err)) => {
                            modal.set_providers_error(format!("providers/list failed: {err}"))
                        }
                        Err(err) => modal
                            .set_providers_error(format!("Provider inventory task aborted: {err}")),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fill the Agents settings rows with each backend's current state. Called
    /// whenever the modal (re)builds its fields, since `apply_view` resets them.
    fn populate_agent_settings_rows(&mut self) {
        const AGENT_ROWS: [(&str, &str); 8] = [
            ("desktop.action.agent.hex", "hex"),
            ("desktop.action.agent.claude-native", "claude-native"),
            ("desktop.action.agent.gemini", "gemini"),
            ("desktop.action.agent.kiro", "kiro"),
            ("desktop.action.agent.opencode", "opencode"),
            ("desktop.action.agent.uvx-agent", "uvx-agent"),
            ("desktop.action.agent.codex", "codex"),
            ("desktop.action.agent.qoder", "qoder"),
        ];
        let active = self.harness.active_id().as_str().to_string();
        let rows: Vec<(&'static str, &'static str)> = AGENT_ROWS
            .iter()
            .map(|(key, instance_id)| {
                let fallback = HarnessRegistry::fallback_for_primary(instance_id);
                let badge = if active == *instance_id {
                    "Active"
                } else if fallback.is_some_and(|fb| active == fb) {
                    "Active (ACP)"
                } else if self.harness.contains(instance_id) {
                    "Use"
                } else if fallback.is_some_and(|fb| self.harness.contains(fb)) {
                    "Use (ACP)"
                } else {
                    "Install"
                };
                (*key, badge)
            })
            .collect();
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        for field in &mut modal.fields {
            let SettingField::Action { key, value, .. } = field else {
                continue;
            };
            if let Some((_, badge)) = rows.iter().find(|(row_key, _)| row_key == key) {
                *value = (*badge).to_string();
            }
        }
    }

    /// Activate a backend from the Agents settings section, or rescan when the
    /// row is `refresh`; uninstalled backends report their install hint.
    fn activate_agent_backend(&mut self, instance_id: &str, cx: &mut Context<Self>) {
        if instance_id == "refresh" {
            let installed = self.harness.refresh_discovery();
            self.populate_agent_settings_rows();
            if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                modal.error = None;
                modal.set_status(format!("Rescanned agent backends: {installed} installed."));
            }
            cx.notify();
            return;
        }
        let target_id = if self.harness.contains(instance_id) {
            Some(instance_id.to_string())
        } else {
            HarnessRegistry::fallback_for_primary(instance_id)
                .filter(|fb| self.harness.contains(fb))
                .map(str::to_string)
        };
        if let Some(resolved_id) = target_id {
            // Switching is a radio choice in Settings: stay on the page and
            // move the check to the new backend.
            self.set_active_harness(&resolved_id, cx);
            self.populate_agent_settings_rows();
            cx.notify();
            return;
        }
        let hint = self
            .harness
            .discovery()
            .iter()
            .find(|candidate| candidate.id == instance_id)
            .map(|candidate| candidate.install_hint.clone())
            .unwrap_or_else(|| format!("`{instance_id}` is not installed"));
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.set_status(format!("Not installed — {hint}"));
        } else {
            self.shell
                .feed
                .add_system_notice(format!("Agent backend not installed — {hint}"));
        }
        cx.notify();
    }

    fn activate_settings_action(&mut self, key: &'static str, cx: &mut Context<Self>) {
        if let Some(instance_id) = key.strip_prefix("desktop.action.agent.") {
            let instance_id = instance_id.to_string();
            self.activate_agent_backend(&instance_id, cx);
            return;
        }
        if key == "model.cloudBaseUrl" {
            if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                modal.reveal_setting(key);
            }
            cx.notify();
            return;
        }
        if key == "desktop.action.gcPreview" {
            // Read-only preview: stays inside the settings modal and never
            // mutates config, so the dirty guard below does not apply.
            self.execute_gc_preview(cx);
            return;
        }
        if key == "desktop.action.storageScan" {
            self.execute_storage_scan(cx);
            return;
        }
        if key == "desktop.action.gcRun" {
            self.execute_gc_run(cx);
            return;
        }
        if key == "desktop.action.cleanArtifacts" {
            self.execute_clean_artifacts(cx);
            return;
        }
        if !matches!(
            key,
            "desktop.action.models"
                | "desktop.action.sessions"
                | "desktop.action.cloud"
                | "desktop.action.extensions"
        ) {
            return;
        }
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            if modal.dirty_count() > 0 {
                modal.error = Some(
                    "Retry or revert your unsaved change before opening another settings view."
                        .to_string(),
                );
                cx.notify();
                return;
            }
        }
        self.shell.dismiss_modal();
        self.clear_modal_history();
        match key {
            "desktop.action.models" => self.request_model_picker(cx),
            "desktop.action.sessions" => self.open_session_search(cx),
            "desktop.action.cloud" => self.open_account_modal(cx),
            "desktop.action.extensions" => self.open_extensions(cx),
            _ => unreachable!("validated settings action"),
        }
    }

    fn execute_provider_credential_save(
        &mut self,
        provider: String,
        credential: String,
        cx: &mut Context<Self>,
    ) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        modal.busy = true;
        modal.error = None;
        modal.status = None;
        let generation = self.settings_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.set_provider_credential(&provider, &credential).await })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) => {
                            if !modal.apply_provider_credential(
                                response.provider,
                                response.changed,
                                false,
                            ) {
                                modal.fail_provider_credential(
                                    "The provider catalog changed before the credential could be applied."
                                        .to_string(),
                                );
                            }
                        }
                        Ok(Err(err)) => modal
                            .fail_provider_credential(format!("Provider credential save failed: {err}")),
                        Err(err) => modal.fail_provider_credential(format!(
                            "Provider credential task aborted: {err}"
                        )),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn execute_provider_credential_delete(&mut self, provider: String, cx: &mut Context<Self>) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        modal.busy = true;
        modal.error = None;
        modal.status = None;
        let generation = self.settings_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.delete_provider_credential(&provider).await })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) => {
                            if !modal.apply_provider_credential(
                                response.provider,
                                response.changed,
                                true,
                            ) {
                                modal.fail_provider_credential(
                                    "The provider catalog changed before the credential could be applied."
                                        .to_string(),
                                );
                            }
                        }
                        Ok(Err(err)) => modal.fail_provider_credential(format!(
                            "Provider credential removal failed: {err}"
                        )),
                        Err(err) => modal.fail_provider_credential(format!(
                            "Provider credential task aborted: {err}"
                        )),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn execute_provider_endpoint_save(
        &mut self,
        provider: String,
        base_url: String,
        cx: &mut Context<Self>,
    ) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        modal.busy = true;
        modal.error = None;
        modal.status = None;
        let generation = self.settings_generation;
        let removed = base_url.is_empty();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.set_provider_endpoint(&provider, &base_url).await })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) => {
                            if !modal.apply_provider_endpoint(
                                response.provider,
                                response.changed,
                                removed,
                            ) {
                                modal.fail_provider_endpoint(
                                    "The provider catalog changed before the endpoint could be applied."
                                        .to_string(),
                                );
                            }
                        }
                        Ok(Err(err)) => modal
                            .fail_provider_endpoint(format!("Provider endpoint save failed: {err}")),
                        Err(err) => modal.fail_provider_endpoint(format!(
                            "Provider endpoint task aborted: {err}"
                        )),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn execute_tool_policy_save(
        &mut self,
        tool: String,
        mode: hex_protocol::models::ToolPolicyMode,
        cx: &mut Context<Self>,
    ) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        let Some(expected_revision) = modal.revision.clone() else {
            modal.fail_tool_policy("Load the tool policy before changing it.");
            cx.notify();
            return;
        };
        let wire_mode = tool_policy_wire_mode(mode);
        let request_tool = tool.clone();
        let tool_for_request = request_tool.clone();
        modal.busy = true;
        modal.error = None;
        modal.status = None;
        let generation = self.settings_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_policy_set(&tool_for_request, wire_mode, &expected_revision)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) => modal.apply_tool_policy(response, request_tool),
                        Ok(Err(error)) => {
                            modal.fail_tool_policy(format!("Tool policy save failed: {error}"))
                        }
                        Err(error) => {
                            modal.fail_tool_policy(format!("Tool policy task aborted: {error}"))
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The ACP session used for skill-registry reads and toggles: the active
    /// session, or the first live sidebar session when none is focused.
    fn resolve_skill_session_id(&self) -> Option<String> {
        self.shell
            .active_session_id
            .clone()
            .filter(|session_id| !session_id.trim().is_empty())
            .or_else(|| {
                self.shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .find(|session| !session.is_archived && !session.id.trim().is_empty())
                    .map(|session| session.id.clone())
            })
    }

    fn request_skills_inventory(
        &mut self,
        session_id: String,
        generation: u64,
        clear_busy: bool,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let request_session = session_id.clone();
            let res = rt
                .spawn(async move { bridge.list_skills(&request_session).await })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) if response.is_error.unwrap_or(false) => {
                            modal.set_skills_error(format!("/skills failed: {}", response.output))
                        }
                        Ok(Ok(response)) => modal.set_skills_output(&response.output),
                        Ok(Err(err)) => modal.set_skills_error(format!("/skills failed: {err}")),
                        Err(err) => {
                            modal.set_skills_error(format!("Skill inventory task aborted: {err}"))
                        }
                    }
                    if clear_busy {
                        modal.busy = false;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// DX6: applies a skill enable/disable through the runtime `/skill`
    /// command, then re-reads the inventory so the row reflects the ledger.
    fn execute_skill_toggle(&mut self, name: String, enable: bool, cx: &mut Context<Self>) {
        let session_id = self.resolve_skill_session_id();
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        let Some(session_id) = session_id else {
            modal.fail_skill_toggle(SKILLS_SESSION_REQUIRED);
            cx.notify();
            return;
        };
        let generation = self.settings_generation;
        modal.busy = true;
        modal.error = None;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let request_session = session_id.clone();
            let toggle_name = name.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .toggle_skill(&request_session, &toggle_name, enable)
                        .await
                })
                .await;
            let accepted = matches!(
                &res,
                Ok(Ok(response)) if !response.is_error.unwrap_or(false)
            );
            let apply_name = name.clone();
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) if response.is_error.unwrap_or(false) => {
                            modal.fail_skill_toggle(format!("/skill failed: {}", response.output))
                        }
                        Ok(Ok(response)) => modal.apply_skill_toggle(&apply_name, &response.output),
                        Ok(Err(err)) => modal.fail_skill_toggle(format!("/skill failed: {err}")),
                        Err(err) => {
                            modal.fail_skill_toggle(format!("Skill toggle task aborted: {err}"))
                        }
                    }
                }
                if accepted {
                    view.request_skills_inventory(session_id, generation, true, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// DX7: runs a read-only retention preview via `maintenance/gcPreview`.
    /// The sweep never deletes anything; the report renders as an info row
    /// in the Retention section.
    fn execute_gc_preview(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        let generation = self.settings_generation;
        modal.busy = true;
        modal.error = None;
        modal.status = None;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.gc_preview().await }).await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(response)) => modal.set_gc_preview(response),
                        Ok(Err(err)) => {
                            modal.error = Some(format!("Retention preview failed: {err}"));
                            modal.busy = false;
                        }
                        Err(err) => {
                            modal.error = Some(format!("Retention preview task aborted: {err}"));
                            modal.busy = false;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn execute_storage_scan(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        let generation = self.settings_generation;
        modal.busy = true;
        modal.error = None;
        modal.set_status("Scanning .hex/data and workspace build caches…".to_string());
        self.request_storage_breakdown(generation, cx);
        cx.notify();
    }

    fn execute_gc_run(&mut self, cx: &mut Context<Self>) {
        let (armed, auto_vacuum) = {
            let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
                return;
            };
            let armed = modal.gc_confirm_armed;
            let auto_vac = modal
                .fields
                .iter()
                .find_map(|f| match f {
                    crate::ui::modals::settings::SettingField::Toggle {
                        key: "retention.autoVacuum",
                        value,
                        ..
                    } => Some(*value),
                    _ => None,
                })
                .unwrap_or(false);
            modal.busy = true;
            modal.error = None;
            modal.set_status(if armed {
                "Running HEX retention cleanup…".to_string()
            } else {
                "Previewing reclaimable HEX retention data…".to_string()
            });
            (armed, auto_vac)
        };
        let generation = self.settings_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    if armed {
                        bridge.gc_run(auto_vacuum).await
                    } else {
                        bridge.gc_preview().await
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                let mut completed = false;
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(report)) => {
                            if armed {
                                modal.set_gc_run(report);
                                completed = true;
                            } else {
                                modal.arm_gc_run(report);
                            }
                        }
                        Ok(Err(err)) => {
                            modal.fail_maintenance(format!("Retention sweep failed: {err}"))
                        }
                        Err(err) => {
                            modal.fail_maintenance(format!("Retention task aborted: {err}"))
                        }
                    }
                }
                if completed {
                    view.request_storage_breakdown(generation, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn execute_clean_artifacts(&mut self, cx: &mut Context<Self>) {
        let armed = {
            let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
                return;
            };
            let armed = modal.clean_confirm_armed;
            modal.busy = true;
            modal.error = None;
            modal.set_status(if armed {
                "Removing derived build caches…".to_string()
            } else {
                "Verifying build caches (dry-run & git-tracked check)…".to_string()
            });
            armed
        };
        let generation = self.settings_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let params = hex_protocol::models::CleanArtifactsParams {
            workspace_root: (!self.workspace.as_os_str().is_empty())
                .then(|| self.workspace.display().to_string()),
            targets: Vec::new(),
            dry_run: !armed,
            confirm: armed,
            force: false,
        };
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.clean_artifacts(params).await })
                .await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                let mut completed = false;
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(report)) => {
                            if armed {
                                modal.set_clean_executed(report);
                                completed = true;
                            } else {
                                modal.set_clean_preview(report);
                            }
                        }
                        Ok(Err(err)) => {
                            modal.fail_maintenance(format!("Build cache clean failed: {err}"))
                        }
                        Err(err) => {
                            modal.fail_maintenance(format!("Build cache clean task aborted: {err}"))
                        }
                    }
                }
                if completed {
                    view.request_storage_breakdown(generation, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// DX3: writes the modal's dirty diff via `config/set`; the fresh view in
    /// the response re-bases the modal, failures keep the operator's edits.
    /// Saves a committed settings change straight away; settings have no
    /// separate Save step.
    fn autosave_settings(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Settings(modal) = &mut self.shell.active_modal else {
            return;
        };
        if !modal.wants_autosave() {
            return;
        }
        modal.mark_autosave_attempt();
        self.execute_settings_save(cx);
    }

    fn execute_settings_save(&mut self, cx: &mut Context<Self>) {
        let ActiveModal::Settings(modal) = &self.shell.active_modal else {
            return;
        };
        if let Some(error) = modal.validation_error() {
            if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                modal.error = Some(error);
            }
            cx.notify();
            return;
        }
        let (updates, changed_desktop) = {
            let ActiveModal::Settings(modal) = &self.shell.active_modal else {
                return;
            };
            if modal.dirty_count() == 0 {
                return;
            }
            (modal.dirty_updates(), modal.changed_desktop_preferences())
        };
        let previous_channel = self.preferences.update_channel.clone();
        let mut desktop_saved = false;
        if let Some(preferences) = changed_desktop {
            self.preferences = preferences.clone();
            if let Err(error) = self.apply_desktop_preferences(cx) {
                if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                    modal.busy = false;
                    modal.error = Some(format!("Desktop save failed: {error}"));
                }
                cx.notify();
                return;
            }
            desktop_saved = true;
            if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                modal.desktop_preferences = preferences;
                modal.apply_desktop_saved();
                modal.error = None;
                modal.set_quiet_status("Desktop preferences saved on this device.".to_string());
            }
        }
        if previous_channel != self.preferences.update_channel
            && self
                .cloud_status
                .as_ref()
                .is_some_and(|status| status.logged_in)
        {
            self.refresh_cloud_update(cx);
        }
        if updates.as_object().is_none_or(|m| m.is_empty()) {
            if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                modal.busy = false;
            }
            self.clear_modal_history();
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let expected_revision = if let ActiveModal::Settings(modal) = &self.shell.active_modal {
            modal.revision.clone()
        } else {
            None
        };
        if !bridge.is_connected() {
            if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                modal.busy = false;
                modal.error = Some(if desktop_saved {
                    format!(
                        "Desktop preferences saved. Runtime settings were not saved: {}",
                        AcpError::ConnectionClosed
                    )
                } else {
                    format!("Save failed: {}", AcpError::ConnectionClosed)
                });
            }
            cx.notify();
            return;
        }
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.busy = true;
            modal.error = None;
        }
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.set_config(updates, expected_revision).await })
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(saved)) => {
                            modal.apply_saved(&saved);
                            if desktop_saved {
                                modal.set_quiet_status(format!(
                                    "Saved {} runtime key{} and desktop preferences.",
                                    saved.changed.len(),
                                    if saved.changed.len() == 1 { "" } else { "s" }
                                ));
                            }
                            view.clear_modal_history();
                            if saved.changed.iter().any(|key| key.starts_with("model.")) {
                                view.refresh_model_config(cx);
                            }
                            if saved.changed.iter().any(|key| {
                                matches!(key.as_str(), "model.cloudBaseUrl" | "model.cloudProvider")
                            }) {
                                view.refresh_settings_providers(cx);
                            }
                        }
                        Ok(Err(err)) => {
                            modal.busy = false;
                            let message = if err.is_config_revision_conflict() {
                                if let Some(revision) = err.config_revision_conflict_revision() {
                                    modal.revision = Some(revision.to_string());
                                    concat!(
                                        "Runtime settings changed elsewhere. Your edits were kept; ",
                                        "retry to apply them to the latest config."
                                    )
                                    .to_string()
                                } else {
                                    concat!(
                                        "Runtime settings changed elsewhere. Close and reopen Settings ",
                                        "to load the latest values, then change the setting again."
                                    )
                                    .to_string()
                                }
                            } else {
                                format!("Runtime save failed: {err}")
                            };
                            modal.error = Some(if desktop_saved {
                                format!("Desktop preferences saved. {message}")
                            } else if err.is_config_revision_conflict() {
                                message
                            } else {
                                format!("Save failed: {err}")
                            });
                        }
                        Err(err) => {
                            modal.busy = false;
                            modal.error = Some(if desktop_saved {
                                format!("Desktop preferences saved. Runtime save task aborted: {err}")
                            } else {
                                format!("Save task aborted: {err}")
                            });
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Synchronizes `has_draft` and cached `search_preview` onto `session_list.sessions`
    /// so session rows show draft indicators and search scans titles, projects, and recent messages.
    pub(super) fn sync_session_list_metadata(&mut self) {
        let active_id = self.shell.active_session_id.clone();
        let active_has_draft = !self.content.trim().is_empty() || !self.attachments.is_empty();
        for session in &mut self.shell.sidebar.session_list.sessions {
            let sid = &session.id;
            let draft_stored = self
                .drafts
                .get(sid)
                .is_some_and(|text| !text.trim().is_empty())
                || !self.drafts.get_attachments(sid).is_empty();
            let draft_cached = self
                .tab_sessions
                .get(sid)
                .or_else(|| self.sessions.peek(sid))
                .is_some_and(|st| !st.draft.trim().is_empty() || !st.attachments.is_empty());
            session.has_draft = if active_id.as_deref() == Some(sid.as_str()) {
                active_has_draft || draft_stored
            } else {
                draft_stored || draft_cached
            };

            let feed_opt = if active_id.as_deref() == Some(sid.as_str()) {
                Some(&self.shell.feed)
            } else {
                self.tab_sessions
                    .get(sid)
                    .or_else(|| self.sessions.peek(sid))
                    .map(|st| &st.feed)
            };
            if let Some(feed) = feed_opt {
                let mut snippet = String::new();
                for item in feed.messages.iter().rev() {
                    let piece = match item.as_ref() {
                        MessageItem::User(card) => Some(card.content.as_str()),
                        MessageItem::Assistant(view) => Some(view.content.as_str()),
                        MessageItem::PlanArtifact(card) => Some(card.plan.title.as_str()),
                        _ => None,
                    };
                    if let Some(text) = piece.map(str::trim).filter(|t| !t.is_empty()) {
                        if !snippet.is_empty() {
                            snippet.push(' ');
                        }
                        let remaining = 600usize.saturating_sub(snippet.len());
                        if remaining == 0 {
                            break;
                        }
                        if text.len() <= remaining {
                            snippet.push_str(text);
                        } else {
                            let mut end = remaining;
                            while !text.is_char_boundary(end) {
                                end -= 1;
                            }
                            snippet.push_str(&text[..end]);
                            break;
                        }
                    }
                }
                if !snippet.is_empty() {
                    session.search_preview = Some(snippet);
                }
            }
        }
    }

    /// Search results matching the modal query, from the same
    /// `filter_sessions` the sidebar renders. The sidebar's own query stays
    /// empty — the modal owns the search text while it is open.
    fn search_results(
        &mut self,
        modal: &SessionSearchModal,
    ) -> Vec<crate::ui::session_list::SessionItem> {
        self.sync_session_list_metadata();
        self.shell
            .sidebar
            .session_list
            .set_search_query(modal.query.clone());
        let results: Vec<crate::ui::session_list::SessionItem> = self
            .shell
            .sidebar
            .session_list
            .filter_sessions()
            .into_iter()
            .cloned()
            .collect();
        self.shell.sidebar.session_list.set_search_query("");
        results
    }

    fn execute_session_action(&mut self, outcome: SessionActionOutcome, cx: &mut Context<Self>) {
        let ActiveModal::SessionAction(modal) = &self.shell.active_modal else {
            return;
        };
        let session_id = modal.session_id.clone();
        self.shell.dismiss_modal();
        match outcome {
            SessionActionOutcome::Rename(title) => {
                self.apply_session_rename(&session_id, &title, cx)
            }
            SessionActionOutcome::Fork => self.fork_session(session_id, cx),
            SessionActionOutcome::Delete => self.apply_session_delete(&session_id, cx),
            SessionActionOutcome::TogglePin(pinned) => {
                self.apply_session_pin(&session_id, pinned, cx)
            }
            SessionActionOutcome::ToggleArchive(archived) => {
                self.apply_session_archive(&session_id, archived, cx)
            }
        }
    }

    fn apply_session_rename(&mut self, session_id: &str, title: &str, cx: &mut Context<Self>) {
        let revision = self
            .session_title_revisions
            .entry(session_id.to_string())
            .or_default();
        *revision = revision.wrapping_add(1);
        let old_title = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .map(|s| s.title.clone());
        self.explicitly_renamed_sessions
            .insert(session_id.to_string());
        self.shell
            .sidebar
            .session_list
            .rename_session(session_id, title);
        let bridge = self.bridge.clone();
        let sid = session_id.to_string();
        if !self.harness.is_hex_session(&sid) {
            cx.notify();
            return;
        }
        let title_owned = title.to_string();
        let revert = old_title;
        let sid_revert = sid.clone();
        if !bridge.is_connected() {
            self.shell
                .feed
                .add_system_notice(format!("Rename failed: {}", AcpError::ConnectionClosed));
            if let Some(old) = revert {
                self.shell
                    .sidebar
                    .session_list
                    .rename_session(&sid_revert, old);
            }
            cx.notify();
            return;
        }
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.rename_session(&sid, &title_owned).await })
                .await;
            this.update(cx, |view, cx| {
                if let Err(err) = res {
                    view.shell
                        .feed
                        .add_system_notice(format!("Rename task aborted: {err}"));
                } else if let Ok(Err(err)) = res {
                    view.shell
                        .feed
                        .add_system_notice(format!("Rename failed: {err}"));
                    if let Some(old) = revert {
                        view.shell
                            .sidebar
                            .session_list
                            .rename_session(&sid_revert, old);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Drop every per-session side table. Without this, titles, hydration
    /// markers and subagent snapshots for deleted sessions live for the whole
    /// app run.
    fn forget_session_state(&mut self, session_id: &str) {
        self.mark_turn_finished(session_id);
        self.turn_assistants.remove(session_id);
        self.thought_starts.remove(session_id);
        self.pending_planning.remove(session_id);
        self.session_title_revisions.remove(session_id);
        self.title_hydration_in_flight.remove(session_id);
        self.title_hydration_attempted.remove(session_id);
        self.pending_inferred_session_titles.remove(session_id);
        self.explicitly_renamed_sessions.remove(session_id);
        self.llm_titled_sessions.remove(session_id);
        self.session_subagents.remove(session_id);
        self.queued_prompts.remove(session_id);
        self.fork_context.remove(session_id);
    }

    fn apply_session_delete(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let was_active = self.shell.active_session_id.as_deref() == Some(session_id);
        self.forget_session_state(session_id);
        if self.drafts.remove(session_id) {
            self.flush_drafts();
        }
        self.sessions.pop(session_id);
        self.tab_sessions.remove(session_id);
        self.unread_tabs.remove(session_id);
        if let Some(tab_idx) = self.tabs.iter().position(
            |tab| matches!(tab, BrowserTab::Session { session_id: id } if id == session_id),
        ) {
            self.tabs.remove(tab_idx);
            if self.tabs.is_empty() {
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs.push(BrowserTab::NewTab {
                    id,
                    harness_id: self.harness.active_id().as_str().to_string(),
                });
                self.active_tab_index = 0;
            } else if tab_idx < self.active_tab_index {
                self.active_tab_index -= 1;
            } else if self.active_tab_index >= self.tabs.len() {
                self.active_tab_index = self.tabs.len() - 1;
            }
        }
        self.shell.sidebar.session_list.delete_session(session_id);
        if was_active {
            self.begin_session_navigation();
            self.shell.feed = MessageFeed::new();
            self.shell.active_session_id = None;
            self.feed_synced_count = 0;
            self.feed_synced_revision = 0;
            self.sync_transport_state();
        }
        if !self.harness.is_hex_session(session_id) {
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        if !bridge.is_connected() {
            self.shell
                .feed
                .add_system_notice(format!("Delete failed: {}", AcpError::ConnectionClosed));
            self.refresh_session_list(cx);
            cx.notify();
            return;
        }
        let rt = self.rt.clone();
        let sid = session_id.to_string();
        let workspace = self.workspace.clone();
        cx.spawn(async move |this, cx| {
            let deleted = sid.clone();
            let res = rt
                .spawn(async move { bridge.delete_session(&sid).await })
                .await;
            if matches!(res, Ok(Ok(_))) && !workspace.as_os_str().is_empty() {
                // Checkpoint refs are per-session; remove them only after the
                // runtime confirms the session was deleted.
                let _ = rt
                    .spawn_blocking(move || git_checkpoints::delete_refs(&workspace, &deleted))
                    .await;
            }
            this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(_)) => {}
                    Ok(Err(err)) => {
                        view.shell
                            .feed
                            .add_system_notice(format!("Delete failed: {err}"));
                        view.refresh_session_list(cx);
                    }
                    Err(err) => {
                        view.shell
                            .feed
                            .add_system_notice(format!("Delete task aborted: {err}"));
                        view.refresh_session_list(cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_session_pin(&mut self, session_id: &str, pinned: bool, cx: &mut Context<Self>) {
        if let Some(item) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            item.is_pinned = pinned;
        }
        let sid_undo = session_id.to_string();
        let label = if pinned {
            "Pinned chat"
        } else {
            "Unpinned chat"
        };
        self.show_undo_toast(
            label,
            "Undo",
            Rc::new(move |view, _, cx| {
                view.apply_session_pin_without_toast(&sid_undo, !pinned, cx);
            }),
            cx,
        );
        self.spawn_session_flag(session_id, pinned, cx, "Pin", "pin_session");
    }

    fn apply_session_pin_without_toast(
        &mut self,
        session_id: &str,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            item.is_pinned = pinned;
        }
        self.spawn_session_flag(session_id, pinned, cx, "Pin", "pin_session");
    }

    fn apply_session_archive(&mut self, session_id: &str, archived: bool, cx: &mut Context<Self>) {
        self.apply_session_archive_inner(session_id, archived, true, cx);
    }

    fn apply_session_archive_inner(
        &mut self,
        session_id: &str,
        archived: bool,
        announce_undo: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(item) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter_mut()
            .find(|s| s.id == session_id)
        {
            item.is_archived = archived;
        }
        if archived && self.shell.active_session_id.as_deref() == Some(session_id) {
            self.begin_session_navigation();
            // Archiving the visible chat returns to Home; the session stays
            // resumable from the archived section.
            self.shell.feed = MessageFeed::new();
            self.shell.active_session_id = None;
            self.feed_synced_count = 0;
            self.feed_synced_revision = 0;
            self.sync_transport_state();
        }
        if announce_undo {
            let sid_undo = session_id.to_string();
            let label = if archived {
                "Archived chat"
            } else {
                "Restored chat from archive"
            };
            self.show_undo_toast(
                label,
                "Undo",
                Rc::new(move |view, _, cx| {
                    view.apply_session_archive_inner(&sid_undo, !archived, false, cx);
                }),
                cx,
            );
        }
        self.spawn_session_flag(session_id, archived, cx, "Archive", "archive_session");
    }

    /// Bridge call for a pin/archive flag flip; reverts the optimistic local
    /// flag on failure.
    fn spawn_session_flag(
        &mut self,
        session_id: &str,
        value: bool,
        cx: &mut Context<Self>,
        label: &'static str,
        kind: &'static str,
    ) {
        if !self.harness.is_hex_session(session_id) {
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let sid = session_id.to_string();
        let sid_revert = sid.clone();
        cx.spawn(async move |this, cx| {
            let res = if kind == "pin_session" {
                rt.spawn(async move { bridge.pin_session(&sid, value).await })
                    .await
            } else {
                rt.spawn(async move { bridge.archive_session(&sid, value).await })
                    .await
            };
            this.update(cx, |view, cx| {
                let failed = match &res {
                    Ok(Ok(_)) => false,
                    Ok(Err(err)) => {
                        view.shell
                            .feed
                            .add_system_notice(format!("{label} failed: {err}"));
                        true
                    }
                    Err(err) => {
                        view.shell
                            .feed
                            .add_system_notice(format!("{label} task aborted: {err}"));
                        true
                    }
                };
                if failed {
                    if let Some(item) = view
                        .shell
                        .sidebar
                        .session_list
                        .sessions
                        .iter_mut()
                        .find(|s| s.id == sid_revert)
                    {
                        if kind == "pin_session" {
                            item.is_pinned = !value;
                        } else {
                            item.is_archived = !value;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Phase 3: opens the first pending approval from the modal queue, if any.
    /// Used by the sidebar "Needs you" row and the header bell.
    fn open_first_pending_approval(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::Approval(_)) {
            return;
        }
        if let Some(ActiveModal::Approval(modal)) = self.shell.modal_queue.pop_front() {
            self.shell.active_modal = ActiveModal::Approval(modal);
            cx.notify();
        }
    }

    fn maybe_trigger_startup_connected_popup(&mut self, cx: &mut Context<Self>) {
        if self.connection_popup_shown_once
            || self.shell.sidebar.provider_status.state != ProviderState::Connected
        {
            return;
        }
        self.connection_popup_shown_once = true;
        self.connection_popup_generation = self.connection_popup_generation.wrapping_add(1);
        let generation = self.connection_popup_generation;
        self.connection_popup_visible = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2400))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.connection_popup_generation == generation {
                    view.connection_popup_visible = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn feed_scroll_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "feed_jump_scroll")
    }

    fn start_jump_to_latest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.shell.feed.len();
        let max_y = f32::from(self.feed_list.max_offset_for_scrollbar().height);
        let start_y =
            (-f32::from(self.feed_list.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_y);
        let key = self.feed_scroll_key(cx);
        if motion::MotionSystem::is_reduced(cx) || (max_y - start_y) <= 1.0 {
            self.feed_scroll_anim = None;
            motion::MotionSystem::remove(cx, key);
            self.feed_list.scroll_to(gpui::ListOffset {
                item_ix: count,
                offset_in_item: px(0.0),
            });
            self.feed_scrolled_up
                .store(false, std::sync::atomic::Ordering::Relaxed);
            cx.notify();
            return;
        }
        self.feed_scroll_anim = Some((start_y, max_y));
        motion::MotionSystem::snap(window, cx, key, 0.0, motion::SMOOTH);
        motion::MotionSystem::set_target(window, cx, key, 1.0, motion::SMOOTH);
        cx.notify();
    }

    fn sync_feed_scroll_motion(&mut self, cx: &mut Context<Self>) {
        let Some((start_y, target_y)) = self.feed_scroll_anim else {
            return;
        };
        let key = self.feed_scroll_key(cx);
        let t = motion::MotionSystem::value_or(cx, key, 1.0).clamp(0.0, 1.0);
        let desired_y = start_y + (target_y - start_y) * t;
        let current_y = -f32::from(self.feed_list.scroll_px_offset_for_scrollbar().y);
        let delta = desired_y - current_y;
        if delta.abs() > 0.25 {
            self.feed_list.scroll_by(px(delta));
        }
        if t >= 1.0 || motion::MotionSystem::is_settled(&*cx, key) {
            self.feed_list.scroll_to(gpui::ListOffset {
                item_ix: self.shell.feed.len(),
                offset_in_item: px(0.0),
            });
            self.feed_scroll_anim = None;
            motion::MotionSystem::remove(cx, key);
            self.feed_scrolled_up
                .store(false, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn sync_todo_stack_motion(&self, window: &mut Window, cx: &mut Context<Self>) {
        let reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "todo_stack_reveal",
            "composer_todos",
        );
        if self.planning.todos.is_empty() {
            motion::MotionSystem::remove(cx, reveal.spatial);
            motion::MotionSystem::remove(cx, reveal.opacity);
        } else {
            reveal.set(window, cx, self.todos_expanded);
        }
    }

    fn mode_glow_accent(theme: &HermesTheme, mode: SessionMode) -> Rgba {
        match mode {
            SessionMode::Agent => theme.accent_blue(),
            SessionMode::Code => theme.sage_fg(),
            SessionMode::Plan => theme.warning_amber(),
            SessionMode::Chat => theme.mockup_text_muted,
        }
    }

    fn home_dock_retract_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "home_dock_retract")
    }

    fn sync_home_dock_retract_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.home_dock_retract_key(cx);
        let target = if self.session_mode == SessionMode::Chat {
            0.0
        } else {
            1.0
        };
        if !motion::MotionSystem::has(&*cx, key) {
            motion::MotionSystem::snap(window, cx, key, target, motion::SNAPPY);
        } else {
            motion::MotionSystem::set_target(window, cx, key, target, motion::SNAPPY);
        }
    }

    fn home_dock_retract_state(&self, cx: &Context<Self>) -> (f32, bool) {
        let fallback = if self.session_mode == SessionMode::Chat {
            0.0
        } else {
            1.0
        };
        let key = self.home_dock_retract_key(cx);
        let v = motion::MotionSystem::value_or(cx, key, fallback).clamp(0.0, 1.0);
        (v, v > 0.01)
    }

    fn mode_glow_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "composer_mode_glow")
    }

    fn sync_mode_glow_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.mode_glow_key(cx);
        if self.session_mode != self.glow_mode_to {
            let theme = HermesTheme::get(cx);
            let prev_t = motion::MotionSystem::value_or(cx, key, 1.0).clamp(0.0, 1.0);
            let prev_target: Hsla = Self::mode_glow_accent(theme, self.glow_mode_to).into();
            let current_color = if prev_t >= 1.0 {
                prev_target
            } else {
                let from = self
                    .glow_from_color
                    .unwrap_or_else(|| Self::mode_glow_accent(theme, self.glow_mode_from).into());
                motion::lerp_hsla(from, prev_target, prev_t)
            };
            self.glow_from_color = Some(current_color);
            self.glow_mode_from = self.glow_mode_to;
            self.glow_mode_to = self.session_mode;
            let preset = motion::SNAPPY.with_duration(0.32);
            if motion::MotionSystem::is_reduced(cx) {
                motion::MotionSystem::snap(window, cx, key, 1.0, preset);
                self.glow_from_color = None;
            } else {
                motion::MotionSystem::snap(window, cx, key, 0.0, preset);
                motion::MotionSystem::set_target(window, cx, key, 1.0, preset);
            }
        } else if motion::MotionSystem::has(&*cx, key)
            && motion::MotionSystem::is_settled(&*cx, key)
        {
            motion::MotionSystem::remove(cx, key);
            self.glow_from_color = None;
            self.glow_mode_from = self.glow_mode_to;
        }
    }

    fn current_mode_glow_accent(&self, theme: &HermesTheme, cx: &Context<Self>) -> Rgba {
        let key = self.mode_glow_key(cx);
        if !motion::MotionSystem::has(cx, key) {
            return Self::mode_glow_accent(theme, self.session_mode);
        }
        let t = motion::MotionSystem::value_or(cx, key, 1.0).clamp(0.0, 1.0);
        if t >= 1.0 {
            return Self::mode_glow_accent(theme, self.glow_mode_to);
        }
        let target: Hsla = Self::mode_glow_accent(theme, self.glow_mode_to).into();
        let from = self
            .glow_from_color
            .unwrap_or_else(|| Self::mode_glow_accent(theme, self.glow_mode_from).into());
        motion::lerp_hsla(from, target, t).into()
    }

    fn mode_text_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "composer_mode_text")
    }

    fn sync_mode_text_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.mode_text_key(cx);
        let preset = motion::SNAPPY.with_duration(0.32);
        if self.session_mode != self.mode_text_to {
            self.mode_text_from = self.mode_text_to;
            self.mode_text_to = self.session_mode;
            motion::MotionSystem::snap(window, cx, key, 0.0, preset);
            motion::MotionSystem::set_opacity_target(window, cx, key, 1.0, preset);
        } else if motion::MotionSystem::has(&*cx, key)
            && motion::MotionSystem::is_settled(&*cx, key)
        {
            motion::MotionSystem::remove(cx, key);
            self.mode_text_from = self.mode_text_to;
        }
    }

    fn mode_text_transition(
        &self,
        cx: &Context<Self>,
    ) -> Option<(SessionMode, SessionMode, f32, bool)> {
        let key = self.mode_text_key(cx);
        if !motion::MotionSystem::has(cx, key) {
            return None;
        }
        let t = motion::MotionSystem::value_or(cx, key, 1.0).clamp(0.0, 1.0);
        if t >= 1.0 || self.mode_text_from == self.mode_text_to {
            return None;
        }
        Some((
            self.mode_text_from,
            self.mode_text_to,
            t,
            motion::MotionSystem::is_reduced(cx),
        ))
    }

    fn render_blurred_swipe_text(
        container: Div,
        label: &'static str,
        dx: f32,
        alpha: f32,
        blur: f32,
        color: Rgba,
    ) -> Div {
        let mut out = container;
        if blur > 0.02 {
            let outer = 4.0 * blur;
            let inner = 1.8 * blur;
            let taps = [
                (dx - outer, alpha * 0.14 * blur),
                (dx - inner, alpha * 0.24 * blur),
                (dx + inner, alpha * 0.24 * blur),
                (dx + outer, alpha * 0.14 * blur),
            ];
            for (offset, tap_alpha) in taps {
                if tap_alpha > 0.005 {
                    out = out.child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(offset))
                            .whitespace_nowrap()
                            .opacity(tap_alpha.clamp(0.0, 1.0))
                            .text_color(color)
                            .child(label),
                    );
                }
            }
        }
        let core_alpha = if blur > 0.02 {
            alpha * (1.0 - 0.30 * blur)
        } else {
            alpha
        };
        out.child(
            div()
                .absolute()
                .top_0()
                .left(px(dx))
                .whitespace_nowrap()
                .opacity(core_alpha.clamp(0.0, 1.0))
                .text_color(color)
                .child(label),
        )
    }

    fn mode_swipe_metrics(t: f32, reduced: bool) -> (f32, f32, f32, f32, f32) {
        const MODE_SWIPE_DISTANCE: f32 = 14.0;
        let t = t.clamp(0.0, 1.0);
        let blur = if reduced {
            0.0
        } else {
            (std::f32::consts::PI * t).sin().max(0.0)
        };
        let out_dx = if reduced {
            0.0
        } else {
            -MODE_SWIPE_DISTANCE * t
        };
        let in_dx = if reduced {
            0.0
        } else {
            MODE_SWIPE_DISTANCE * (1.0 - t)
        };
        let out_alpha = (1.0 - t).powf(1.35).clamp(0.0, 1.0);
        let in_alpha = t.powf(0.85).clamp(0.0, 1.0);
        (out_dx, in_dx, blur, out_alpha, in_alpha)
    }

    fn render_mode_label(&self, theme: &HermesTheme, cx: &Context<Self>) -> Div {
        let Some((from_mode, to_mode, t, reduced)) = self.mode_text_transition(cx) else {
            return div().whitespace_nowrap().child(self.session_mode.label());
        };
        let (out_dx, in_dx, blur, out_alpha, in_alpha) = Self::mode_swipe_metrics(t, reduced);

        let mut layer_host = div()
            .relative()
            .flex()
            .items_center()
            .debug_selector(|| "composer_mode_transition".into())
            .child(
                div()
                    .whitespace_nowrap()
                    .opacity(0.0)
                    .child(to_mode.label()),
            );
        if out_alpha > 0.005 {
            layer_host = Self::render_blurred_swipe_text(
                layer_host,
                from_mode.label(),
                out_dx,
                out_alpha,
                blur,
                theme.mockup_text,
            );
        }
        if in_alpha > 0.005 {
            layer_host = Self::render_blurred_swipe_text(
                layer_host,
                to_mode.label(),
                in_dx,
                in_alpha,
                blur,
                theme.mockup_text,
            );
        }
        layer_host
    }

    fn connection_popup_keys(&self, cx: &Context<Self>) -> (motion::SpringKey, motion::SpringKey) {
        let owner = cx.entity().entity_id();
        (
            motion::SpringKey::new(owner, "connection_popup_spatial"),
            motion::SpringKey::new(owner, "connection_popup_opacity"),
        )
    }

    fn sync_connection_popup_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (spatial, opacity) = self.connection_popup_keys(cx);
        if self.connection_popup_visible {
            if !self.connection_popup_mounted {
                self.connection_popup_mounted = true;
                if !motion::MotionSystem::has(&*cx, spatial)
                    || (motion::MotionSystem::is_settled(&*cx, spatial)
                        && motion::MotionSystem::is_settled(&*cx, opacity))
                {
                    motion::MotionSystem::snap(window, cx, spatial, 0.0, motion::BOUNCY);
                    motion::MotionSystem::snap(window, cx, opacity, 0.0, motion::BOUNCY);
                }
            }
            motion::MotionSystem::set_target(window, cx, spatial, 1.0, motion::BOUNCY);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, 1.0, motion::BOUNCY);
        } else if self.connection_popup_mounted {
            motion::MotionSystem::set_target(window, cx, spatial, 0.0, motion::SMOOTH);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, 0.0, motion::SMOOTH);
            if motion::MotionSystem::is_settled(&*cx, spatial)
                && motion::MotionSystem::is_settled(&*cx, opacity)
            {
                motion::MotionSystem::remove(cx, spatial);
                motion::MotionSystem::remove(cx, opacity);
                self.connection_popup_mounted = false;
            }
        }
    }

    fn render_connection_popup(
        &self,
        theme: &HermesTheme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.connection_popup_mounted {
            return None;
        }
        let (spatial, opacity) = self.connection_popup_keys(cx);
        let spatial_progress = motion::MotionSystem::value(cx, spatial);
        let alpha = motion::MotionSystem::value(cx, opacity).clamp(0.0, 1.0);
        let top_offset = 8.0 - 24.0 * (1.0 - spatial_progress);

        let sidebar_width = self.effective_sidebar_width(window);
        let (sidebar_width_key, _) = self.sidebar_motion_keys(cx);
        let sidebar_progress = motion::MotionSystem::value(cx, sidebar_width_key).clamp(0.0, 1.0);
        let visible_sidebar = if self.shell.sidebar_collapsed && sidebar_progress <= 0.0 {
            0.0
        } else {
            sidebar_width * sidebar_progress
        };

        Some(
            div()
                .debug_selector(|| "connection_popup_layer".to_string())
                .absolute()
                .top(px(top_offset))
                .left(px(visible_sidebar))
                .right_0()
                .flex()
                .flex_row()
                .justify_center()
                .opacity(alpha)
                .child(
                    div()
                        .debug_selector(|| "connection_popup".to_string())
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded_full()
                        .bg(theme.mockup_surface)
                        .border_1()
                        .border_color(theme.mockup_border_strong)
                        .shadow_md()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .size(px(home::CONTINUE_DOT_SIZE))
                                .rounded_full()
                                .bg(theme.sage_fg()),
                        )
                        .child(
                            div()
                                .text_size(theme.font(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.mockup_text)
                                .whitespace_nowrap()
                                .child("Connected"),
                        ),
                )
                .into_any_element(),
        )
    }

    fn update_banner_keys(&self, cx: &Context<Self>) -> (motion::SpringKey, motion::SpringKey) {
        let owner = cx.entity().entity_id();
        (
            motion::SpringKey::new(owner, "update_banner_spatial"),
            motion::SpringKey::new(owner, "update_banner_opacity"),
        )
    }

    /// The update line the banner shows right now, honoring dismissal of
    /// optional notices (mandatory ones ignore dismissal).
    fn banner_visible_line(&self) -> Option<(String, bool)> {
        self.update_banner_line().filter(|(line, mandatory)| {
            *mandatory || self.update_banner_dismissed.as_deref() != Some(line.as_str())
        })
    }

    fn sync_update_banner_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (spatial, opacity) = self.update_banner_keys(cx);
        let current = self
            .banner_visible_line()
            .map(|(line, mandatory)| UpdateBannerVisual { line, mandatory });
        if let Some(visual) = current {
            if self.update_banner_visual.as_ref() != Some(&visual) {
                self.update_banner_visual = Some(visual);
                if !motion::MotionSystem::has(&*cx, spatial)
                    || (motion::MotionSystem::is_settled(&*cx, spatial)
                        && motion::MotionSystem::is_settled(&*cx, opacity))
                {
                    motion::MotionSystem::snap(window, cx, spatial, 0.0, motion::BOUNCY);
                    motion::MotionSystem::snap(window, cx, opacity, 0.0, motion::BOUNCY);
                }
            }
            motion::MotionSystem::set_target(window, cx, spatial, 1.0, motion::BOUNCY);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, 1.0, motion::BOUNCY);
        } else if self.update_banner_visual.is_some() {
            motion::MotionSystem::set_target(window, cx, spatial, 0.0, motion::BOUNCY);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, 0.0, motion::BOUNCY);
            if motion::MotionSystem::is_settled(&*cx, spatial)
                && motion::MotionSystem::is_settled(&*cx, opacity)
            {
                motion::MotionSystem::remove(cx, spatial);
                motion::MotionSystem::remove(cx, opacity);
                self.update_banner_visual = None;
            }
        }
    }

    /// Signed-update pill between the header and the feed (absent when up to
    /// date or signed out). Mandatory/incompatible plans use the deletion
    /// tint; eligible updates use the addition tint.
    fn render_update_banner(&self, theme: &HermesTheme, cx: &Context<Self>) -> Option<AnyElement> {
        let visual = self.update_banner_visual.as_ref()?;
        let (spatial, opacity) = self.update_banner_keys(cx);
        let rise = 10.0 * (1.0 - motion::MotionSystem::value(cx, spatial));
        let alpha = motion::MotionSystem::value(cx, opacity).clamp(0.0, 1.0);
        let (bg, fg) = if visual.mandatory {
            (theme.mockup_diff_del_bg, theme.rose_fg())
        } else {
            (theme.mockup_diff_add_bg, theme.mockup_diff_add_fg)
        };
        let channel_note = self
            .cloud_update
            .as_ref()
            .and_then(|plan| plan.channel.as_deref())
            .filter(|channel| *channel != "stable")
            .map(|channel| format!(" ({channel} channel)"))
            .unwrap_or_default();
        let message = if visual.mandatory {
            format!(
                "Update required — {}. Run `hex update`, then restart.{channel_note}",
                visual.line
            )
        } else {
            format!(
                "Update available — {}. Run `hex update` to apply.{channel_note}",
                visual.line
            )
        };
        let notes = self
            .cloud_update
            .as_ref()
            .and_then(|plan| plan.updates.as_ref())
            .map(|updates| {
                updates
                    .iter()
                    .filter_map(|item| item.release_notes.as_deref())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .filter(|notes| !notes.is_empty());
        let mut pill = div()
            .id("update_banner_pill")
            .rounded(px(8.0))
            .bg(bg)
            .px_3()
            .py(px(6.0))
            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
            .text_color(fg)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(div().flex_1().min_w_0().child(SharedString::from(message)))
            .child(
                div()
                    .id("update_banner_recheck")
                    .debug_selector(|| "update_banner_recheck".to_string())
                    .cursor_pointer()
                    .underline()
                    .hover(|style| style.text_color(theme.mockup_text_bright))
                    .tooltip(text_tooltip("Check the release channel again"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_cloud_update(cx);
                        cx.notify();
                    }))
                    .child("Check again"),
            );
        if !visual.mandatory {
            pill = pill.child(
                div()
                    .id("update_banner_dismiss")
                    .debug_selector(|| "update_banner_dismiss".to_string())
                    .cursor_pointer()
                    .underline()
                    .hover(|style| style.text_color(theme.mockup_text_bright))
                    .tooltip(text_tooltip("Hide this notice until a new version ships"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some((line, _)) = this.update_banner_line() {
                            this.update_banner_dismissed = Some(line);
                        }
                        cx.notify();
                    }))
                    .child("Dismiss"),
            );
        }
        if let Some(notes) = notes {
            pill = pill.tooltip(text_tooltip(notes));
        }
        Some(
            div()
                .mx(px(crate::ui::shell::HEADER_PADDING_X))
                .mt(px(6.0 + rise))
                .opacity(alpha)
                .child(pill)
                .into_any_element(),
        )
    }

    /// Syncs sidebar live state every frame: live-turn session ids drive the
    /// slot spinners and the running project dot; pending-approval session
    /// ids drive the "Review" chips (sidebar rows and the Home Continue list).
    fn sync_sidebar_live_state(&mut self) {
        let new_chat_hint = shortcuts::hint(&self.preferences, shortcuts::ShortcutId::NewChat);
        if self.shell.sidebar.new_chat_hint != new_chat_hint {
            self.shell.sidebar.new_chat_hint = new_chat_hint;
        }
        if self.shell.sidebar.running_sessions != self.running_turns {
            self.shell
                .sidebar
                .set_running_sessions(self.running_turns.clone());
        }
        let has_modal_approval = matches!(self.shell.active_modal, ActiveModal::Approval(_))
            || self
                .shell
                .modal_queue
                .iter()
                .any(|modal| matches!(modal, ActiveModal::Approval(_)));
        if !has_modal_approval {
            if !self.shell.sidebar.review_sessions.is_empty() {
                self.shell.sidebar.set_review_sessions(HashSet::new());
            }
        } else {
            let mut review: HashSet<String> = HashSet::new();
            if let ActiveModal::Approval(modal) = &self.shell.active_modal {
                if let Some(sid) = &modal.session_id {
                    review.insert(sid.clone());
                }
            }
            for modal in &self.shell.modal_queue {
                if let ActiveModal::Approval(modal) = modal {
                    if let Some(sid) = &modal.session_id {
                        review.insert(sid.clone());
                    }
                }
            }
            if self.shell.sidebar.review_sessions != review {
                self.shell.sidebar.set_review_sessions(review);
            }
        }
        self.shell.sidebar.agent_picker_open =
            matches!(self.shell.active_modal, ActiveModal::AgentPicker(_));
    }

    fn clamp_sidebar_width(width: f32, viewport_width: f32) -> f32 {
        let max_for_viewport = crate::ui::sidebar::SIDEBAR_MAX_WIDTH
            .min((viewport_width - 600.0).max(crate::ui::sidebar::SIDEBAR_MIN_WIDTH));
        width.clamp(crate::ui::sidebar::SIDEBAR_MIN_WIDTH, max_for_viewport)
    }

    fn effective_sidebar_width(&self, window: &Window) -> f32 {
        if !self.shell.sidebar.is_chats_mode() {
            return crate::ui::sidebar::SIDEBAR_RAIL_WIDTH;
        }
        let viewport_w = f32::from(window.viewport_size().width);
        if let Some(custom) = self.sidebar_width_override {
            Self::clamp_sidebar_width(custom, viewport_w)
        } else if viewport_w < crate::ui::sidebar::SIDEBAR_COMPACT_BREAKPOINT {
            crate::ui::sidebar::SIDEBAR_COMPACT_WIDTH
        } else {
            SIDEBAR_WIDTH
        }
    }

    fn finish_sidebar_resize(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.sidebar_resize_drag.take().is_none() {
            return;
        }
        let clamped = self
            .sidebar_width_override
            .map(|w| Self::clamp_sidebar_width(w, f32::from(window.viewport_size().width)));
        self.sidebar_width_override = clamped;
        self.preferences.sidebar_width = clamped.map(|w| w.round() as u32);
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save resized sidebar width: {error}");
        }
        cx.notify();
    }

    fn sidebar_motion_keys(&self, cx: &Context<Self>) -> (motion::SpringKey, motion::SpringKey) {
        let owner = cx.entity().entity_id();
        (
            motion::SpringKey::new(owner, "sidebar_width"),
            motion::SpringKey::new(owner, "sidebar_opacity"),
        )
    }

    fn tab_strip_motion_key(&self, cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity().entity_id(), "tab_strip_visibility")
    }

    fn sync_tab_strip_motion(&self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.tab_strip_motion_key(cx);
        let visible = self.tabs.len() > 1 && !self.show_tab_overview;
        let target = f32::from(visible);
        if !motion::MotionSystem::has(&*cx, key) {
            motion::MotionSystem::snap(window, cx, key, target, motion::SNAPPY);
        } else {
            motion::MotionSystem::set_target(window, cx, key, target, motion::SNAPPY);
        }
    }

    fn sync_sidebar_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (width, opacity) = self.sidebar_motion_keys(cx);
        let target = f32::from(!self.shell.sidebar_collapsed);
        if !motion::MotionSystem::has(&*cx, width) {
            motion::MotionSystem::snap(window, cx, width, target, motion::SMOOTH);
            motion::MotionSystem::snap(window, cx, opacity, target, motion::SMOOTH);
        } else {
            motion::MotionSystem::set_target(window, cx, width, target, motion::SMOOTH);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, target, motion::SMOOTH);
        }
        self.sync_sidebar_search_motion(window, cx);
    }

    fn sync_sidebar_folder_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use std::hash::{Hash, Hasher};

        let owner = cx.entity().entity_id();
        let mut sync_one = |key: &str, target: f32| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut hasher);
            let spring = motion::SpringKey::for_slot(owner, "sidebar_folder", hasher.finish());

            let cached = self.shell.sidebar.folder_open_progress.get(key).copied();
            if cached == Some(target) && motion::MotionSystem::is_settled(&*cx, spring) {
                return;
            }
            if !motion::MotionSystem::has(&*cx, spring) {
                motion::MotionSystem::snap(window, cx, spring, target, motion::SNAPPY);
            } else {
                motion::MotionSystem::set_target(window, cx, spring, target, motion::SNAPPY);
            }
            let progress = motion::MotionSystem::value(cx, spring).clamp(0.0, 1.0);
            if cached != Some(progress) {
                self.shell
                    .sidebar
                    .folder_open_progress
                    .insert(key.to_string(), progress);
            }
        };

        if !self.shell.sidebar.projects.is_empty() {
            for project in &self.shell.sidebar.projects {
                let target = f32::from(
                    !self
                        .shell
                        .sidebar
                        .collapsed_projects
                        .contains(&project.path),
                );
                sync_one(&project.path, target);
            }
        } else if self.shell.sidebar.has_active_project {
            let target = f32::from(!self.shell.sidebar.projects_collapsed);
            sync_one("__active__", target);
        }
    }

    fn clamp_right_sidebar_width(width: f32, viewport_width: f32) -> f32 {
        let max_for_viewport = crate::ui::RIGHT_SIDEBAR_MAX_WIDTH
            .min((viewport_width - 560.0).max(crate::ui::RIGHT_SIDEBAR_MIN_WIDTH));
        width.clamp(crate::ui::RIGHT_SIDEBAR_MIN_WIDTH, max_for_viewport)
    }

    fn effective_right_sidebar_width(&self, window: &Window) -> f32 {
        let viewport_w = f32::from(window.viewport_size().width);
        if let Some(custom) = self.right_sidebar_width_override {
            Self::clamp_right_sidebar_width(custom, viewport_w)
        } else {
            crate::ui::RIGHT_SIDEBAR_WIDTH
        }
    }

    fn finish_right_sidebar_resize(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.right_sidebar_resize_drag.take().is_none() {
            return;
        }
        let clamped = self
            .right_sidebar_width_override
            .map(|w| Self::clamp_right_sidebar_width(w, f32::from(window.viewport_size().width)));
        self.right_sidebar_width_override = clamped;
        self.preferences.right_sidebar_width = clamped.map(|w| w.round() as u32);
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save resized right sidebar width: {error}");
        }
        cx.notify();
    }

    fn right_sidebar_motion_keys(
        &self,
        cx: &Context<Self>,
    ) -> (motion::SpringKey, motion::SpringKey) {
        let owner = cx.entity().entity_id();
        (
            motion::SpringKey::new(owner, "right_sidebar_width"),
            motion::SpringKey::new(owner, "right_sidebar_opacity"),
        )
    }

    fn sync_right_sidebar_data(&mut self) {
        let sid = self.shell.active_session_id.clone();
        let feed_rev = self.shell.feed.revision();
        let is_cloud = self.shell.sidebar.active_project_is_cloud();
        let branch = self.shell.sidebar.git_branch.clone();
        let diff_stats = self.git_diff_stats;
        let subagent_ver = self.right_sidebar_subagent_version;
        let processes_rev = self.sidebar_processes_rev;
        let context_rev = self.context_usage_rev;
        let key = (
            sid.clone(),
            feed_rev,
            is_cloud,
            branch.clone(),
            diff_stats,
            subagent_ver,
            processes_rev,
            context_rev,
        );
        if self.right_sidebar_cache_key.as_ref() == Some(&key) {
            return;
        }
        let acp_subagents = sid
            .as_deref()
            .and_then(|id| self.session_subagents.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let has_env = self.shell.sidebar.has_active_project || sid.is_some();
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        self.right_sidebar_data = crate::ui::RightSidebarData::extract(
            &self.shell.feed,
            has_env,
            is_cloud,
            &branch,
            diff_stats,
            acp_subagents,
            now_epoch,
        );
        self.right_sidebar_data.processes = self.sidebar_processes.clone();
        self.right_sidebar_data.worktrees = self
            .worktrees
            .iter()
            .map(|worktree| crate::ui::right_sidebar::RightWorktreeInfo {
                is_current: worktree.is_current(&self.workspace),
                branch: worktree.display_branch().to_string(),
                path: worktree.path.clone(),
            })
            .collect();
        self.right_sidebar_data.context = self
            .context_usage
            .as_ref()
            .filter(|(usage_session, _)| sid.as_deref() == Some(usage_session.as_str()))
            .map(|(_, info)| info.clone());
        self.right_sidebar_cache_key = Some(key);
    }

    fn sync_right_sidebar_motion(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (width, opacity) = self.right_sidebar_motion_keys(cx);
        let wide_enough =
            f32::from(window.viewport_size().width) >= crate::ui::RIGHT_SIDEBAR_BREAKPOINT_WIDTH;
        let visible = !self.show_home
            && !self.show_extensions
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_tasks
            && !self.show_tab_overview
            && (wide_enough || self.right_sidebar_force_open)
            && self.is_right_sidebar_visible();
        let target = f32::from(visible);
        if !motion::MotionSystem::has(&*cx, width) {
            motion::MotionSystem::snap(window, cx, width, target, motion::SMOOTH);
            motion::MotionSystem::snap(window, cx, opacity, target, motion::SMOOTH);
        } else {
            motion::MotionSystem::set_target(window, cx, width, target, motion::SMOOTH);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, target, motion::SMOOTH);
        }
    }

    fn render_right_sidebar_slot(
        &self,
        theme: &HermesTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Option<Div>, Option<Stateful<Div>>) {
        let right_sidebar_width = self.effective_right_sidebar_width(window);
        let (right_width_key, right_opacity_key) = self.right_sidebar_motion_keys(cx);
        let right_progress = motion::MotionSystem::value(cx, right_width_key).clamp(0.0, 1.0);
        let right_alpha = motion::MotionSystem::value(cx, right_opacity_key).clamp(0.0, 1.0);
        let visible_right_sidebar = right_sidebar_width * right_progress;
        let show_right_rail = !self.show_extensions
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_tasks
            && !self.show_tab_overview
            && !self.show_home
            && (self.is_right_sidebar_visible() || right_progress > 0.0 || right_alpha > 0.0);
        if !show_right_rail {
            return (None, None);
        }
        let right_handlers = self.right_sidebar_handlers(cx);
        let rail = div()
            .debug_selector(|| "animated_right_sidebar".to_string())
            .w(px(visible_right_sidebar))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .opacity(right_alpha)
            .child(self.right_sidebar.render_with_width(
                theme,
                &self.right_sidebar_data,
                &right_handlers,
                right_sidebar_width,
            ));

        let handle = if self.is_right_sidebar_visible() && right_progress > 0.9 {
            let dragging = self.right_sidebar_resize_drag.is_some();
            let active_divider = theme.mockup_accent_border;
            Some(
                div()
                    .id("right_sidebar_resize_handle")
                    .debug_selector(|| "right_sidebar_resize_handle".to_string())
                    .absolute()
                    .top(px(crate::ui::shell::HEADER_HEIGHT))
                    .bottom_0()
                    .right(px((visible_right_sidebar - 4.0).max(0.0)))
                    .w(px(8.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if event.click_count >= 2 {
                                this.right_sidebar_width_override = None;
                                this.preferences.right_sidebar_width = None;
                                let _ = this.save_desktop_preferences();
                                this.right_sidebar_resize_drag = None;
                            } else {
                                let start_width = this.effective_right_sidebar_width(window);
                                this.right_sidebar_resize_drag =
                                    Some((f32::from(event.position.x), start_width));
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w(px(2.0))
                            .h_full()
                            .when(dragging, |line| line.bg(active_divider))
                            .hover(move |s| s.bg(active_divider)),
                    ),
            )
        } else {
            None
        };

        (Some(rail), handle)
    }

    fn right_sidebar_handlers(&self, cx: &mut Context<Self>) -> crate::ui::RightSidebarHandlers {
        let weak = cx.entity().downgrade();
        let weak_section = weak.clone();
        let ws = self.workspace.clone();
        crate::ui::RightSidebarHandlers {
            on_open_url: Some(Rc::new(|url, _window, cx| {
                cx.open_url(url);
            })),
            on_open_path: {
                let weak_open = weak.clone();
                Some(Rc::new(move |raw_path, _window, cx| {
                    let p = std::path::Path::new(raw_path);
                    let resolved = if p.is_absolute() {
                        p.to_path_buf()
                    } else {
                        ws.join(p)
                    };
                    if resolved.exists() {
                        if let Err(err) = crate::platform::open_path(&resolved) {
                            let _ = weak_open.update(cx, |this, cx| {
                                this.show_toast_error(format!("Could not open file: {err}"), cx);
                            });
                        }
                    }
                }))
            },
            on_toggle_section: Some(Rc::new(move |section, _window, cx| {
                weak_section
                    .update(cx, |this, cx| {
                        this.right_sidebar.toggle_section_expanded(section);
                        cx.notify();
                    })
                    .ok();
            })),
            on_select_subagent: None,
            on_select_process: {
                let weak_process = weak.clone();
                Some(Rc::new(move |id, _window, cx| {
                    weak_process
                        .update(cx, |this, cx| {
                            this.open_processes_modal_selected(id.to_string(), cx);
                        })
                        .ok();
                }))
            },
            on_review_changes: {
                let weak_review = weak.clone();
                Some(Rc::new(move |_window, cx| {
                    weak_review
                        .update(cx, |this, cx| this.open_changes_modal(cx))
                        .ok();
                }))
            },
            on_select_worktree: {
                let weak_worktree = weak.clone();
                Some(Rc::new(move |path, _window, cx| {
                    weak_worktree
                        .update(cx, |this, cx| this.switch_project(path.to_string(), cx))
                        .ok();
                }))
            },
            on_manage_worktrees: {
                let weak_manage = weak.clone();
                Some(Rc::new(move |_window, cx| {
                    weak_manage
                        .update(cx, |this, cx| this.open_worktrees_modal(cx))
                        .ok();
                }))
            },
        }
    }
}

fn parse_git_numstat_totals(stdout: &[u8]) -> (usize, usize) {
    let mut additions = 0usize;
    let mut deletions = 0usize;
    for line in String::from_utf8_lossy(stdout).lines() {
        let mut parts = line.split('\t');
        let Some(add_str) = parts.next() else {
            continue;
        };
        let Some(del_str) = parts.next() else {
            continue;
        };
        if let Ok(a) = add_str.trim().parse::<usize>() {
            additions = additions.saturating_add(a);
        }
        if let Ok(d) = del_str.trim().parse::<usize>() {
            deletions = deletions.saturating_add(d);
        }
    }
    (additions, deletions)
}

/// Mirrors a runtime process into a compact rail row. Commands are flattened
/// so multi-line shell snippets still occupy one truncated line.
fn sidebar_process_entry(entry: &ProcessEntry) -> RightProcessEntry {
    RightProcessEntry {
        id: entry.id.clone(),
        command: entry
            .command
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
        status: match entry.state {
            ProcessState::Running => RightProcessStatus::Running,
            ProcessState::Completed => RightProcessStatus::Completed,
            ProcessState::Failed => RightProcessStatus::Failed,
            ProcessState::Killed => RightProcessStatus::Killed,
        },
    }
}

fn compute_git_diff_stats(ws: &std::path::Path) -> (usize, usize) {
    let unstaged = std::process::Command::new("git")
        .args(["diff", "--numstat"])
        .current_dir(ws)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_git_numstat_totals(&o.stdout))
        .unwrap_or((0, 0));
    let staged = std::process::Command::new("git")
        .args(["diff", "--cached", "--numstat"])
        .current_dir(ws)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_git_numstat_totals(&o.stdout))
        .unwrap_or((0, 0));
    (
        unstaged.0.saturating_add(staged.0),
        unstaged.1.saturating_add(staged.1),
    )
}

impl ChatView {
    /// Surfaces a startup warning (such as corrupt-preferences recovery) both
    /// as an error toast and as a persistent feed notice.
    pub(super) fn show_startup_notice(&mut self, notice: String, cx: &mut Context<Self>) {
        self.shell.feed.add_system_notice(notice.clone());
        self.show_toast_error(notice, cx);
    }

    /// Title shown in Mission Control, the window switcher, and the title bar.
    /// Prefers the active session title, then the active project, then the app name.
    fn native_window_title(&self) -> String {
        let session_title = match self.tabs.get(self.active_tab_index) {
            Some(BrowserTab::Session { session_id }) if !self.show_home => self
                .shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .find(|session| &session.id == session_id)
                .map(|session| session.title.trim().to_string())
                .filter(|title| !title.is_empty()),
            _ => None,
        };
        let project_name = self
            .shell
            .sidebar
            .active_project_path
            .as_deref()
            .and_then(|path| {
                self.shell
                    .sidebar
                    .projects
                    .iter()
                    .find(|project| project.path == path)
            })
            .map(|project| project.name.clone())
            .filter(|name| !name.trim().is_empty());
        match (session_title, project_name) {
            (Some(title), Some(project)) => format!("{title} — {project}"),
            (Some(title), None) => title,
            (None, Some(project)) => format!("{project} — HEX Desktop"),
            (None, None) => "HEX Desktop".to_string(),
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_close_window {
            self.pending_close_window = false;
            window.remove_window();
        }
        let native_title = self.native_window_title();
        if self.last_window_title.as_deref() != Some(native_title.as_str()) {
            window.set_window_title(&native_title);
            self.last_window_title = Some(native_title);
        }
        let wb = window.bounds();
        let current_saved_bounds = crate::preferences::SavedWindowBounds {
            x: f32::from(wb.origin.x).round() as i32,
            y: f32::from(wb.origin.y).round() as i32,
            width: f32::from(wb.size.width).round().max(1.0) as u32,
            height: f32::from(wb.size.height).round().max(1.0) as u32,
        };
        let bounds_changed = self
            .preferences
            .window_bounds
            .map(|prev| {
                (prev.x - current_saved_bounds.x).abs() >= 2
                    || (prev.y - current_saved_bounds.y).abs() >= 2
                    || prev.width.abs_diff(current_saved_bounds.width) >= 2
                    || prev.height.abs_diff(current_saved_bounds.height) >= 2
            })
            .unwrap_or(true);
        if bounds_changed && self.persist_preferences {
            self.preferences.window_bounds = Some(current_saved_bounds);
            let _ = self.save_desktop_preferences();
        }
        self.sync_nav_history();
        let was_active = self.window_is_active;
        self.update_window_activation(window.is_window_active());
        if self.window_is_active && !was_active {
            // The OS reduce-motion switch may have flipped while we were in
            // the background; re-read it so "follow system" stays live.
            let policy = self.preferences.motion.policy(motion::reduced_motion());
            cx.defer(move |cx| motion::MotionSystem::set_policy(cx, policy));
        }
        // Phase 3: badge + bell reflect the live approval queue every frame
        // (active modal + queued approval modals).
        {
            let pending = self.pending_approval_count();
            self.shell
                .sidebar
                .set_pending_approvals(pending, self.preferences.approval_badges);
            self.sync_dock_badge();
        }
        self.sync_sidebar_live_state();
        self.sync_sidebar_motion(window, cx);
        self.sync_tab_strip_motion(window, cx);
        self.sync_sidebar_folder_motion(window, cx);
        self.sync_right_sidebar_data();
        self.ensure_sidebar_process_poll(cx);
        self.sync_right_sidebar_motion(window, cx);
        self.sync_connection_popup_motion(window, cx);
        self.sync_update_banner_motion(window, cx);
        self.sync_mode_glow_motion(window, cx);
        self.sync_mode_text_motion(window, cx);
        self.sync_home_dock_retract_motion(window, cx);
        self.sync_todo_stack_motion(window, cx);
        self.sync_feed_scroll_motion(cx);
        self.sync_home_transition(window, cx);
        if self.show_home {
            self.pending_session_transition = None;
        } else {
            self.sync_session_transition(window, cx);
        }
        self.sync_approval_motion(window, cx);
        let theme = self.sync_harness_transition_motion(window, cx);
        let sidebar_handlers = self.cached_sidebar_handlers.clone();

        let mut root = div()
            .relative()
            .size_full()
            .font_family(theme.font_sans()[0].clone())
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.mockup_sidebar)
            .key_context("ChatView")
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_cycle_session_mode))
            .on_action(cx.listener(Self::on_new_chat))
            .on_action(cx.listener(Self::on_new_tab))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(Self::on_reopen_closed_tab))
            .on_action(cx.listener(Self::on_select_tab_1))
            .on_action(cx.listener(Self::on_select_tab_2))
            .on_action(cx.listener(Self::on_select_tab_3))
            .on_action(cx.listener(Self::on_select_tab_4))
            .on_action(cx.listener(Self::on_select_tab_5))
            .on_action(cx.listener(Self::on_select_tab_6))
            .on_action(cx.listener(Self::on_select_tab_7))
            .on_action(cx.listener(Self::on_select_tab_8))
            .on_action(cx.listener(Self::on_select_tab_9))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_open_quick_ask))
            .on_action(cx.listener(Self::on_new_window))
            .on_action(cx.listener(Self::on_close_window))
            .on_action(cx.listener(Self::on_quit))
            .on_action(cx.listener(Self::on_about))
            .on_action(cx.listener(Self::on_show_shortcuts))
            .on_action(cx.listener(Self::on_check_for_updates))
            .on_action(cx.listener(Self::on_reveal_logs))
            .on_action(cx.listener(Self::on_open_documentation))
            .on_action(cx.listener(Self::on_report_issue))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_toggle_palette))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_navigate_back))
            .on_action(cx.listener(Self::on_navigate_forward))
            .on_action(cx.listener(Self::on_toggle_right_sidebar))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_find_in_conversation))
            .on_action(cx.listener(Self::on_quote_selection))
            .on_action(cx.listener(Self::on_review_changes))
            .on_action(cx.listener(Self::on_toggle_workbench))
            .on_action(cx.listener(Self::on_open_checkpoints))
            .on_action(cx.listener(Self::on_open_processes))
            .on_action(cx.listener(Self::on_cancel_or_dismiss))
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_cut))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_select_all))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some((start_x, start_width)) = this.sidebar_resize_drag {
                    let delta = f32::from(event.position.x) - start_x;
                    let next = Self::clamp_sidebar_width(
                        start_width + delta,
                        f32::from(window.viewport_size().width),
                    );
                    this.sidebar_width_override = Some(next);
                    cx.notify();
                } else if let Some((start_x, start_width)) = this.right_sidebar_resize_drag {
                    let delta = start_x - f32::from(event.position.x);
                    let next = Self::clamp_right_sidebar_width(
                        start_width + delta,
                        f32::from(window.viewport_size().width),
                    );
                    this.right_sidebar_width_override = Some(next);
                    cx.notify();
                } else if cx
                    .try_global::<crate::ui::TextSelectionGlobal>()
                    .is_some_and(|g| g.is_dragging())
                {
                    if let Some(vp) = this.feed_viewport_bounds.get() {
                        let edge = px(28.0);
                        if event.position.y < vp.top() + edge {
                            this.feed_list.scroll_by(px(-18.0));
                        } else if event.position.y > vp.bottom() - edge {
                            this.feed_list.scroll_by(px(18.0));
                        }
                    }
                    cx.global_mut::<crate::ui::TextSelectionGlobal>()
                        .drag_at(event.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.finish_sidebar_resize(window, cx);
                    this.finish_right_sidebar_resize(window, cx);
                    this.finish_effort_drag(Some(f32::from(event.position.x)), cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.finish_sidebar_resize(window, cx);
                    this.finish_right_sidebar_resize(window, cx);
                    this.finish_effort_drag(None, cx);
                }),
            )
            .group("chat_drop_zone")
            .drag_over::<ExternalPaths>(|style, _, _, _| style)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.stage_dropped_attachments(paths.paths(), window, cx);
            }));

        let sidebar_width = self.effective_sidebar_width(window);
        let drawer_width = (sidebar_width - crate::ui::sidebar::SIDEBAR_RAIL_WIDTH).max(0.0);
        let (sidebar_width_key, sidebar_opacity) = self.sidebar_motion_keys(cx);
        let sidebar_progress = motion::MotionSystem::value(cx, sidebar_width_key).clamp(0.0, 1.0);
        let sidebar_alpha = motion::MotionSystem::value(cx, sidebar_opacity).clamp(0.0, 1.0);
        let drawer_visible = if self.shell.sidebar.is_chats_mode() {
            sidebar_progress
        } else {
            0.0
        };
        let visible_sidebar =
            crate::ui::sidebar::SIDEBAR_RAIL_WIDTH + drawer_width * drawer_visible;
        // The chat stays a card whenever something sits beside it: the left
        // navigation drawer or the right workbench panel.
        let workbench_progress = motion::MotionSystem::value_or(
            cx,
            self.workbench_panel_key(cx),
            f32::from(self.workbench.open),
        )
        .clamp(0.0, 1.0);
        let card_presence = drawer_visible.max(workbench_progress);
        let shell_bg = gpui::Hsla::from(theme.mockup_canvas)
            .blend(gpui::Hsla::from(theme.mockup_sidebar).opacity(card_presence));

        let mut workspace_row = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .bg(shell_bg);

        let rail_divider_alpha = (1.0 - card_presence) * 0.08;
        workspace_row = workspace_row.child(
            div()
                .debug_selector(|| "persistent_icon_rail".to_string())
                .w(px(crate::ui::sidebar::SIDEBAR_RAIL_WIDTH))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .border_r_1()
                        .border_color(
                            gpui::Hsla::from(theme.mockup_text).opacity(rail_divider_alpha),
                        )
                        .child(self.shell.sidebar.render_rail(&theme, &sidebar_handlers)),
                ),
        );

        let show_drawer = self.shell.sidebar.is_chats_mode()
            && (!self.shell.sidebar_collapsed || sidebar_progress > 0.0 || sidebar_alpha > 0.0);
        if show_drawer {
            workspace_row = workspace_row.child(
                div()
                    .debug_selector(|| "animated_sidebar".to_string())
                    .w(px(drawer_width * sidebar_progress))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .opacity(sidebar_alpha)
                    .child(div().flex_1().min_h_0().w_full().overflow_hidden().child(
                        self.shell.sidebar.render_drawer_with_width(
                            &theme,
                            &sidebar_handlers,
                            drawer_width,
                            motion::MotionSystem::is_reduced(cx) || !self.window_is_active,
                        ),
                    )),
            );
        }

        // Opening a modal moves focus into it; closing returns focus to the
        // composer. Background activity never steals focus.
        let modal_open = self.shell.active_modal.is_open();
        self.shell.sidebar.settings_open =
            matches!(self.shell.active_modal, ActiveModal::Settings(_));
        if modal_open != self.last_modal_open {
            self.clear_modal_history();
        }
        if modal_open {
            if !self.last_modal_open {
                self.modal_return_focus = window.focused(cx);
                self.context_menu = None;
                self.modal_focus_ring = match &self.shell.active_modal {
                    ActiveModal::ConfirmClose(_) => vec![
                        self.modal_close_focus_handle.clone(),
                        self.modal_primary_focus_handle.clone(),
                    ],
                    ActiveModal::Settings(_) => vec![
                        self.modal_focus_handle.clone(),
                        self.modal_close_focus_handle.clone(),
                    ],
                    ActiveModal::QuickAsk(_) => vec![
                        self.modal_focus_handle.clone(),
                        self.modal_close_focus_handle.clone(),
                    ],
                    _ => vec![
                        self.modal_focus_handle.clone(),
                        self.modal_close_focus_handle.clone(),
                        self.modal_primary_focus_handle.clone(),
                    ],
                };
                self.modal_focus_handle.focus(window);
            } else if !self.modal_focus_handle.is_focused(window) {
                // Contain Tab/focus drift within the modal focus ring.
                self.modal_focus_handle.focus(window);
            }
        } else if self.last_modal_open {
            self.modal_focus_ring.clear();
            if let Some(previous) = self.modal_return_focus.take() {
                previous.focus(window);
            } else {
                self.focus_handle.focus(window);
            }
        } else if !self.focus_handle.is_focused(window)
            && !self.workbench_focus_handle.is_focused(window)
            && self.should_restore_composer_focus()
        {
            self.focus_handle.focus(window);
        }
        self.last_modal_open = modal_open;

        let card_inset = f32::from(theme.space(crate::theme::SpaceTokens::MD)) * card_presence;
        let card_radius = crate::theme::RadiusTokens::CARD * card_presence;
        let card_border_alpha = 0.055 * card_presence;
        // While the tab strip shows an active tab, that tab is the card's top:
        // the card butts against the titlebar with no top gap or top border.
        let tab_merges_card = self.tabs.len() > 1
            && !self.show_tab_overview
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_extensions
            && !self.show_tasks;
        let card_border = gpui::Hsla::from(theme.mockup_text).opacity(card_border_alpha);
        let mut main_surface = div()
            .debug_selector(|| "main_surface_card".to_string())
            .relative()
            .size_full()
            .rounded(px(card_radius))
            .when(card_presence > 0.01 && !tab_merges_card, |card| {
                card.border_1()
                    .border_color(card_border)
                    .shadow(crate::theme::ElevationTokens::dock_shadow(&theme))
            })
            .when(card_presence > 0.01 && tab_merges_card, |card| {
                card.border_l_1()
                    .border_r_1()
                    .border_b_1()
                    .border_color(card_border)
                    .shadow(crate::theme::ElevationTokens::dock_shadow(&theme))
            })
            .bg(theme.mockup_canvas)
            .flex()
            .flex_col()
            .overflow_hidden();

        let mut main_body = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden();

        if self.show_tab_overview {
            main_body = main_body.child(self.render_tab_overview(&theme, cx));
        } else if self.show_extensions {
            main_body = main_body.child(self.render_extensions(&theme, window, cx));
        } else if self.show_tasks {
            main_body = main_body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .h_full()
                    .track_focus(&self.focus_handle)
                    .child(self.render_tasks(&theme, cx)),
            );
        } else if self.show_teams {
            main_body = main_body.child(self.render_teams(&theme, cx));
        } else if self.show_notebooks {
            main_body = main_body.child(self.render_notebooks(&theme, window, cx));
        } else if let Some(dir) = self.home_transition_dir {
            main_body = main_body.child(self.render_home_transition_stage(dir, &theme, window, cx));
        } else if self.show_home {
            main_body = main_body.child(self.render_home(&theme, window, cx));
        } else {
            main_body = main_body.child(self.render_main_pane(&theme, window, cx));
        }

        main_body = main_body.children(self.render_docked_changes_panel(&theme, window, cx));
        // The workbench replaces the context rail while it is open.
        let mut right_resize_handle = None;
        if !self.workbench.open {
            let (right_rail, handle) = self.render_right_sidebar_slot(&theme, window, cx);
            if let Some(rail) = right_rail {
                main_body = main_body.child(rail);
            }
            right_resize_handle = handle;
        }

        main_surface = main_surface
            .child(main_body)
            .children(tabs::rounded_corner_masks(card_radius, shell_bg));

        let card_frame = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .min_h_0()
            // No top inset: the titlebar already spaces the card, and the card's
            // top must not jump when the tab strip appears or merges into it.
            .pr(px(card_inset))
            .pb(px(card_inset))
            .child(main_surface);

        workspace_row = workspace_row.when(!self.workbench.covers_chat(), |r| r.child(card_frame));
        workspace_row = workspace_row.children(self.render_workbench_panel(
            &theme,
            shell_bg,
            visible_sidebar,
            window,
            cx,
        ));

        root = root.child(
            self.render_app_titlebar(&theme, drawer_visible, visible_sidebar, shell_bg, cx)
                .bg(shell_bg),
        );
        root = root.child(workspace_row);
        if let Some(handle) = right_resize_handle {
            root = root.child(handle);
        }
        if !self.shell.sidebar_collapsed
            && sidebar_progress > 0.9
            && self.shell.sidebar.is_chats_mode()
        {
            let dragging = self.sidebar_resize_drag.is_some();
            let active_divider = theme.mockup_accent_border;
            root = root.child(
                div()
                    .id("sidebar_resize_handle")
                    .debug_selector(|| "sidebar_resize_handle".to_string())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px((visible_sidebar - 4.0).max(0.0)))
                    .w(px(8.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .flex()
                    .justify_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, window, cx| {
                            if event.click_count >= 2 {
                                this.sidebar_width_override = None;
                                this.preferences.sidebar_width = None;
                                let _ = this.save_desktop_preferences();
                                this.sidebar_resize_drag = None;
                            } else {
                                let start_width = this.effective_sidebar_width(window);
                                this.sidebar_resize_drag =
                                    Some((f32::from(event.position.x), start_width));
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .w(px(2.0))
                            .h_full()
                            .when(dragging, |line| line.bg(active_divider))
                            .hover(move |s| s.bg(active_divider)),
                    ),
            );
        }
        if let Some(popup) = self.render_connection_popup(&theme, window, cx) {
            root = root.child(popup);
        }
        if let Some(modal) = self.render_modal_layer(&theme, window, cx) {
            root = root.child(modal);
        }
        root = root.child(
            div()
                .debug_selector(|| "file_drop_overlay".to_string())
                .absolute()
                .inset_0()
                .p(px(18.0))
                .bg(gpui::Hsla::from(theme.mockup_canvas).opacity(0.76))
                .flex()
                .items_center()
                .justify_center()
                .invisible()
                .group_drag_over::<ExternalPaths>("chat_drop_zone", |s| s.visible())
                .child(
                    div()
                        .size_full()
                        .rounded(px(16.0))
                        .border_2()
                        .border_dashed()
                        .border_color(theme.accent_blue())
                        .bg(gpui::Hsla::from(theme.accent_blue()).opacity(0.08))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(6.0))
                        .child(crate::ui::icon_svg("files", 24.0).text_color(theme.accent_blue()))
                        .child(
                            div()
                                .text_size(theme.font(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .child("Drop to attach"),
                        )
                        .child(
                            div()
                                .text_size(theme.font(12.5))
                                .text_color(theme.mockup_text_muted)
                                .child("Files up to 50 MiB • duplicates skipped automatically"),
                        ),
                ),
        );
        if let Some(menu) = self.context_menu.clone() {
            let vp = window.viewport_size();
            let menu_w = px(188.0);
            let menu_h = px(menu.items.len() as f32 * 30.0 + 10.0);
            let left = menu
                .position
                .x
                .min((vp.width - menu_w - px(8.0)).max(px(8.0)));
            let top = menu
                .position
                .y
                .min((vp.height - menu_h - px(8.0)).max(px(8.0)));
            let mut panel = div()
                .id("context_menu_panel")
                .debug_selector(|| "context_menu_panel".to_string())
                .absolute()
                .left(left)
                .top(top)
                .w(menu_w)
                .p(px(5.0))
                .rounded(px(10.0))
                .bg(theme.mockup_surface)
                .border_1()
                .border_color(theme.mockup_border_strong)
                .shadow(crate::theme::ElevationTokens::popover_shadow(&theme))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
            for (ix, item) in menu.items.into_iter().enumerate() {
                let row_id = SharedString::from(format!("context_menu_item_{ix}"));
                let mut btn = div()
                    .id(row_id)
                    .w_full()
                    .h(px(28.0))
                    .px(px(9.0))
                    .rounded(px(6.0))
                    .flex()
                    .items_center()
                    .text_size(theme.font(12.5))
                    .text_color(if item.enabled {
                        theme.mockup_text
                    } else {
                        theme.mockup_text_dim
                    })
                    .child(item.label);
                if item.enabled {
                    let handler = item.handler;
                    btn = btn
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme.mockup_row_hover)
                                .text_color(theme.mockup_text_bright)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.context_menu = None;
                            handler(this, window, cx);
                        }));
                }
                panel = panel.child(btn);
            }
            root = root.child(
                div()
                    .id("context_menu_backdrop")
                    .debug_selector(|| "context_menu_backdrop".to_string())
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            cx.notify();
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            cx.notify();
                        }),
                    )
                    .child(panel),
            );
        }
        if let Some(toast) = self.toast_message.clone() {
            let severity =
                self.toast_active
                    .as_ref()
                    .map(|t| t.severity)
                    .unwrap_or(if self.toast_is_error {
                        ToastSeverity::Error
                    } else {
                        ToastSeverity::Success
                    });
            let (icon, icon_color, border_color) = match severity {
                ToastSeverity::Error => ("x", theme.rose_fg(), theme.rose_fg()),
                ToastSeverity::Success => ("check", theme.sage_fg(), theme.mockup_border_strong),
                ToastSeverity::Info => ("check", theme.accent_blue(), theme.mockup_border_strong),
            };
            let action = self.toast_active.as_ref().and_then(|t| t.action.clone());
            let mut card = div()
                .id("toast_banner")
                .debug_selector(|| "toast_banner".to_string())
                .absolute()
                .bottom(px(20.0))
                .right(px(20.0 + self.toast_right_inset()))
                .max_w(px(440.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(theme.mockup_surface)
                .border_1()
                .border_color(border_color)
                .shadow_md()
                .on_hover(cx.listener(|this, hovered: &bool, _, _| {
                    this.toast_paused = *hovered;
                }))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .text_size(theme.font(12.5))
                .text_color(theme.mockup_text)
                .child(
                    crate::ui::icon_svg(icon, 13.0)
                        .flex_none()
                        .text_color(icon_color),
                )
                .child(div().flex_1().min_w_0().child(toast));
            if let Some(action) = action {
                let handler = action.handler;
                card = card.child(
                    div()
                        .id("toast_action_btn")
                        .debug_selector(|| "toast_action_btn".to_string())
                        .flex_none()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(theme.mockup_pill)
                        .border_1()
                        .border_color(theme.mockup_border_strong)
                        .text_size(theme.font(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.accent_blue())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.mockup_pill_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            handler(this, window, cx);
                            this.dismiss_active_toast(cx);
                        }))
                        .child(action.label),
                );
            }
            card = card.child(
                div()
                    .id("toast_close_btn")
                    .debug_selector(|| "toast_close_btn".to_string())
                    .flex_none()
                    .p(px(3.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .tooltip(crate::ui::pill::text_tooltip("Dismiss notification"))
                    .hover(|s| s.bg(theme.mockup_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dismiss_active_toast(cx);
                    }))
                    .child(crate::ui::icon_svg("x", 11.0).text_color(theme.mockup_text_dim)),
            );
            root = root.child(card);
        }

        root.into_any_element()
    }
}

impl ChatView {
    pub(super) fn open_tab_context_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if index >= self.tabs.len() {
            return;
        }
        let has_others = self.tabs.len() > 1;
        let has_right = index + 1 < self.tabs.len();
        let has_closed = !self.closed_tabs.is_empty();
        self.context_menu = Some(ContextMenuState {
            position,
            items: vec![
                ContextMenuAction {
                    label: "Close tab".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| view.request_close_tab(index, cx)),
                },
                ContextMenuAction {
                    label: "Close other tabs".to_string(),
                    enabled: has_others,
                    handler: Rc::new(move |view, _, cx| view.close_other_tabs(index, cx)),
                },
                ContextMenuAction {
                    label: "Close tabs to the right".to_string(),
                    enabled: has_right,
                    handler: Rc::new(move |view, _, cx| view.close_tabs_to_right(index, cx)),
                },
                ContextMenuAction {
                    label: "Reopen closed tab".to_string(),
                    enabled: has_closed,
                    handler: Rc::new(|view, _, cx| view.reopen_closed_tab(cx)),
                },
            ],
        });
        cx.notify();
    }

    pub(super) fn open_project_context_menu(
        &mut self,
        project_path: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let path = project_path.clone();
        let path_remove = project_path.clone();
        self.context_menu = Some(ContextMenuState {
            position,
            items: vec![
                ContextMenuAction {
                    label: "New chat in project".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, window, cx| {
                        view.switch_project(path.clone(), cx);
                        view.on_new_chat(&crate::shortcuts::NewChat, window, cx);
                    }),
                },
                ContextMenuAction {
                    label: "Remove project…".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.request_remove_project(path_remove.clone(), cx);
                    }),
                },
            ],
        });
        cx.notify();
    }

    pub(super) fn open_session_context_menu(
        &mut self,
        session_id: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|s| s.id == session_id)
            .cloned()
        else {
            return;
        };
        let sid_open = session.id.clone();
        let sid_rename = session.id.clone();
        let sid_pin = session.id.clone();
        let sid_archive = session.id.clone();
        let sid_delete = session.id.clone();
        let next_pin = !session.is_pinned;
        let next_archive = !session.is_archived;
        let title_rename = session.title.clone();
        let title_delete = session.title.clone();
        let is_pinned = session.is_pinned;
        let is_archived = session.is_archived;
        self.context_menu = Some(ContextMenuState {
            position,
            items: vec![
                ContextMenuAction {
                    label: "Open in new tab".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.switch_session_tab(sid_open.clone(), true, cx);
                    }),
                },
                ContextMenuAction {
                    label: "Rename…".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.shell.active_modal = ActiveModal::SessionAction(
                            crate::ui::modals::SessionActionModal::open_rename(
                                &sid_rename,
                                &title_rename,
                                is_pinned,
                                is_archived,
                            ),
                        );
                        cx.notify();
                    }),
                },
                ContextMenuAction {
                    label: if is_pinned { "Unpin" } else { "Pin" }.to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.apply_session_pin(&sid_pin, next_pin, cx);
                    }),
                },
                ContextMenuAction {
                    label: if is_archived { "Unarchive" } else { "Archive" }.to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.apply_session_archive(&sid_archive, next_archive, cx);
                    }),
                },
                ContextMenuAction {
                    label: "Delete…".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.shell.active_modal = ActiveModal::SessionAction(
                            crate::ui::modals::SessionActionModal::open_delete_confirm(
                                &sid_delete,
                                &title_delete,
                                is_pinned,
                                is_archived,
                            ),
                        );
                        cx.notify();
                    }),
                },
            ],
        });
        cx.notify();
    }

    pub(super) fn open_message_context_menu(
        &mut self,
        message_id: &str,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        enum MsgKind {
            User(String),
            Assistant(String),
        }
        let target = self
            .shell
            .feed
            .iter_items()
            .rev()
            .find_map(|item| match item {
                MessageItem::User(card) if card.id == message_id => {
                    Some(MsgKind::User(card.content.clone()))
                }
                MessageItem::Assistant(view) if view.id == message_id => {
                    Some(MsgKind::Assistant(view.content.clone()))
                }
                _ => None,
            });
        let Some(target) = target else {
            return;
        };
        let mut items = Vec::new();
        match target {
            MsgKind::User(content) => {
                let copy_text = content.clone();
                let quote_text = content;
                let edit_id = message_id.to_string();
                items.push(ContextMenuAction {
                    label: "Copy message".to_string(),
                    enabled: !copy_text.trim().is_empty(),
                    handler: Rc::new(move |view, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        view.show_toast("Copied message", cx);
                    }),
                });
                items.push(ContextMenuAction {
                    label: "Quote in composer".to_string(),
                    enabled: !quote_text.trim().is_empty(),
                    handler: Rc::new(move |view, window, cx| {
                        let quoted: String = quote_text
                            .lines()
                            .map(|line| format!("> {line}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        view.insert_quote_into_composer(&quoted, window, cx);
                    }),
                });
                items.push(ContextMenuAction {
                    label: "Edit & resend".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.begin_edit_resend(&edit_id, cx);
                    }),
                });
            }
            MsgKind::Assistant(content) => {
                let copy_text = content.clone();
                let quote_text = content;
                let retry_id = message_id.to_string();
                items.push(ContextMenuAction {
                    label: "Copy response".to_string(),
                    enabled: !copy_text.trim().is_empty(),
                    handler: Rc::new(move |view, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        view.show_toast("Copied response", cx);
                    }),
                });
                items.push(ContextMenuAction {
                    label: "Quote in composer".to_string(),
                    enabled: !quote_text.trim().is_empty(),
                    handler: Rc::new(move |view, window, cx| {
                        let quoted: String = quote_text
                            .lines()
                            .map(|line| format!("> {line}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        view.insert_quote_into_composer(&quoted, window, cx);
                    }),
                });
                items.push(ContextMenuAction {
                    label: "Retry".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        view.regenerate(&retry_id, cx);
                    }),
                });
            }
        }
        self.context_menu = Some(ContextMenuState { position, items });
        cx.notify();
    }

    pub(super) fn open_code_context_menu(
        &mut self,
        code: String,
        filename: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let copy_code = code.clone();
        let open_code = code.clone();
        let open_name = filename.clone();
        let save_code = code;
        let save_name = filename;
        self.context_menu = Some(ContextMenuState {
            position,
            items: vec![
                ContextMenuAction {
                    label: "Copy code".to_string(),
                    enabled: !copy_code.is_empty(),
                    handler: Rc::new(move |view, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_code.clone()));
                        view.show_toast("Copied code to clipboard", cx);
                    }),
                },
                ContextMenuAction {
                    label: "Open in external app".to_string(),
                    enabled: !open_code.trim().is_empty(),
                    handler: Rc::new(move |view, _, cx| {
                        if let Err(err) =
                            crate::ui::message::open_code_snippet(&open_code, &open_name)
                        {
                            view.show_toast_error(err, cx);
                        }
                    }),
                },
                ContextMenuAction {
                    label: "Save snippet…".to_string(),
                    enabled: !save_code.is_empty(),
                    handler: Rc::new(move |_, window, cx| {
                        let dialog = rfd::AsyncFileDialog::new()
                            .set_file_name(&save_name)
                            .set_parent(window)
                            .save_file();
                        let bytes = save_code.clone();
                        cx.spawn(async move |this, cx| {
                            if let Some(handle) = dialog.await {
                                let dest = handle.path().to_path_buf();
                                let write_res = std::fs::write(&dest, bytes.as_bytes());
                                let _ = this.update(cx, |view, cx| match write_res {
                                    Ok(()) => {
                                        view.show_toast(format!("Saved {}", dest.display()), cx)
                                    }
                                    Err(err) => view.show_toast_error(
                                        format!("Could not save snippet: {err}"),
                                        cx,
                                    ),
                                });
                            }
                        })
                        .detach();
                    }),
                },
            ],
        });
        cx.notify();
    }

    pub(super) fn open_attachment_context_menu(
        &mut self,
        path: String,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let open_path = path.clone();
        let reveal_path = path.clone();
        let remove_path = path;
        self.context_menu = Some(ContextMenuState {
            position,
            items: vec![
                ContextMenuAction {
                    label: "Open".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        if let Err(err) =
                            crate::platform::open_path(std::path::Path::new(&open_path))
                        {
                            view.show_toast_error(format!("Could not open file: {err}"), cx);
                        }
                    }),
                },
                ContextMenuAction {
                    label: "Reveal in Finder".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, _, cx| {
                        if let Err(err) =
                            crate::platform::reveal_path(std::path::Path::new(&reveal_path))
                        {
                            view.show_toast_error(format!("Could not reveal file: {err}"), cx);
                        }
                    }),
                },
                ContextMenuAction {
                    label: "Remove attachment".to_string(),
                    enabled: true,
                    handler: Rc::new(move |view, window, cx| {
                        view.remove_attachment(&remove_path, window, cx);
                    }),
                },
            ],
        });
        cx.notify();
    }

    fn insert_quote_into_composer(
        &mut self,
        quoted: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.content.trim().is_empty() {
            self.set_editor_content(format!("{quoted}\n\n"), cx);
        } else {
            let sep = if self.content.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            self.set_editor_content(format!("{}{}{quoted}\n\n", self.content, sep), cx);
        }
        self.sync_draft(false, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn render_team_session_header(
        &self,
        theme: &HermesTheme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let weak = cx.entity().downgrade();
        let on_open: TeamActionHandler = Rc::new(
            move |action: TeamAction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| this.run_team_command(action, cx))
                    .ok();
            },
        );
        self.team_workspace.render_session_header(theme, on_open)
    }

    fn render_teams(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let on_action: TeamActionHandler = Rc::new(
            move |action: TeamAction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| this.run_team_command(action, cx))
                    .ok();
            },
        );
        let weak = cx.entity().downgrade();
        let on_field: TeamFieldHandler = Rc::new(
            move |field: SetupField, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| {
                    this.team_workspace.focus_field(field);
                    cx.notify();
                })
                .ok();
            },
        );
        self.team_workspace.render(theme, on_action, on_field)
    }

    fn render_extensions(
        &self,
        theme: &HermesTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let viewport_width = f32::from(window.viewport_size().width)
            - if self.shell.sidebar_collapsed {
                0.0
            } else {
                self.effective_sidebar_width(window)
            };
        let weak = cx.entity().downgrade();
        let on_action: ExtensionsHandler = Rc::new(
            move |action: ExtensionsInteraction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| {
                    this.execute_extension_interaction(action, cx)
                })
                .ok();
            },
        );
        self.extensions_page
            .render_workspace(theme, viewport_width.max(480.0), on_action)
    }

    fn render_tasks(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let on_action: TaskActionHandler = Rc::new(
            move |action: TaskAction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| this.execute_task_action(action, cx))
                    .ok();
            },
        );
        let weak = cx.entity().downgrade();
        let on_field: TaskFieldHandler = Rc::new(
            move |_field: TaskField, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| {
                    this.cloud_tasks.focus();
                    cx.notify();
                })
                .ok();
            },
        );
        self.cloud_tasks.render(theme, on_action, on_field)
    }

    fn modal_spring_keys(
        cx: &Context<Self>,
        instance: u64,
    ) -> (motion::SpringKey, motion::SpringKey) {
        let owner = cx.entity().entity_id();
        (
            motion::SpringKey::for_slot(owner, "modal_card", instance),
            motion::SpringKey::for_slot(owner, "modal_scrim", instance),
        )
    }

    fn set_modal_target(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        instance: u64,
        target: f32,
    ) {
        let (card, scrim) = Self::modal_spring_keys(cx, instance);
        motion::MotionSystem::set_target(window, cx, card, target, motion::SNAPPY);
        motion::MotionSystem::set_opacity_target(window, cx, scrim, target, motion::SNAPPY);
    }

    fn sync_modal_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.shell.active_modal.clone();

        if let Some((instance, current)) = self.rendered_modal.as_ref() {
            if matches!(&active, ActiveModal::None) {
                let outgoing = self.rendered_modal.take().expect("rendered modal present");
                self.set_modal_target(window, cx, outgoing.0, 0.0);
                self.outgoing_modals.push(outgoing);
            } else if !current.same_instance(&active) {
                let outgoing = self.rendered_modal.take().expect("rendered modal present");
                self.set_modal_target(window, cx, outgoing.0, 0.0);
                self.outgoing_modals.push(outgoing);
                self.next_modal_instance += 1;
                let instance = self.next_modal_instance;
                self.rendered_modal = Some((instance, active));
                self.set_modal_target(window, cx, instance, 1.0);
            } else {
                self.rendered_modal = Some((*instance, active));
            }
        } else if !matches!(active, ActiveModal::None) {
            if let Some(index) = self
                .outgoing_modals
                .iter()
                .rposition(|(_, outgoing)| outgoing.same_instance(&active))
            {
                let (instance, _) = self.outgoing_modals.remove(index);
                self.rendered_modal = Some((instance, active));
                self.set_modal_target(window, cx, instance, 1.0);
            } else {
                self.next_modal_instance += 1;
                let instance = self.next_modal_instance;
                self.rendered_modal = Some((instance, active));
                self.set_modal_target(window, cx, instance, 1.0);
            }
        }

        self.outgoing_modals.retain(|(instance, _)| {
            let (card, scrim) = Self::modal_spring_keys(cx, *instance);
            let settled = motion::MotionSystem::is_settled(cx, card)
                && motion::MotionSystem::is_settled(cx, scrim);
            if settled {
                motion::MotionSystem::remove(cx, card);
                motion::MotionSystem::remove(cx, scrim);
            }
            !settled
        });
    }

    fn render_modal_content(
        &mut self,
        active: &ActiveModal,
        theme: &HermesTheme,
        max_picker_list_height: Option<f32>,
        viewport_width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        if let ActiveModal::Extensions(modal) = active {
            if modal.revision.is_empty()
                && !modal.busy
                && modal.error.is_none()
                && self.bridge.is_connected()
            {
                self.refresh_extensions(cx);
            }
        }
        let motion = ModalMotion {
            owner: cx.entity().entity_id(),
            cx,
        };

        if let ActiveModal::SessionSearch(state) = active {
            let now = chrono::Utc::now();
            let results = self.search_results(state);
            let refs: Vec<&crate::ui::session_list::SessionItem> = results.iter().collect();
            let view = cx.entity().downgrade();
            let on_open: std::rc::Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> =
                std::rc::Rc::new(
                    move |id: String, _event: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        view.update(cx, |this, cx| this.switch_session(id, cx)).ok();
                    },
                );
            return state.render(
                theme,
                &refs,
                now,
                on_open,
                motion,
                Some(&self.modal_focus_handle),
            );
        }

        match active {
            ActiveModal::None => div(),
            ActiveModal::Approval(modal) => {
                let request_id = modal.request_id.clone();
                let view = cx.entity().downgrade();
                let on_action: ApprovalHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            let mut submit = None;
                            if let ActiveModal::Approval(current) = &mut this.shell.active_modal {
                                if current.request_id != request_id || current.is_submitting {
                                    return;
                                }
                                match interaction {
                                    ApprovalInteraction::Choose(choice) => {
                                        current.set_choice(choice);
                                    }
                                    ApprovalInteraction::ToggleLease => {
                                        current.toggle_lease();
                                    }
                                    ApprovalInteraction::Submit(result) => {
                                        if result.request_id != current.request_id {
                                            return;
                                        }
                                        current.is_submitting = true;
                                        submit = Some(result);
                                    }
                                }
                            }
                            if let Some(result) = submit {
                                this.send_approval_result(result, cx);
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                modal.render(theme, motion, on_action)
            }
            ActiveModal::BranchPicker(picker) => {
                let view = cx.entity().downgrade();
                let on_action: BranchActionHandler =
                    std::rc::Rc::new(move |action, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if !matches!(this.shell.active_modal, ActiveModal::BranchPicker(_)) {
                                return;
                            }
                            this.execute_branch_action(action, cx);
                        })
                        .ok();
                    });
                picker.render(theme, motion, on_action, Some(&self.modal_focus_handle))
            }
            ActiveModal::Palette(palette) => {
                let view = cx.entity().downgrade();
                let on_action: PaletteActionHandler =
                    std::rc::Rc::new(move |action, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if !matches!(this.shell.active_modal, ActiveModal::Palette(_)) {
                                return;
                            }
                            this.shell.dismiss_modal();
                            this.execute_palette_action(action, cx);
                        })
                        .ok();
                    });
                palette.render(theme, motion, on_action, Some(&self.modal_focus_handle))
            }
            ActiveModal::ModelPicker(picker) => {
                let request_id = picker.request_id;
                let session_id = picker.session_id.clone();
                let view = cx.entity().downgrade();
                let retry_view = view.clone();
                let refresh_view = view.clone();
                let fav_view = view.clone();
                let effort_menu_view = view.clone();
                let effort_select_view = view.clone();
                let effort_hover_view = view.clone();
                let effort_drag_view = view.clone();
                let effort_track_bounds = Rc::clone(&self.effort_track_bounds);
                let retry_session_id = session_id.clone();
                let on_select: ModelSelectHandler =
                    std::rc::Rc::new(move |model_id, provider, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            let current = match &this.shell.active_modal {
                                ActiveModal::ModelPicker(picker) => picker,
                                _ => return,
                            };
                            if current.request_id != request_id
                                || current.session_id != session_id
                                || !current.is_ready()
                            {
                                return;
                            }
                            this.shell.dismiss_modal();
                            this.apply_model_choice(model_id, provider, cx);
                        })
                        .ok();
                    });
                let on_retry: ModelRetryHandler = std::rc::Rc::new(move |_event, _window, cx| {
                    retry_view
                        .update(cx, |this, cx| {
                            let current = match &this.shell.active_modal {
                                ActiveModal::ModelPicker(picker) => picker,
                                _ => return,
                            };
                            if current.request_id != request_id
                                || current.session_id != retry_session_id
                                || current.error().is_none()
                            {
                                return;
                            }
                            this.request_model_picker_with_refresh(true, cx);
                        })
                        .ok();
                });
                let on_refresh: ModelRetryHandler = std::rc::Rc::new(move |_event, _window, cx| {
                    refresh_view
                        .update(cx, |this, cx| {
                            this.request_model_picker_with_refresh(true, cx);
                        })
                        .ok();
                });
                let on_toggle_favorite = std::rc::Rc::new(
                    move |model_id: String,
                          _event: &ClickEvent,
                          _window: &mut Window,
                          cx: &mut App| {
                        fav_view
                            .update(cx, |this, cx| {
                                this.toggle_favorite_model(&model_id, cx);
                            })
                            .ok();
                    },
                );
                let on_switch_stage: ModelStageSwitchHandler = std::rc::Rc::new(
                    move |stage: ModelPickerStage,
                          _event: &ClickEvent,
                          _window: &mut Window,
                          cx: &mut App| {
                        effort_menu_view
                            .update(cx, |this, cx| {
                                if let ActiveModal::ModelPicker(current) =
                                    &mut this.shell.active_modal
                                {
                                    current.set_stage(stage);
                                    cx.notify();
                                }
                            })
                            .ok();
                    },
                );
                let on_select_effort = std::rc::Rc::new(
                    move |model_id: String,
                          provider: String,
                          effort: String,
                          _event: &ClickEvent,
                          _window: &mut Window,
                          cx: &mut App| {
                        effort_select_view
                            .update(cx, |this, cx| {
                                this.apply_reasoning_effort_choice(model_id, provider, effort, cx);
                            })
                            .ok();
                    },
                );
                let on_hover_effort: ModelEffortHoverHandler = std::rc::Rc::new(
                    move |hovered: Option<usize>, _window: &mut Window, cx: &mut App| {
                        effort_hover_view
                            .update(cx, |this, cx| {
                                if this.effort_drag_active {
                                    return;
                                }
                                if let ActiveModal::ModelPicker(current) =
                                    &mut this.shell.active_modal
                                {
                                    if current.hovered_effort != hovered {
                                        current.hovered_effort = hovered;
                                        cx.notify();
                                    }
                                }
                            })
                            .ok();
                    },
                );
                let on_effort_drag_start: ModelEffortDragStartHandler = std::rc::Rc::new(
                    move |event: &MouseDownEvent, _window: &mut Window, cx: &mut App| {
                        effort_drag_view
                            .update(cx, |this, cx| {
                                this.effort_drag_active = true;
                                this.effort_drag_t =
                                    this.effort_t_at_x(f32::from(event.position.x));
                                if let ActiveModal::ModelPicker(current) =
                                    &mut this.shell.active_modal
                                {
                                    current.hovered_effort = None;
                                }
                                cx.notify();
                            })
                            .ok();
                    },
                );
                let drag_effort_t = self.effort_drag_t;
                picker.render_with_actions(
                    theme,
                    motion,
                    ModelPickerActions {
                        on_select: Some(on_select),
                        on_retry: Some(on_retry),
                        on_refresh: Some(on_refresh),
                        on_toggle_favorite: Some(on_toggle_favorite),
                        on_switch_stage: Some(on_switch_stage),
                        on_select_effort: Some(on_select_effort),
                        on_hover_effort: Some(on_hover_effort),
                        on_effort_drag_start: Some(on_effort_drag_start),
                        effort_track_bounds: Some(effort_track_bounds),
                        drag_effort_t,
                        max_list_height: max_picker_list_height,
                        input_focus_handle: Some(self.modal_focus_handle.clone()),
                    },
                )
            }
            ActiveModal::Account(modal) => {
                let view = cx.entity().downgrade();
                let on_action: AccountHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            let action = if let ActiveModal::Account(current) =
                                &mut this.shell.active_modal
                            {
                                current.handle_interaction(interaction)
                            } else {
                                return;
                            };
                            if let Some(action) = action {
                                this.execute_account_action(action, cx);
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                modal.render(theme, on_action, Some(&self.modal_focus_handle))
            }
            ActiveModal::SessionAction(modal) => {
                let session_id = modal.session_id.clone();
                let view = cx.entity().downgrade();
                let on_action: SessionActionHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            let outcome = if let ActiveModal::SessionAction(current) =
                                &mut this.shell.active_modal
                            {
                                if current.session_id != session_id || current.busy {
                                    return;
                                }
                                current.handle_interaction(interaction)
                            } else {
                                return;
                            };
                            if let Some(outcome) = outcome {
                                this.execute_session_action(outcome, cx);
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    on_action,
                    Some(&self.modal_close_focus_handle),
                    Some(&self.modal_primary_focus_handle),
                )
            }
            ActiveModal::Extensions(modal) => {
                let generation = self.extensions_generation;
                let view = cx.entity().downgrade();
                let on_action: ExtensionsHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if this.extensions_generation != generation
                                || !matches!(this.shell.active_modal, ActiveModal::Extensions(_))
                            {
                                return;
                            }
                            this.execute_extension_interaction(interaction, cx);
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    viewport_width,
                    on_action,
                    Some(&self.modal_focus_handle),
                )
            }
            ActiveModal::Settings(modal) => {
                let view = cx.entity().downgrade();
                let on_action: SettingsHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            let mut deferred_action: Option<SettingsAction> = None;
                            if let ActiveModal::Settings(current) = &mut this.shell.active_modal {
                                if current.busy {
                                    return;
                                }
                                // Pointer input: hide the keyboard focus ring.
                                current.focus_visible = false;
                                match interaction {
                                    SettingsInteraction::SelectRow(index) => {
                                        current.select_row(index);
                                        if let Some(key) = current.selected_action() {
                                            this.activate_settings_action(key, cx);
                                        }
                                    }
                                    SettingsInteraction::SelectSection(section) => {
                                        current.select_section(section);
                                    }
                                    SettingsInteraction::SelectGroup(group) => {
                                        current.select_group(group);
                                    }
                                    SettingsInteraction::ToggleDropdown(key) => {
                                        current.toggle_dropdown(&key);
                                    }
                                    SettingsInteraction::SelectDropdownOption(key, value) => {
                                        current.select_dropdown_option(&key, &value);
                                    }
                                    SettingsInteraction::SetChoice(index, value) => {
                                        current.set_choice(index, value);
                                    }
                                    SettingsInteraction::ToggleBool(index) => {
                                        current.toggle_bool(index);
                                    }
                                    SettingsInteraction::SetToolPolicy(name, mode) => {
                                        deferred_action =
                                            current.set_tool_policy_direct(&name, mode);
                                    }
                                    SettingsInteraction::ToggleSkill(name, desired) => {
                                        deferred_action =
                                            current.toggle_skill_direct(&name, desired);
                                    }
                                    SettingsInteraction::FocusSearch => {
                                        current.focus_search();
                                    }
                                    SettingsInteraction::RevealSetting(key) => {
                                        current.reveal_setting(key);
                                    }
                                    SettingsInteraction::Discard => {
                                        current.discard();
                                    }
                                    SettingsInteraction::Save => {
                                        // Retry after a failed automatic save.
                                        current.commit_edit();
                                        current.clear_autosave_attempt();
                                    }
                                    SettingsInteraction::ResetSetting(index) => {
                                        current.reset_setting(index);
                                    }
                                    SettingsInteraction::ReplayMotionPreview => {
                                        current.replay_motion_preview();
                                    }
                                    SettingsInteraction::RestoreDefaults => {
                                        current.restore_page_defaults();
                                    }
                                    SettingsInteraction::Close => {
                                        // Apply a half-typed value before leaving.
                                        current.commit_edit();
                                        this.autosave_settings(cx);
                                        this.shell.dismiss_modal();
                                    }
                                    SettingsInteraction::Activate(key) => {
                                        this.activate_settings_action(key, cx);
                                    }
                                    SettingsInteraction::EditProviderEndpoint(provider) => {
                                        current.request_provider_endpoint_edit(&provider);
                                    }
                                    SettingsInteraction::RequestProviderDelete(provider) => {
                                        if let Some(action) =
                                            current.request_provider_delete(&provider)
                                        {
                                            match action {
                                                SettingsAction::DeleteProviderCredential(
                                                    provider,
                                                ) => {
                                                    this.execute_provider_credential_delete(
                                                        provider, cx,
                                                    );
                                                }
                                                _ => unreachable!("provider delete action"),
                                            }
                                        }
                                    }
                                    SettingsInteraction::SetConfigOption(id, v) => {
                                        deferred_action =
                                            Some(current.apply_config_option_selection(&id, &v));
                                    }
                                }
                            }
                            this.autosave_settings(cx);
                            if let Some(action) = deferred_action {
                                match action {
                                    SettingsAction::SaveToolPolicy(tool, mode) => {
                                        this.execute_tool_policy_save(tool, mode, cx);
                                    }
                                    SettingsAction::ToggleSkill(skill, enable) => {
                                        this.execute_skill_toggle(skill, enable, cx);
                                    }
                                    SettingsAction::SetConfigOption(config_id, value) => {
                                        this.execute_set_config_option(config_id, value, cx);
                                    }
                                    _ => {}
                                }
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    on_action,
                    Some(&self.modal_close_focus_handle),
                    crate::ui::modals::settings_panel_width(px(viewport_width)),
                )
            }
            ActiveModal::Changes(modal) => {
                let view = cx.entity().downgrade();
                let on_action: crate::ui::modals::ChangesHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::Changes(_)) {
                                this.execute_changes_interaction(interaction, cx);
                            }
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    on_action,
                    Some(&self.modal_close_focus_handle),
                )
            }
            ActiveModal::Checkpoints(modal) => {
                let view = cx.entity().downgrade();
                let on_action: crate::ui::modals::CheckpointsHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::Checkpoints(_)) {
                                this.execute_checkpoints_interaction(interaction, cx);
                            }
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    on_action,
                    Some(&self.modal_close_focus_handle),
                )
            }
            ActiveModal::Worktrees(modal) => {
                let view = cx.entity().downgrade();
                let on_action: crate::ui::modals::WorktreesHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::Worktrees(_)) {
                                this.execute_worktrees_interaction(interaction, cx);
                            }
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    on_action,
                    Some(&self.modal_close_focus_handle),
                )
            }
            ActiveModal::QuickAsk(modal) => {
                let view = cx.entity().downgrade();
                let on_action: crate::ui::modals::QuickAskHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::QuickAsk(_)) {
                                this.execute_quick_ask_interaction(interaction, cx);
                            }
                        })
                        .ok();
                    });
                let (text, streaming, notice) = self.quick_ask_answer(modal);
                modal.render(
                    theme,
                    motion,
                    QuickAskAnswer {
                        text: &text,
                        streaming,
                        notice: notice.as_deref(),
                    },
                    on_action,
                    Some(&self.modal_close_focus_handle),
                )
            }
            ActiveModal::Processes(modal) => {
                let view = cx.entity().downgrade();
                let on_action: crate::ui::modals::ProcessesHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::Processes(_)) {
                                this.execute_processes_interaction(interaction, cx);
                            }
                        })
                        .ok();
                    });
                modal.render(
                    theme,
                    motion,
                    on_action,
                    Some(&self.modal_close_focus_handle),
                )
            }
            ActiveModal::About => {
                let ws = (!self.workspace.as_os_str().is_empty())
                    .then(|| self.workspace.to_string_lossy().to_string());
                render_about_with_context(
                    theme,
                    ws.as_deref(),
                    self.server_version.as_deref(),
                    Some(&self.modal_focus_handle),
                )
            }
            ActiveModal::Shortcuts(modal) => {
                let view = cx.entity().downgrade();
                let on_close: ShortcutsCloseHandler =
                    std::rc::Rc::new(move |_event, _window, cx| {
                        view.update(cx, |this, cx| {
                            this.shell.dismiss_modal();
                            cx.notify();
                        })
                        .ok();
                    });
                render_shortcuts_modal(
                    modal,
                    theme,
                    motion,
                    &on_close,
                    Some(&self.modal_close_focus_handle),
                )
            }
            ActiveModal::ConfirmClose(modal) => {
                let view = cx.entity().downgrade();
                let target = modal.target;
                let on_action: CloseConfirmHandler =
                    std::rc::Rc::new(move |proceed, _event, window, cx| {
                        view.update(cx, |this, cx| {
                            if proceed {
                                this.execute_close_confirm(target, Some(window), cx);
                            } else {
                                this.shell.dismiss_modal();
                                cx.notify();
                            }
                        })
                        .ok();
                    });
                render_close_confirm(
                    modal,
                    theme,
                    motion,
                    &on_action,
                    &self.modal_close_focus_handle,
                    &self.modal_primary_focus_handle,
                )
            }
            ActiveModal::AgentPicker(modal) => {
                let view = cx.entity().downgrade();
                let on_action: AgentPickerHandler =
                    std::rc::Rc::new(move |interaction, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::AgentPicker(_)) {
                                this.execute_agent_picker_interaction(interaction, cx);
                            }
                        })
                        .ok();
                    });
                div().child(modal.render(theme, motion, &on_action, Some(&self.modal_focus_handle)))
            }
            ActiveModal::ProjectPicker(picker) => {
                let view = cx.entity().downgrade();
                let on_action: ProjectActionHandler =
                    std::rc::Rc::new(move |action, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::ProjectPicker(_)) {
                                this.execute_project_action(action, cx);
                            }
                        })
                        .ok();
                    });
                picker.render(theme, motion, &on_action, Some(&self.modal_focus_handle))
            }
            ActiveModal::CreateProject(modal) => {
                let view = cx.entity().downgrade();
                let on_action: CreateProjectActionHandler =
                    std::rc::Rc::new(move |action, _event, _window, cx| {
                        view.update(cx, |this, cx| {
                            if matches!(this.shell.active_modal, ActiveModal::CreateProject(_)) {
                                this.execute_create_project_action(action, cx);
                            }
                        })
                        .ok();
                    });
                div().child(modal.render(theme, motion, &on_action, Some(&self.modal_focus_handle)))
            }
            ActiveModal::SessionSearch(_) => unreachable!("handled above"),
        }
    }

    /// The shared animated modal layer, including outgoing content during exit.
    fn render_modal_layer(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        self.sync_modal_motion(window, cx);

        let mut modals = self.outgoing_modals.clone();
        // Docked Changes is rendered in the main layout, never as an overlay.
        modals.retain(|(_, modal)| !matches!(modal, ActiveModal::Changes(_)));
        if let Some(active) = self.rendered_modal.clone() {
            if !matches!(active.1, ActiveModal::Changes(_)) {
                modals.push(active);
            }
        }
        if modals.is_empty() {
            return None;
        }

        let (sidebar_width_key, _) = self.sidebar_motion_keys(cx);
        let sidebar_width = self.effective_sidebar_width(window);
        let visible_sidebar =
            sidebar_width * motion::MotionSystem::value(cx, sidebar_width_key).clamp(0.0, 1.0);
        let pill_bounds = self.model_pill_bounds.get();

        let mut stack = div().absolute().inset_0();
        for (instance, active) in modals {
            let picker_width = match &active {
                ActiveModal::ModelPicker(picker)
                    if picker.stage == ModelPickerStage::Effort && picker.is_ready() =>
                {
                    EFFORT_CARD_WIDTH
                }
                _ => MODEL_PICKER_CARD_WIDTH,
            };
            let (bottom_offset, right_offset, max_popover_height) = popover_geometry(
                window.viewport_size(),
                visible_sidebar,
                pill_bounds,
                picker_width,
            );
            let max_picker_list_height =
                Some((max_popover_height - 64.0).clamp(140.0, MODEL_PICKER_LIST_HEIGHT));
            let content = self.render_modal_content(
                &active,
                theme,
                max_picker_list_height,
                window.viewport_size().width.into(),
                cx,
            );
            let (card, scrim) = Self::modal_spring_keys(cx, instance);
            let card_progress = motion::MotionSystem::value_or(cx, card, 0.0);
            let scrim_progress = motion::MotionSystem::value_or(cx, scrim, 0.0);
            if matches!(active, ActiveModal::ModelPicker(_)) {
                let dismiss_view = cx.entity().downgrade();
                let on_dismiss =
                    std::rc::Rc::new(move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        dismiss_view
                            .update(cx, |this, cx| {
                                if matches!(this.shell.active_modal, ActiveModal::ModelPicker(_)) {
                                    this.shell.dismiss_modal();
                                    cx.notify();
                                }
                            })
                            .ok();
                    });
                stack = stack.child(render_popover_container(
                    content,
                    card_progress,
                    scrim_progress,
                    bottom_offset,
                    right_offset,
                    instance,
                    Some(on_dismiss),
                ));
            } else if matches!(active, ActiveModal::AgentPicker(_)) {
                let (top_offset, left_offset, _) = top_left_popover_geometry(
                    window.viewport_size(),
                    self.agent_pill_bounds.get(),
                    AGENT_PICKER_WIDTH,
                );
                let dismiss_view = cx.entity().downgrade();
                let on_dismiss =
                    std::rc::Rc::new(move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        dismiss_view
                            .update(cx, |this, cx| {
                                if matches!(this.shell.active_modal, ActiveModal::AgentPicker(_)) {
                                    this.shell.dismiss_modal();
                                    cx.notify();
                                }
                            })
                            .ok();
                    });
                stack = stack.child(render_top_popover_container(
                    content,
                    card_progress,
                    scrim_progress,
                    top_offset,
                    left_offset,
                    instance,
                    Some(on_dismiss),
                ));
            } else if matches!(active, ActiveModal::ProjectPicker(_)) {
                let (top_offset, left_offset, _) = top_left_popover_geometry(
                    window.viewport_size(),
                    self.project_pill_bounds.get(),
                    PROJECT_PICKER_WIDTH,
                );
                let dismiss_view = cx.entity().downgrade();
                let on_dismiss =
                    std::rc::Rc::new(move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        dismiss_view
                            .update(cx, |this, cx| {
                                if matches!(this.shell.active_modal, ActiveModal::ProjectPicker(_))
                                {
                                    this.shell.dismiss_modal();
                                    cx.notify();
                                }
                            })
                            .ok();
                    });
                stack = stack.child(render_top_popover_container(
                    content,
                    card_progress,
                    scrim_progress,
                    top_offset,
                    left_offset,
                    instance,
                    Some(on_dismiss),
                ));
            } else if matches!(active, ActiveModal::Settings(_)) {
                let interactive = self
                    .rendered_modal
                    .as_ref()
                    .is_some_and(|(open, _)| *open == instance);
                // Clicking outside the panel closes it, exactly like Esc or
                // the close button: a half-typed value is applied first.
                let dismiss_view = cx.entity().downgrade();
                let on_dismiss =
                    std::rc::Rc::new(move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        dismiss_view
                            .update(cx, |this, cx| {
                                if let ActiveModal::Settings(current) = &mut this.shell.active_modal
                                {
                                    if current.busy {
                                        return;
                                    }
                                    current.commit_edit();
                                    this.autosave_settings(cx);
                                    this.shell.dismiss_modal();
                                    cx.notify();
                                }
                            })
                            .ok();
                    });
                stack = stack.child(render_settings_panel_container(
                    content,
                    theme,
                    card_progress,
                    scrim_progress,
                    window.viewport_size(),
                    instance,
                    interactive,
                    on_dismiss,
                ));
            } else {
                // Quick ask is a throwaway overlay: clicking the scrim dismisses
                // it (same as Esc), discarding the runtime session. Destructive
                // or form-heavy modals keep the scrim inert.
                let on_dismiss = if matches!(active, ActiveModal::QuickAsk(_)) {
                    let dismiss_view = cx.entity().downgrade();
                    Some(std::rc::Rc::new(
                        move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                            dismiss_view
                                .update(cx, |this, cx| {
                                    if matches!(this.shell.active_modal, ActiveModal::QuickAsk(_)) {
                                        this.dismiss_quick_ask(cx);
                                    }
                                })
                                .ok();
                        },
                    )
                        as std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>)
                } else {
                    None
                };
                stack = stack.child(render_modal_container(
                    content,
                    theme,
                    card_progress,
                    scrim_progress,
                    window.viewport_size().height,
                    instance,
                    on_dismiss,
                ));
            }
        }
        Some(self.modal_overlay(stack, cx))
    }

    /// Focus-tracked overlay wrapper shared by every modal surface.
    fn modal_overlay(&mut self, modal: Div, cx: &mut Context<Self>) -> Div {
        let has_active_modal = !matches!(self.shell.active_modal, ActiveModal::None);
        let mut overlay = div().absolute().inset_0().key_context("Modal");
        if has_active_modal {
            overlay = overlay
                .occlude()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation());
        }
        overlay
            .track_focus(&self.modal_focus_handle)
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _window, cx| {
                if this.effort_drag_active {
                    if let Some(t) = this.effort_t_at_x(f32::from(event.position.x)) {
                        this.effort_drag_t = Some(t);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _window, cx| {
                    this.finish_effort_drag(Some(f32::from(event.position.x)), cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    this.finish_effort_drag(None, cx);
                }),
            )
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
            .on_action(cx.listener(Self::on_insert_newline))
            .on_action(cx.listener(Self::on_home))
            .on_action(cx.listener(Self::on_end))
            .on_action(cx.listener(Self::on_select_home))
            .on_action(cx.listener(Self::on_select_end))
            .on_action(cx.listener(Self::on_word_left))
            .on_action(cx.listener(Self::on_word_right))
            .on_action(cx.listener(Self::on_select_word_left))
            .on_action(cx.listener(Self::on_select_word_right))
            .on_action(cx.listener(Self::on_document_start))
            .on_action(cx.listener(Self::on_document_end))
            .on_action(cx.listener(Self::on_select_document_start))
            .on_action(cx.listener(Self::on_select_document_end))
            .on_action(cx.listener(Self::on_delete_word_left))
            .on_action(cx.listener(Self::on_delete_word_right))
            .on_action(cx.listener(Self::on_delete_line_start))
            .on_action(cx.listener(Self::on_up))
            .on_action(cx.listener(Self::on_down))
            .child(modal)
    }
}

/// Notice for a decision the runtime did not apply (B35). A late decision against
/// an already closed approval is reported as ignored; an unknown id stays retryable.
fn late_approval_notice(status: &str, approval_id: &str) -> String {
    match status {
        "expired" | "canceled" | "resolved" => {
            format!("This approval was already {status}; the late decision was ignored.")
        }
        _ => format!(
            "The runtime did not apply this decision ({status}; approval {approval_id}); no pending request matched. Retry or deny."
        ),
    }
}

#[cfg(test)]
mod tests;
