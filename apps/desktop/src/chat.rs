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

#[path = "notebook_controller.rs"]
mod notebook_controller;

use gpui::prelude::FluentBuilder;
use gpui::*;
use tokio::runtime::{Handle, Runtime};
use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

use hex_protocol::error::AcpError;
use hex_protocol::models::{
    ApprovalDecisionResponse, ClarifyRequestNotification, ClarifyResponseParams, CloudAuthStatus,
    CloudUpdatePlan, ExtensionPresentation, ModelCatalog, PagedSessionLoad, PlanArtifact, SessionMode,
    SessionNewResponse, SessionPromptParams, SessionPromptResponse, TeamBlackboardNoteParams,
    TeamContractChangeParams, TeamPeerQueryParams, TeamRuntimeStatus, TeamScopeClaimParams,
    TeamScopeReleaseParams, TeamScopeRenewParams, TeamTaskClaimParams, TeamTaskOfferParams, TodoItem,
    ToolDefinition, ToolsPolicyResponse, VaultStatus, VaultTransferParams,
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
use crate::shortcuts::{
    self, init_shortcuts, About, CloseWindow, CycleSessionMode, Hide, Quit, Redo, Undo,
};use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::composer::{
    context_bar, glow_card_with_bloom, matching_slash_commands, parse_slash_dispatch,
    SlashDispatch, COMPOSER_COLUMN_GAP, SESSION_PLACEHOLDER,
};
use crate::session_fork::{self, ForkTurn};
use crate::ui::feed::{ApprovalCard, ApprovalCardState, ApprovalVisual, MessageFeed, MessageItem};
use crate::ui::find::{ConversationFind, FindAction, FindHandler};
use crate::ui::message::{ActionBarHandlers, AssistantMessageView};
use crate::ui::modals::account::{AccountAction, AccountHandler};
use crate::ui::modals::agent_picker::{
    AgentPickerHandler, AgentPickerInteraction, AgentPickerModal, AgentPickerRow,
};
use crate::ui::modals::approval::{
    ApprovalHandler, ApprovalInteraction, ToolApprovalChoice, ToolApprovalResult,
};
use crate::ui::modals::changes::{ChangesInteraction, ChangesKey, ChangesModal};
use crate::ui::modals::checkpoints::{
    CheckpointsInteraction, CheckpointsKey, CheckpointsModal,
};
use crate::ui::modals::model_picker::{
    model_display_name, ModelEffortDragStartHandler, ModelEffortHoverHandler, ModelPickerActions,
    ModelPickerModal, ModelPickerStage, ModelRetryHandler, ModelSelectHandler,
    ModelStageSwitchHandler, EFFORT_CARD_WIDTH, MODEL_PICKER_CARD_WIDTH, MODEL_PICKER_LIST_HEIGHT,
    REASONING_EFFORT_OPTIONS,
};
use crate::ui::modals::palette::PaletteActionHandler;
use crate::ui::modals::processes::{
    gateway_error_text, parse_process_list, parse_terminal_output, parse_tool_ack,
    ProcessEntry, ProcessState, ProcessesInteraction, ProcessesKey, ProcessesModal,
    PROCESS_OUTPUT_TAIL_CHARS,
};
use crate::ui::modals::quick_ask::{
    QuickAskAnswer, QuickAskInteraction, QuickAskKey, QuickAskModal,
};
use crate::ui::modals::session_actions::{
    SessionActionHandler, SessionActionModal, SessionActionMode,
    SessionActionOutcome, SessionSearchModal,
};
use crate::ui::modals::settings::{
    tool_policy_wire_mode, SettingField, SettingsAction, SettingsHandler, SettingsInteraction,
    SettingsModal, SKILLS_SESSION_REQUIRED,
};
use crate::ui::modals::text_input::{delete_target, move_target, TextUnit};
use crate::ui::modals::{
    popover_geometry, render_about_with_context, render_modal_container, render_popover_container,
    AccountModal, ActiveModal, BranchAction, BranchActionHandler, BranchPickerModal,
    ExtensionsHandler, ExtensionsInteraction, ExtensionsModal, ModalMotion, ModelEntry, PaletteAction,
    ToolApprovalModal,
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
use crate::ui::teams::{
    SetupField, TeamAction, TeamActionHandler, TeamCommandResult, TeamFieldHandler, TeamWorkspace,
};
use crate::ui::tasks::{
    CloudTasksView, TaskAction, TaskActionHandler, TaskField, TaskFieldHandler,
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
    Connect { device_record_id: String, transport: String },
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
    let tasks = bridge.team_task_list(session_id, 20).await.ok().map(|list| list.offers);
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
            .worker_threads(1)
            .max_blocking_threads(1)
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
    cx.set_global(HermesTheme::configured_with_text_scale(
        preferences.theme,
        preferences.density,
        preferences.text_size,
    ));
    cx.set_global(motion::MotionSystem::with_policy(
        motion::MotionPolicy::new(preferences.motion.is_reduced(motion::reduced_motion())),
    ));
    configure_keybindings(cx, &preferences);
    let config = WindowConfig::default();
    let bounds = cx
        .primary_display()
        .map(|display| config.centered_on_display(display.bounds()));
    let handle = spawn_chat_window(cx, bridge, rt, workspace, preferences, bounds)?;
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
        view.update(cx, |view, cx| view.start_backend(cx));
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
    let idx = feed.messages.iter().rposition(|m| {
        matches!(m.as_ref(), MessageItem::Assistant(a) if a.id == id)
    })?;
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
fn collect_fork_turns<'a>(
    items: impl IntoIterator<Item = &'a Rc<MessageItem>>,
) -> Vec<ForkTurn> {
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
enum BrowserTab {
    /// A Home / New Tab surface bound to a specific harness instance.
    NewTab { id: u64, harness_id: String },
    /// An open conversation session tab (runs in parallel with other tabs).
    Session { session_id: String },
}

pub struct ChatView {
    pub shell: AppShell,
    focus_handle: FocusHandle,
    modal_focus_handle: FocusHandle,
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

    sessions: lru::LruCache<String, SessionState>,
    /// Open background tabs kept pinned outside the LRU so parallel agents
    /// never lose feed/streaming state regardless of tab count.
    tab_sessions: HashMap<String, SessionState>,
    tabs: Vec<BrowserTab>,
    active_tab_index: usize,
    next_tab_id: u64,
    unread_tabs: HashSet<String>,
    session_load_generation: u64,
    session_list_generation: u64,
    model_picker_generation: u64,
    /// Set while the open model picker belongs to a non-HEX backend, so a
    /// selection updates that backend's default instead of the HEX session.
    adapter_model_picker: Option<AdapterModelPicker>,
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
    /// Transient toast notification message + generation counter.
    toast_message: Option<String>,
    toast_generation: u64,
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
    /// Latest painted bounds of the main workspace pane for Home <-> Chat interpolation.
    home_workspace_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the Home composer card.
    home_composer_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Latest painted bounds of the Session docked composer card.
    session_composer_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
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

        let mut harness = HarnessRegistry::new(bridge.clone());
        if !preferences.harness_instance.is_empty() {
            harness.set_active(&hex_harness::HarnessInstanceId::new(
                preferences.harness_instance.clone(),
            ));
        }
        let mut shell = AppShell::new().with_acp_bridge(bridge.clone());
        shell.set_sidebar_collapsed(preferences.sidebar_collapsed);
        shell.set_right_sidebar_collapsed(preferences.right_sidebar_collapsed);
        shell.sidebar.has_active_project = has_workspace;
        shell.sidebar.active_project_path = has_workspace
            .then(|| workspace.to_string_lossy().to_string());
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
                let away = event.is_scrolled
                    && event.count > 0
                    && event.visible_range.end < event.count;
                scrolled_flag.store(away, std::sync::atomic::Ordering::Relaxed);
            });
        }

        let active_harness_id = shell.sidebar.active_agent_id.clone();
        let mut view = Self {
            shell,
            focus_handle: cx.focus_handle(),
            modal_focus_handle: cx.focus_handle(),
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
            sessions: lru::LruCache::new(
                NonZeroUsize::new(SESSION_CACHE_CAPACITY)
                    .expect("session cache capacity must be non-zero"),
            ),
            tab_sessions: HashMap::new(),
            tabs: vec![BrowserTab::NewTab {
                id: 1,
                harness_id: active_harness_id,
            }],
            active_tab_index: 0,
            next_tab_id: 2,
            unread_tabs: HashSet::new(),
            session_load_generation: 0,
            session_list_generation: 0,
            model_picker_generation: 0,
            adapter_model_picker: None,
            model_identity_generation: 0,
            settings_generation: 0,
            extensions_generation: 0,
            extensions_request: 0,
            quick_ask_generation: 0,
            pending_session_discards: Vec::new(),
            processes_generation: 0,
            sidebar_processes: Vec::new(),
            sidebar_processes_rev: 0,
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
            effort_track_bounds: Rc::new(std::cell::Cell::new(None)),
            effort_drag_active: false,
            effort_drag_t: None,
            connection_popup_visible: false,
            connection_popup_mounted: false,
            connection_popup_shown_once: false,
            connection_popup_generation: 0,
            toast_message: None,
            toast_generation: 0,
            feed_scrolled_up,
            feed_scroll_anim: None,
            action_bar_handlers: Rc::new(std::cell::RefCell::new(HashMap::new())),
            home_transition_dir: None,
            home_transition_needs_start: false,
            home_workspace_bounds: Rc::new(std::cell::Cell::new(None)),
            home_composer_bounds: Rc::new(std::cell::Cell::new(None)),
            session_composer_bounds: Rc::new(std::cell::Cell::new(None)),
            transition_session_height: Rc::new(std::cell::Cell::new(None)),
            right_sidebar_force_open: false,
        };
        view.sync_context_thresholds();
        view.start_event_pump(cx);
        view.start_git_branch_lookup(cx);
        view.preload_notebooks_store(cx);
        view.refresh_cloud_status(cx);
        view.maybe_trigger_startup_connected_popup(cx);
        cx.set_global(KeybindCaptureTarget(Some(cx.entity().downgrade())));
        view
    }

    fn save_desktop_preferences(&mut self) -> Result<(), String> {
        if self.persist_preferences {
            self.preferences.save()
        } else {
            Ok(())
        }
    }

    fn persist_team_selection(&mut self) {
        self.preferences.team_id = self.team_workspace.team_id.clone();
        self.preferences.project_session_id = self.team_workspace.project_session_id.clone();
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save Teams selection: {error}");
        }
    }

    fn configured_extension_theme(&self) -> HermesTheme {
        let selected = self
            .applied_extension_theme
            .as_ref()
            .and_then(|(extension_id, theme_id)| {
                self.extension_presentation
                    .themes
                    .iter()
                    .find(|theme| &theme.extension_id == extension_id && &theme.id == theme_id)
            });
        HermesTheme::configured_with_text_scale(
            self.preferences.theme,
            self.preferences.density,
            self.preferences.text_size,
        )
            .with_extension_colors(&selected.map(|theme| theme.colors.clone()).unwrap_or_default())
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
                !self.extension_presentation.themes.iter().any(|theme| {
                    &theme.extension_id == extension_id && &theme.id == theme_id
                })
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
                motion::MotionPolicy::new(
                    self.preferences.motion.is_reduced(motion::reduced_motion()),
                ),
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

    fn prepare_team_request(
        &self,
        action: TeamAction,
    ) -> Result<PreparedTeamRequest, String> {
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
                Ok(PreparedTeamRequest::Connect { device_record_id, transport })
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
                                bridge.team_disconnect(&session_id, &device_record_id).await?;
                                Ok(TeamCommandResult::Mutated)
                            }
                            TeamAction::Handoff(target_device_id) => {
                                let status = bridge.team_handoff(hex_protocol::models::TeamHandoffParams {
                                    project_session_id: session_id.clone(),
                                    target_device_id,
                                }).await?;
                                team_loaded(&bridge, &session_id, status).await
                            }
                            TeamAction::Approve(ref request_id) | TeamAction::Deny(ref request_id) => {
                                let decision = if matches!(action, TeamAction::Approve(_)) { "APPROVE" } else { "DENY" };
                                bridge.team_approval_respond(hex_protocol::models::TeamApprovalRespondParams {
                                    project_session_id: session_id.clone(),
                                    request_id: request_id.clone(),
                                    decision: decision.into(),
                                }).await?;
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
                        PreparedTeamRequest::Query(params) => {
                            bridge.team_peer_query(&session_id, params).await.map(TeamCommandResult::Query)
                        }
                        PreparedTeamRequest::OfferTask(params) => {
                            bridge.team_task_offer(&session_id, params).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::ClaimTask(params) => {
                            bridge.team_task_claim(&session_id, params).await.map(TeamCommandResult::Claim)
                        }
                        PreparedTeamRequest::VaultPush(params) => {
                            bridge.vault_push(params).await.map(TeamCommandResult::Transfer)
                        }
                        PreparedTeamRequest::VaultPull(params) => {
                            bridge.vault_pull(params).await.map(TeamCommandResult::Transfer)
                        }
                        PreparedTeamRequest::VaultActivate(provider) => {
                            bridge.vault_activate(&provider).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                        PreparedTeamRequest::Conflicts => {
                            bridge.team_conflict_report(&session_id).await.map(TeamCommandResult::Conflicts)
                        }
                        PreparedTeamRequest::Connect { device_record_id, transport } => {
                            bridge.team_connect(&session_id, &device_record_id, &transport).await?;
                            Ok(TeamCommandResult::Mutated)
                        }
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                view.team_workspace.busy = false;
                if !view.team_workspace.matches_selection(&selected_team_id, &selected_session_id) {
                    return;
                }
                match result {
                    Ok(Ok(TeamCommandResult::Status(status))) => {
                        view.team_workspace.apply_status(status)
                    }
                    Ok(Ok(TeamCommandResult::Loaded { status, tasks, vault })) => {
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
            self.cloud_tasks.fail(
                "Runtime offline — connect HEX to inspect cloud tasks.".to_string(),
            );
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
            self.cloud_tasks.fail(
                "Runtime offline — connect HEX to inspect cloud tasks.".to_string(),
            );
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
                    Err(error) => {
                        view.cloud_tasks.fail(format!("Cloud task fetch aborted: {error}"))
                    }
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
            cx.background_executor()
                .timer(Duration::from_secs(5))
                .await;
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
            self.cloud_tasks.fail(
                "Runtime offline — connect HEX to queue cloud tasks.".to_string(),
            );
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
            self.cloud_tasks.fail(
                "Runtime offline — connect HEX to cancel cloud tasks.".to_string(),
            );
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
        self.shell.composer.model_pill.set_reasoning_effort(effort);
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

    fn notify_approval_needed(&mut self, tool_name: &str, command: &str, description: Option<&str>) {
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
    fn notification_count(&self) -> usize {
        let approvals = if self.preferences.approval_badges {
            self.pending_approval_count()
        } else {
            0
        };
        let updates = if self.preferences.update_badges
            && self.update_notification_line().is_some()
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
            self.add_project_via_picker(cx);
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
        let Some(index) = self.shell.feed.messages.iter().position(|item| {
            matches!(item.as_ref(), MessageItem::User(card) if card.id == message_id)
        }) else {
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
                    Ok(Ok(resp)) => {
                        view.adopt_forked_session(resp, items, seed, prompt, title, cx)
                    }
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
        self.shell
            .sidebar
            .add_session(SessionItem::new(id.clone(), title.clone()).with_model(resp.model.clone()));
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
                    },
                );
                view.turn_assistants.insert(session_id.clone(), assistant_id);
                view.running_turns.insert(session_id.clone());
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
        self.shell
            .sidebar
            .add_session(SessionItem::new(session_id.clone(), title).with_model(model.clone()));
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
            let was_running = self.running_turns.remove(&id);
            self.pop_cached_session(&id);
            self.turn_assistants.remove(&id);
            self.discard_runtime_session(id, was_running, cx);
        }
        cx.notify();
    }

    fn discard_runtime_session(&mut self, session_id: String, cancel: bool, cx: &mut Context<Self>) {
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
                let outcome = Self::gateway_tool_text(res)
                    .and_then(|text| parse_terminal_output(&text));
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
            cx.background_executor()
                .timer(Duration::from_secs(2))
                .await;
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
            cx.background_executor()
                .timer(Duration::from_secs(3))
                .await;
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

    fn open_changes_modal(&mut self, cx: &mut Context<Self>) {
        if self.workspace.as_os_str().is_empty() || !self.workspace.is_dir() {
            self.shell
                .feed
                .add_system_notice("Open a project before reviewing changes.");
            cx.notify();
            return;
        }
        let branch = self.shell.sidebar.git_branch.clone();
        let branch = if branch == "no git" { String::new() } else { branch };
        self.shell.open_changes(ChangesModal::loading(branch));
        self.reload_changes(cx);
    }

    fn reload_changes(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || git_review::load_changes(&ws))
                .await;
            this.update(cx, |view, cx| {
                if !matches!(view.shell.active_modal, ActiveModal::Changes(_)) {
                    return;
                }
                match res {
                    Ok(Ok(entries)) => {
                        if let ActiveModal::Changes(modal) = &mut view.shell.active_modal {
                            modal.set_entries(entries);
                        }
                        view.load_selected_change_diff(cx);
                    }
                    Ok(Err(err)) => {
                        if let ActiveModal::Changes(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(err));
                        }
                    }
                    Err(err) => {
                        if let ActiveModal::Changes(modal) = &mut view.shell.active_modal {
                            modal.set_error(Some(format!("git task aborted: {err}")));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn load_selected_change_diff(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = (match &self.shell.active_modal {
            ActiveModal::Changes(modal) => modal.selected_entry().cloned(),
            _ => None,
        }) else {
            return;
        };
        let path = entry.path.clone();
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || git_review::file_diff(&ws, &entry))
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Changes(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(diff)) => modal.set_diff(path, diff),
                        Ok(Err(err)) => {
                            modal.diff_loading = false;
                            modal.error = Some(err);
                        }
                        Err(err) => {
                            modal.diff_loading = false;
                            modal.error = Some(format!("git task aborted: {err}"));
                        }
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn execute_changes_interaction(
        &mut self,
        interaction: ChangesInteraction,
        cx: &mut Context<Self>,
    ) {
        match interaction {
            ChangesInteraction::Select(index) => {
                let reload = match &mut self.shell.active_modal {
                    ActiveModal::Changes(modal) => modal.activate(index),
                    _ => return,
                };
                if reload {
                    self.load_selected_change_diff(cx);
                }
                cx.notify();
            }
            ChangesInteraction::Toggle(index) => {
                if let ActiveModal::Changes(modal) = &mut self.shell.active_modal {
                    modal.toggle_included(index);
                }
                cx.notify();
            }
            ChangesInteraction::Commit => self.commit_changes(cx),
            ChangesInteraction::Close => {
                if let ActiveModal::Changes(modal) = &self.shell.active_modal {
                    if modal.busy {
                        return;
                    }
                }
                self.shell.dismiss_modal();
                cx.notify();
            }
        }
    }

    fn commit_changes(&mut self, cx: &mut Context<Self>) {
        let (message, paths) = match &self.shell.active_modal {
            ActiveModal::Changes(modal) => (modal.message.trim().to_string(), modal.included_paths()),
            _ => return,
        };
        let validation = if message.is_empty() {
            Some("Write a commit message first.".to_string())
        } else if paths.is_empty() {
            Some("Select at least one changed file.".to_string())
        } else {
            None
        };
        if let Some(error) = validation {
            if let ActiveModal::Changes(modal) = &mut self.shell.active_modal {
                modal.error = Some(error);
            }
            cx.notify();
            return;
        }
        if let ActiveModal::Changes(modal) = &mut self.shell.active_modal {
            if modal.busy {
                return;
            }
            modal.busy = true;
            modal.error = None;
        }
        cx.notify();
        let ws = self.workspace.clone();
        let rt = self.rt.clone();
        let subject = message.lines().next().unwrap_or_default().to_string();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn_blocking(move || git_review::commit(&ws, &message, &paths))
                .await;
            this.update(cx, |view, cx| {
                if !matches!(view.shell.active_modal, ActiveModal::Changes(_)) {
                    return;
                }
                match res {
                    Ok(Ok(hash)) => {
                        view.shell.dismiss_modal();
                        view.shell.feed.add_system_notice(format!(
                            "Committed {hash}{}{subject}",
                            if subject.is_empty() { "" } else { ": " },
                        ));
                        view.start_git_branch_lookup(cx);
                    }
                    Ok(Err(err)) => {
                        if let ActiveModal::Changes(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            modal.error = Some(err);
                        }
                    }
                    Err(err) => {
                        if let ActiveModal::Changes(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            modal.error = Some(format!("git task aborted: {err}"));
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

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
                .spawn_blocking(move || git_checkpoints::capture(&ws, &session, "Manual checkpoint"))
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
                        view.shell.feed.add_system_notice(format!("Restore failed: {err}"));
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
                .spawn(async move { bridge.session_subagents(&session_id).await.map(|v| (session_id, v)) })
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
    // Backend lifecycle
    // ------------------------------------------------------------------

    fn provider_for_model(&self, model_id: &str, reported_provider: String) -> String {
        let reported_provider = reported_provider.trim().to_string();
        if !reported_provider.is_empty() {
            return reported_provider;
        }

        self.model_catalog
            .iter()
            .find(|model| model.id == model_id)
            .map(|model| model.provider.trim().to_string())
            .filter(|provider| !provider.is_empty())
            .unwrap_or_else(|| {
                if self.current_model == model_id {
                    self.current_provider.clone()
                } else {
                    String::new()
                }
            })
    }

    fn update_model_identity(&mut self, model_id: String, provider: String) {
        let model_id = model_id.trim().to_string();
        let provider = provider.trim().to_string();
        let label = model_display_name(&model_id, &provider, &self.model_catalog);
        self.current_model = model_id.clone();
        self.model_id = (!model_id.is_empty()).then(|| model_id.clone());
        self.current_provider = provider;
        self.shell
            .composer
            .model_pill
            .set_model(self.current_provider.clone(), label.clone());
        self.shell.sidebar.provider_status.provider_name = self.current_provider.clone();
        self.shell.sidebar.provider_status.model_name = label;
        if let Some(active_id) = &self.shell.active_session_id {
            if let Some(item) = self
                .shell
                .sidebar
                .session_list
                .sessions
                .iter_mut()
                .find(|session| &session.id == active_id)
            {
                item.model_name = Some(model_id);
            }
        }
    }

    fn apply_model_catalog(&mut self, catalog: ModelCatalog, preserve_home_draft: bool) {
        let entries = catalog
            .models
            .iter()
            .map(ModelEntry::from_catalog)
            .collect::<Vec<_>>();
        let active_model = catalog.active_model.trim().to_string();
        let reported_provider = catalog.provider.trim().to_string();
        let matched_provider = entries
            .iter()
            .find(|model| {
                model.id == active_model
                    && (reported_provider.is_empty()
                        || model.provider.trim() == reported_provider)
            })
            .map(|model| model.provider.clone())
            .unwrap_or_default();
        self.model_catalog = entries.clone();
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.set_model_catalog(entries.clone());
        }
        if !entries.is_empty() && self.preferences.cached_models != entries {
            self.preferences.cached_models = entries;
            let _ = self.save_desktop_preferences();
        }

        if active_model.is_empty()
            || (preserve_home_draft && self.draft_model_manual && self.model_id.is_some())
        {
            return;
        }

        let provider = self.provider_for_model(
            &active_model,
            if !reported_provider.is_empty() {
                reported_provider
            } else {
                matched_provider
            },
        );
        self.update_model_identity(active_model, provider);
    }

    fn request_model_identity(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            if self.current_model.is_empty() {
                self.shell.composer.model_pill.set_loading();
            }
            return;
        }

        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        let generation = self.model_identity_generation;
        let session_id = self.shell.active_session_id.clone();
        let sid = session_id.clone().unwrap_or_else(|| "default".to_string());
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.list_models(&sid).await }).await;
            this.update(cx, |view, cx| {
                if view.model_identity_generation != generation
                    || view.shell.active_session_id != session_id
                {
                    return;
                }

                match res {
                    Ok(Ok(catalog)) => {
                        view.apply_model_catalog(catalog, session_id.is_none());
                    }
                    Ok(Err(_)) | Err(_) => {
                        let model = view.current_model.clone();
                        let provider = view.current_provider.clone();
                        view.update_model_identity(model, provider);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn start_backend(&mut self, cx: &mut Context<Self>) {
        if !self.harness.is_hex_active() {
            // Non-HEX harnesses connect lazily on their first session; the HEX
            // runtime is not required for them.
            let name = self.harness.active_instance_name();
            self.shell.composer.model_pill.set_model(name.clone(), "agent");
            self.shell.sidebar.provider_status.provider_name = name;
            self.shell.sidebar.provider_status.state = ProviderState::Connected;
            self.shell.sidebar.provider_status.model_name.clear();
            self.apply_harness_gating(cx);
            self.sync_transport_state();
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            if !bridge.is_connected() {
                let b = bridge.clone();
                let res = rt.spawn(async move { b.connect_auto().await }).await;
                if !matches!(res, Ok(Ok(()))) {
                    this.update(cx, |view, cx| {
                        view.shell
                            .composer
                            .model_pill
                            .set_model("HEX", "not connected");
                        let message = "Could not connect to the HEX runtime. Install it (install.sh) or start `hex acp`; retrying automatically.".to_string();
                        view.home_connection_error = Some(message.clone());
                        view.shell.feed.add_system_notice(message);
                        view.begin_supervision(cx);
                    })
                    .ok();
                    return;
                }
            }
            this.update(cx, |view, cx| {
                view.shell.composer.model_pill.set_loading();
                view.shell.sidebar.provider_status.model_name.clear();
                view.sync_transport_state();
                view.maybe_trigger_startup_connected_popup(cx);
                if !view.workspace.as_os_str().is_empty() {
                    view.refresh_session_list(cx);
                }
                view.refresh_projects_and_sessions(cx);
                view.request_model_identity(cx);
                view.refresh_model_config(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// B28: supervise the transport after any loss. One loop at a time;
    /// exponential backoff until connected, then explicit session recovery.
    fn begin_supervision(&mut self, cx: &mut Context<Self>) {
        if self.supervisor_active {
            return;
        }
        self.supervisor_active = true;
        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        self.shell.sidebar.provider_status.state = ProviderState::Reconnecting;
        cx.notify();

        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let b = bridge.clone();
            let reconnected = rt
                .spawn(async move {
                    b.reconnect_with_backoff(Duration::from_secs(30)).await;
                })
                .await
                .is_ok();
            if !reconnected {
                return;
            }
            this.update(cx, |view, cx| {
                view.supervisor_active = false;
                view.shell
                    .feed
                    .add_system_notice("Reconnected to the HEX runtime.");
                view.recover_session(cx);
            })
            .ok();
        })
        .detach();
    }

    /// After a reconnect the backend may be a fresh process: restore the
    /// previous session from durable history, or return to a local Home draft.
    fn recover_session(&mut self, cx: &mut Context<Self>) {
        let generation = self.begin_session_navigation();
        let Some(previous) = self.shell.active_session_id.clone() else {
            self.shell.sidebar.provider_status.state = ProviderState::Connected;
            self.maybe_trigger_startup_connected_popup(cx);
            if !self.workspace.as_os_str().is_empty() {
                self.refresh_session_list(cx);
            }
            self.refresh_projects_and_sessions(cx);
            if self.model_id.is_none() {
                self.request_model_identity(cx);
            }
            cx.notify();
            return;
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let b = bridge.clone();
            let restored = match rt
                .spawn(async move { b.load_session_paged(&previous).await })
                .await
            {
                Ok(Ok(load)) => {
                    let feed = build_restored_feed(&bridge, &rt, &load).await;
                    Some((load, feed))
                }
                _ => None,
            };
            this.update(cx, |view, cx| {
                if view.session_load_generation != generation {
                    return;
                }
                if let Some((load, feed)) = restored {
                    view.adopt_loaded_session(load, feed, cx);
                } else {
                    view.clear_session_transition(cx);
                    view.show_home = true;
                    view.shell.active_session_id = None;
                    view.shell.sidebar.session_list.selected_session_id = None;
                    view.shell.feed = MessageFeed::new();
                    view.force_feed_resync();
                    view.home_connection_error = Some(
                        "Reconnected, but the previous conversation could not be restored. Your draft is still here.".to_string(),
                    );
                    view.sync_transport_state();
                }
                view.refresh_session_list(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetch registered projects from `Harness` (`project/list`), auto-select an
    /// initialized project when none is active (avoiding uninitialized repos like
    /// `Hex-App`), and populate sessions for the active project.
    fn refresh_projects_and_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    tokio::time::timeout(Duration::from_secs(3), bridge.project_list()).await
                })
                .await;
            this.update(cx, |view, cx| {
                let Ok(Ok(Ok(resp))) = res else {
                    if !view.workspace.as_os_str().is_empty()
                        && view.shell.sidebar.session_list.sessions.is_empty()
                    {
                        view.refresh_session_list(cx);
                    }
                    return;
                };

                view.shell.sidebar.projects = resp
                    .projects
                    .iter()
                    .map(|p| SidebarProject {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        path: p.path.clone(),
                        stack: p.stack.clone(),
                        is_cloud: crate::ui::sidebar::is_cloud_project_location(&p.path, &p.stack),
                    })
                    .collect();
                view.shell.sidebar.active_project_is_cloud = view.shell.sidebar.active_project_is_cloud();

                let current_empty = view.workspace.as_os_str().is_empty();
                let current_matches_registered = !current_empty
                    && resp.projects.iter().any(|p| {
                        std::path::Path::new(&p.path) == view.workspace.as_path()
                    });

                if current_empty || (!resp.initialized && !current_matches_registered) {
                    if let Some(first) = resp.projects.first() {
                        view.switch_project(first.path.clone(), cx);
                        return;
                    } else if resp.initialized && !resp.active_workspace.is_empty() {
                        view.apply_active_workspace(PathBuf::from(&resp.active_workspace), cx);
                    } else {
                        view.shell.sidebar.has_active_project = false;
                        view.shell.sidebar.active_project_path = None;
                        view.shell.sidebar.set_workspace("No project", "");
                        cx.notify();
                        return;
                    }
                } else if !current_empty {
                    let ws_path = view.workspace.clone();
                    view.apply_active_workspace(ws_path, cx);
                }

                view.refresh_session_list(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_active_workspace(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path_str = path.to_string_lossy().to_string();
        let name = self
            .shell
            .sidebar
            .projects
            .iter()
            .find(|p| p.path == path_str)
            .map(|p| p.name.clone())
            .or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| "Workspace".to_string());

        let is_cloud = self
            .shell
            .sidebar
            .projects
            .iter()
            .find(|p| p.path == path_str)
            .map(|p| p.is_cloud)
            .unwrap_or_else(|| crate::ui::sidebar::is_cloud_project_location(&path_str, ""));
        self.workspace = path.clone();
        self.bridge.set_workspace_root(Some(path));
        self.shell.sidebar.has_active_project = true;
        self.shell.sidebar.active_project_path = Some(path_str.clone());
        self.shell.sidebar.active_project_is_cloud = is_cloud;
        self.shell.sidebar.set_workspace(name, "…");
        self.start_git_branch_lookup(cx);

        if self.preferences.active_workspace != path_str {
            self.preferences.active_workspace = path_str.clone();
        }
        self.preferences.recent_projects.retain(|p| p != &path_str);
        self.preferences.recent_projects.insert(0, path_str);
        self.preferences.recent_projects.truncate(12);
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save active workspace preference: {error}");
        }
    }

    #[doc(hidden)]
    pub fn apply_active_workspace_for_test(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.apply_active_workspace(path, cx);
    }

    fn add_project_via_picker(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Add HEX Project")
            .pick_folder();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let Some(folder) = dialog.await else {
                return;
            };
            let path = folder.path().to_path_buf();
            let path_str = path.to_string_lossy().to_string();
            let res = rt
                .spawn(async move { bridge.project_add(&path_str, None, true).await })
                .await;
            this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(resp)) => {
                        view.reset_workspace_sessions(cx);
                        let active = PathBuf::from(&resp.active_workspace);
                        if !view.shell.sidebar.projects.iter().any(|p| p.path == resp.project.path)
                        {
                            view.shell.sidebar.projects.insert(
                                0,
                                SidebarProject {
                                    id: resp.project.id.clone(),
                                    name: resp.project.name.clone(),
                                    path: resp.project.path.clone(),
                                    stack: resp.project.stack.clone(),
                                    is_cloud: crate::ui::sidebar::is_cloud_project_location(
                                        &resp.project.path,
                                        &resp.project.stack,
                                    ),
                                },
                            );
                        }
                        view.apply_active_workspace(active, cx);
                        view.refresh_projects_and_sessions(cx);
                        view.request_model_identity(cx);
                    }
                    Ok(Err(err)) => {
                        view.home_connection_error = Some(format!("Could not add project: {err}"));
                        view.shell
                            .feed
                            .add_system_notice(format!("Could not add project: {err}"));
                    }
                    Err(err) => {
                        view.home_connection_error =
                            Some(format!("Add project task aborted: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reset_workspace_sessions(&mut self, cx: &mut Context<Self>) {
        self.begin_session_navigation();
        self.clear_session_transition(cx);
        self.sessions.clear();
        self.tab_sessions.clear();
        self.unread_tabs.clear();
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs = vec![BrowserTab::NewTab {
            id: tab_id,
            harness_id: self.harness.active_id().as_str().to_string(),
        }];
        self.active_tab_index = 0;
        self.pending_planning.clear();
        self.planning = PlanningState::default();
        self.todos_expanded = true;
        self.session_mode = SessionMode::Agent;
        self.shell.active_session_id = None;
        self.shell.sidebar.session_list.sessions.clear();
        self.shell.sidebar.session_list.selected_session_id = None;
        self.shell.feed = MessageFeed::new();
        self.force_feed_resync();
        self.reset_editor(cx);
        self.attachments.clear();
        self.outgoing_attachments.clear();
        let was_chat = !self.show_home;
        self.pending_home_prompt = None;
        self.show_home = true;
        if was_chat {
            self.trigger_chat_to_home_transition();
        }
        self.show_notebooks = false;
        self.shell.sidebar.notebooks_active = false;
        self.show_teams = false;
        self.shell.sidebar.team_active = false;
        self.show_extensions = false;
        self.shell.sidebar.extensions_active = false;
        self.show_tasks = false;
        self.shell.sidebar.tasks_active = false;
    }

    fn switch_project(&mut self, path_or_id: String, cx: &mut Context<Self>) {
        if !self.running_turns.is_empty() {
            self.shell
                .feed
                .add_system_notice("Finish or cancel the running turn before switching projects.");
            cx.notify();
            return;
        }
        if !self.bridge.is_connected() {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.project_switch(&path_or_id).await })
                .await;
            this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(resp)) => {
                        view.reset_workspace_sessions(cx);
                        view.apply_active_workspace(PathBuf::from(&resp.active_workspace), cx);
                        if view.show_home && view.session_mode == SessionMode::Chat {
                            view.set_session_mode(view.last_project_mode, cx);
                        }
                        view.refresh_session_list(cx);
                        view.request_model_identity(cx);
                    }
                    Ok(Err(err)) => {
                        view.home_connection_error =
                            Some(format!("Could not switch project: {err}"));
                        view.shell
                            .feed
                            .add_system_notice(format!("Could not switch project: {err}"));
                    }
                    Err(err) => {
                        view.home_connection_error =
                            Some(format!("Switch project task aborted: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn remove_project(&mut self, path_or_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.project_remove(&path_or_id).await })
                .await;
            this.update(cx, |view, cx| {
                if let Ok(Ok(resp)) = res {
                    view.shell.sidebar.projects = resp
                        .projects
                        .iter()
                        .map(|p| SidebarProject {
                            id: p.id.clone(),
                            name: p.name.clone(),
                            path: p.path.clone(),
                            stack: p.stack.clone(),
                            is_cloud: crate::ui::sidebar::is_cloud_project_location(
                                &p.path,
                                &p.stack,
                            ),
                        })
                        .collect();
                    view.shell.sidebar.active_project_is_cloud =
                        view.shell.sidebar.active_project_is_cloud();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Populate the sidebar with durable backend sessions (including inactive
    /// on-disk ones) so they can be resumed. Never adopts or loads transcripts.
    fn refresh_session_list(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        self.session_list_generation = self.session_list_generation.wrapping_add(1);
        self.title_hydration_attempted.clear();
        let generation = self.session_list_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.list_sessions().await }).await;
            let Ok(Ok(items)) = res else {
                return;
            };
            this.update(cx, |view, cx| {
                if view.session_list_generation != generation {
                    return;
                }
                let active_id = view.shell.active_session_id.clone();
                let mut listed_ids = HashSet::new();
                let mut sessions = Vec::new();
                for item in items {
                    if view.notebooks_workspace.owns_acp_session(&item.session_id) {
                        continue;
                    }
                    let backend_title = item
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|title| !title.is_empty())
                        .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "));
                    if item.turns == 0
                        && backend_title.is_none()
                        && active_id.as_deref() != Some(item.session_id.as_str())
                    {
                        continue;
                    }
                    let existing = view
                        .shell
                        .sidebar
                        .session_list
                        .sessions
                        .iter()
                        .find(|session| session.id == item.session_id)
                        .cloned();
                    let created_at = item
                        .created_at
                        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
                        .or_else(|| existing.as_ref().and_then(|session| session.created_at));
                    let updated_at = item
                        .updated_at
                        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
                        .or_else(|| existing.as_ref().and_then(|session| session.updated_at))
                        .or(created_at);
                    let title_is_explicit = backend_title.is_some()
                        || existing
                            .as_ref()
                            .map(|session| session.title_is_explicit)
                            .unwrap_or(false);
                    let title = backend_title
                        .or_else(|| {
                            existing
                                .as_ref()
                                .map(|session| session.title.clone())
                                .filter(|title| !title.trim().is_empty() && title != "Untitled chat")
                        })
                        .unwrap_or_else(|| "Untitled chat".to_string());
                    let mut session = SessionItem::with_optional_timestamps(
                        item.session_id.clone(),
                        title,
                        created_at,
                        updated_at,
                    )
                    .with_pinned(item.pinned)
                    .with_model(item.model.clone())
                    .with_cwd(item.cwd.clone());
                    session.is_archived = item.archived;
                    session.message_count = item.turns;
                    session.title_is_explicit = title_is_explicit;
                    listed_ids.insert(item.session_id.clone());
                    sessions.push(session);
                }
                if let Some(active_id) = active_id {
                    if !listed_ids.contains(&active_id) {
                        if let Some(active) = view
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter()
                            .find(|session| session.id == active_id)
                            .cloned()
                        {
                            listed_ids.insert(active_id);
                            sessions.push(active);
                        }
                    }
                }
                // Preserve non-HEX sessions (Claude, Codex, ACP) that the HEX
                // runtime's `session/list` does not know about.
                let existing_non_hex: Vec<SessionItem> = view
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .filter(|session| {
                        !listed_ids.contains(&session.id)
                            && !view.harness.is_hex_session(&session.id)
                    })
                    .cloned()
                    .collect();
                for session in existing_non_hex {
                    listed_ids.insert(session.id.clone());
                    sessions.push(session);
                }
                sessions.sort_by(|a, b| {
                    b.is_pinned
                        .cmp(&a.is_pinned)
                        .then_with(|| b.effective_timestamp().cmp(&a.effective_timestamp()))
                        .then_with(|| a.id.cmp(&b.id))
                });
                view.shell.sidebar.session_list.sessions = sessions;
                view.shell.sidebar.session_list.selected_session_id = view
                    .shell
                    .active_session_id
                    .clone()
                    .filter(|id| listed_ids.contains(id));
                let stale: Vec<String> = view
                    .sessions
                    .iter()
                    .filter(|(id, _)| {
                        !listed_ids.contains(*id) && view.harness.is_hex_session(id)
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in stale {
                    view.forget_session_state(&id);
                    view.sessions.pop(&id);
                }
                view.schedule_session_title_hydration(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn schedule_session_title_hydration(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let available = SESSION_TITLE_HYDRATION_CONCURRENCY
            .saturating_sub(self.title_hydration_in_flight.len());
        if available == 0 {
            return;
        }
        let candidates: Vec<String> = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .filter(|session| {
                !session.title_is_explicit
                    && session.message_count > 0
                    && is_placeholder_session_title(&session.title)
            })
            .filter(|session| {
                !self.title_hydration_in_flight.contains(&session.id)
                    && !self.title_hydration_attempted.contains(&session.id)
            })
            .take(available)
            .map(|session| session.id.clone())
            .collect();
        for session_id in candidates {
            self.start_session_title_hydration(session_id, cx);
        }
    }

    fn start_session_title_hydration(&mut self, session_id: String, cx: &mut Context<Self>) {
        self.title_hydration_in_flight.insert(session_id.clone());
        self.title_hydration_attempted.insert(session_id.clone());
        let revision = self
            .session_title_revisions
            .get(&session_id)
            .copied()
            .unwrap_or(0);
        let generation = self.session_list_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let request_session = session_id.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .history_content_page(&request_session, 0, "prompt", 0)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                let current_revision = view
                    .session_title_revisions
                    .get(&session_id)
                    .copied()
                    .unwrap_or(0);
                let has_pending_title = view
                    .pending_inferred_session_titles
                    .contains_key(&session_id);
                let needs_title = view
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .find(|session| session.id == session_id)
                    .map(|session| {
                        !session.title_is_explicit
                            && session.message_count > 0
                            && (is_placeholder_session_title(&session.title) || has_pending_title)
                    })
                    .unwrap_or(false);
                if current_revision == revision && needs_title {
                    if let Some(title) = view.pending_inferred_session_titles.remove(&session_id) {
                        view.persist_inferred_session_title(&session_id, title, cx);
                    } else if view.session_list_generation == generation {
                        if let Ok(Ok(page)) = res {
                            let title = session_title_from_prompt(&page.content);
                            if title != "Untitled chat" {
                                view.persist_inferred_session_title(&session_id, title, cx);
                            } else {
                                view.title_hydration_in_flight.remove(&session_id);
                            }
                        } else {
                            view.title_hydration_in_flight.remove(&session_id);
                        }
                    } else {
                        view.title_hydration_in_flight.remove(&session_id);
                    }
                } else {
                    view.pending_inferred_session_titles.remove(&session_id);
                    view.title_hydration_in_flight.remove(&session_id);
                }
                view.schedule_session_title_hydration(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn persist_inferred_session_title(
        &mut self,
        session_id: &str,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.llm_titled_sessions.contains(session_id)
            || self.explicitly_renamed_sessions.contains(session_id)
        {
            self.title_hydration_in_flight.remove(session_id);
            return;
        }
        let revision = self
            .session_title_revisions
            .get(session_id)
            .copied()
            .unwrap_or(0);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let sid = session_id.to_string();
        let request_sid = sid.clone();
        let request_title = title;
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.rename_session(&request_sid, &request_title).await })
                .await;
            this.update(cx, |view, cx| {
                view.title_hydration_in_flight.remove(&sid);
                let pending_title = view.pending_inferred_session_titles.get(&sid).cloned();
                let current_revision = view
                    .session_title_revisions
                    .get(&sid)
                    .copied()
                    .unwrap_or(0);
                if current_revision == revision {
                    let confirmed_title = match &res {
                        Ok(Ok(resp)) if !resp.title.trim().is_empty() => Some(resp.title.clone()),
                        _ => None,
                    };
                    if let Some(response_title) = &confirmed_title {
                        if let Some(session) = view
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter_mut()
                            .find(|session| session.id == sid)
                        {
                            if !session.title_is_explicit
                                && (is_placeholder_session_title(&session.title)
                                    || session.title == response_title.as_str())
                            {
                                session.title = response_title.clone();
                            }
                        }
                    }
                    if let Some(pending_title) = pending_title {
                        let needs_title = view
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter()
                            .find(|session| session.id == sid)
                            .map(|session| {
                                !session.title_is_explicit
                                    && (is_placeholder_session_title(&session.title)
                                        || session.title == pending_title)
                            })
                            .unwrap_or(false);
                        if needs_title
                            && confirmed_title.as_deref() != Some(pending_title.as_str())
                            && view.title_hydration_in_flight.insert(sid.clone())
                        {
                            view.title_hydration_attempted.insert(sid.clone());
                            view.persist_inferred_session_title(&sid, pending_title, cx);
                        } else {
                            view.pending_inferred_session_titles.remove(&sid);
                        }
                    }
                } else {
                    view.pending_inferred_session_titles.remove(&sid);
                }
                view.schedule_session_title_hydration(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_event_pump(&mut self, cx: &mut Context<Self>) {
        // Drain every installed harness through one merged stream.
        let mut rx = self.harness.subscribe();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| loop {
            let first = match rx.recv().await {
                Some(event) => event,
                None => break,
            };
            let mut batch = vec![first];
            rt.spawn(async { tokio::time::sleep(Duration::from_millis(16)).await })
                .await
                .ok();
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        let coalesced = batch
                            .last_mut()
                            .is_some_and(|last| last.coalesce(&event));
                        if !coalesced {
                            batch.push(event);
                        }
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
            if this
                .update(cx, |view, cx| view.route_events(batch, cx))
                .is_err()
            {
                break;
            }
            if rx.is_closed() {
                break;
            }
        })
        .detach();
    }

    fn route_events(&mut self, events: Vec<AcpEvent>, cx: &mut Context<Self>) {
        let before = (
            self.shell.feed.revision(),
            self.shell.composer.is_streaming,
            self.shell.composer.token_gauge.current_tokens,
            self.shell.composer.token_gauge.max_tokens,
            self.session_mode,
            self.shell.sidebar.provider_status.state,
            std::mem::discriminant(&self.shell.active_modal),
            self.shell.modal_queue.len(),
            self.supervisor_active,
            self.quick_ask_revision(),
        );
        let provider_updated = events.iter().any(|event| {
            matches!(
                event,
                AcpEvent::Connected { .. } | AcpEvent::StatusUpdate { .. }
            )
        });
        for event in events {
            self.route_event(event, cx);
        }
        self.sync_transport_state();
        self.maybe_trigger_startup_connected_popup(cx);
        let after = (
            self.shell.feed.revision(),
            self.shell.composer.is_streaming,
            self.shell.composer.token_gauge.current_tokens,
            self.shell.composer.token_gauge.max_tokens,
            self.session_mode,
            self.shell.sidebar.provider_status.state,
            std::mem::discriminant(&self.shell.active_modal),
            self.shell.modal_queue.len(),
            self.supervisor_active,
            self.quick_ask_revision(),
        );
        if provider_updated || before != after {
            cx.notify();
        }
    }

    fn route_event(&mut self, event: AcpEvent, cx: &mut Context<Self>) {
        if let AcpEvent::Team(team_event) = &event {
            self.team_workspace.apply_event(team_event.clone());
            let selected = self.team_workspace.is_selected_event(team_event);
            let live_header = self.team_workspace.live_status().is_some();
            if selected && team_event.kind == "team/runtime_stopped" {
                self.team_workspace.mark_stopped();
            } else if selected
                && (self.show_teams || live_header || team_event.kind == "team/runtime_started")
                && matches!(
                    team_event.kind.as_str(),
                    "team/runtime_started"
                        | "team/lease_updated"
                        | "team/turn_committed"
                        | "team/activity"
                        | "team/peer_query_answered"
                        | "team/approval_requested"
                        | "team/approval_responded"
                )
            {
                self.run_team_action("refresh", cx);
            }
            cx.notify();
            return;
        }
        // Cloud account lifecycle pushes never belong to a session.
        if let AcpEvent::CloudAccount(cloud_event) = &event {
            let notice = match cloud_event.kind.as_str() {
                "account_logged_in" => format!(
                    "Signed in to HEX cloud{}",
                    cloud_event
                        .email
                        .as_deref()
                        .map(|e| format!(" as {e}"))
                        .unwrap_or_default(),
                ),
                "account_logged_out" => "Signed out of HEX cloud on this device.".to_string(),
                "account_registered" => "HEX cloud account created.".to_string(),
                "device_revoked" => format!(
                    "Device revoked: {}",
                    cloud_event.device_record_id.as_deref().unwrap_or("unknown")
                ),
                other => format!("Cloud event: {other}"),
            };
            self.shell.feed.add_system_notice(notice);
            self.refresh_cloud_status(cx);
            return;
        }

        // Turn usage feeds the context gauge on the active session only; other
        // sessions keep their own state and are not rendered right now.
        if let AcpEvent::TurnUsage {
            session_id,
            input_tokens,
            output_tokens,
            context_limit,
            ..
        } = &event
        {
            if self.notebooks_workspace.owns_acp_session(session_id) {
                return;
            }
            self.record_turn_usage(session_id, *input_tokens, *output_tokens, *context_limit);
            return;
        }

        let session_id = match &event {
            AcpEvent::TokenChunk { session_id, .. }
            | AcpEvent::ThoughtChunk { session_id, .. }
            | AcpEvent::TurnComplete { session_id }
            | AcpEvent::ToolCall { session_id, .. }
            | AcpEvent::ToolResult { session_id, .. }
            | AcpEvent::PermissionRequest { session_id, .. }
            | AcpEvent::ApprovalRequest { session_id, .. }
            | AcpEvent::PlanEntries { session_id, .. }
            | AcpEvent::ModeOptions { session_id, .. }
            | AcpEvent::CurrentMode { session_id, .. }
            | AcpEvent::ModeChanged { session_id, .. }
            | AcpEvent::SessionTitleUpdated { session_id, .. }
            | AcpEvent::TodosUpdated { session_id, .. }
            | AcpEvent::PlanArtifactReady { session_id, .. }
            | AcpEvent::ClarificationRequested(ClarifyRequestNotification { session_id, .. }) => {
                Some(session_id.clone())
            }
            _ => None,
        };

        let Some(sid) = session_id else {
            if let AcpEvent::Connected {
                kind,
                server_name,
                server_version,
                ..
            } = &event
            {
                if *kind != hex_harness::HarnessKind::Hex {
                    self.shell.sidebar.provider_status.provider_name = server_name.clone();
                    self.shell.handle_acp_event(event);
                    self.sync_transport_state();
                    return;
                }
                self.server_version = Some(format!("{server_name} {server_version}"));
                self.refresh_extensions(cx);
                if !self.extensions_page.discovery_loaded {
                    self.search_extensions(false, cx);
                }
                // Sessions discarded while offline could not be deleted at the
                // runtime; clean them up now that the bridge is back.
                let pending_discards = std::mem::take(&mut self.pending_session_discards);
                for session_id in pending_discards {
                    self.discard_runtime_session(session_id, false, cx);
                }
                // Processes created before this window opened (or while it was
                // disconnected) must reach the rail without a running turn.
                self.reload_processes(cx);
                self.ensure_sidebar_process_poll(cx);
                if self.show_tasks
                    && self.cloud_tasks.signed_in
                    && !self.cloud_tasks.loaded
                    && !self.cloud_tasks.busy
                {
                    self.refresh_cloud_tasks(cx);
                }
            }
            if let AcpEvent::Disconnected { kind, reason } = &event {
                if *kind == hex_harness::HarnessKind::Hex {
                    self.shell.feed.add_system_notice(format!(
                        "Connection to the HEX runtime was lost ({reason}); reconnecting…"
                    ));
                    self.sidebar_processes.clear();
                    self.sidebar_processes_rev = self.sidebar_processes_rev.wrapping_add(1);
                    self.shell.handle_acp_event(event);
                    self.begin_supervision(cx);
                } else {
                    self.settle_harness_disconnect(*kind, reason, cx);
                }
                return;
            }
            if let AcpEvent::Diagnostic { kind, line } = &event {
                let history = self.harness_diagnostics.entry(*kind).or_default();
                history.push(line.clone());
                if history.len() > 64 {
                    let overflow = history.len() - 64;
                    history.drain(..overflow);
                }
                if *kind != hex_harness::HarnessKind::Hex
                    && (line.starts_with("Could not ")
                        || line.starts_with("unreadable ")
                        || line.contains("error")
                        || line.contains("Error"))
                {
                    self.shell.feed.add_system_notice(format!(
                        "{}: {line}",
                        kind.display_name()
                    ));
                    cx.notify();
                }
                return;
            }
            if let AcpEvent::Auth(state) = &event {
                if !state.signed_in {
                    if let Some(detail) = &state.detail {
                        self.shell.feed.add_system_notice(format!(
                            "{} authentication required: {detail}",
                            state.provider
                        ));
                    }
                }
                self.sync_transport_state();
                cx.notify();
                return;
            }
            if let AcpEvent::ExtensionsChanged { .. } = &event {
                let can_refresh = !matches!(
                    &self.shell.active_modal,
                    ActiveModal::Extensions(modal) if modal.busy
                );
                if can_refresh {
                    self.refresh_extensions(cx);
                    return;
                }
            }
            self.shell.handle_acp_event(event);
            self.sync_transport_state();
            return;
        };

        // Approvals belong to the window that owns their session. The bridge
        // broadcasts every event to every window, so other windows must not
        // surface a modal (or notification) for a session they never hosted;
        // those windows just keep streaming normally.
        if let AcpEvent::ApprovalRequest {
            approval_id,
            session_id,
            tool_name,
            risk_level,
            command,
            description,
            ..
        } = event
        {
            self.open_harness_approval(
                session_id,
                approval_id,
                tool_name,
                risk_level,
                command,
                description,
            );
            return;
        }

        if let AcpEvent::PermissionRequest {
            session_id,
            request_id,
            title,
            detail,
            options,
        } = event
        {
            let command = detail.clone().unwrap_or_else(|| title.clone());
            let description = if options.is_empty() {
                detail
            } else {
                let labels = options
                    .iter()
                    .map(|option| option.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ");
                Some(match detail {
                    Some(text) if !text.is_empty() => format!("{text}\nOptions: {labels}"),
                    _ => format!("Options: {labels}"),
                })
            };
            self.open_harness_approval(
                session_id,
                request_id,
                title,
                "R3".to_string(),
                command,
                description,
            );
            return;
        }

        if let AcpEvent::ModeOptions { session_id, modes } = event {
            self.session_mode_options.insert(session_id, modes);
            self.sync_transport_state();
            cx.notify();
            return;
        }

        if let AcpEvent::CurrentMode {
            session_id,
            mode_id,
        } = event
        {
            let mapped = match mode_id.as_str() {
                "plan" => SessionMode::Plan,
                "code" => SessionMode::Code,
                "chat" => SessionMode::Chat,
                _ => SessionMode::Agent,
            };
            self.apply_session_mode(&session_id, mapped);
            self.sync_transport_state();
            cx.notify();
            return;
        }

        if let AcpEvent::PlanEntries {
            session_id,
            entries,
        } = event
        {
            let todos = entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| TodoItem {
                    id: format!("plan_{index}"),
                    content: entry.content,
                    status: match entry.status {
                        hex_harness::PlanEntryStatus::Pending => {
                            hex_protocol::models::TodoStatus::Pending
                        }
                        hex_harness::PlanEntryStatus::InProgress => {
                            hex_protocol::models::TodoStatus::InProgress
                        }
                        hex_harness::PlanEntryStatus::Completed => {
                            hex_protocol::models::TodoStatus::Completed
                        }
                        hex_harness::PlanEntryStatus::Failed => {
                            hex_protocol::models::TodoStatus::Cancelled
                        }
                    },
                    parent: None,
                    updated_at: None,
                })
                .collect();
            self.apply_todo_snapshot(&session_id, todos);
            self.sync_transport_state();
            cx.notify();
            return;
        }

        if let AcpEvent::ModeChanged { session_id, mode } = &event {
            if self.notebooks_workspace.owns_acp_session(session_id) {
                return;
            }
            self.apply_session_mode(session_id, *mode);
            self.sync_transport_state();
            return;
        }

        if let AcpEvent::SessionTitleUpdated { session_id, title } = &event {
            if self.notebooks_workspace.owns_acp_session(session_id) {
                return;
            }
            let trimmed = title.trim();
            let already_titled = self.explicitly_renamed_sessions.contains(session_id)
                || self.llm_titled_sessions.contains(session_id)
                || self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .any(|session| {
                        session.id == *session_id
                            && session.title_is_explicit
                            && !is_placeholder_session_title(&session.title)
                    });
            if !trimmed.is_empty() && !already_titled {
                self.llm_titled_sessions.insert(session_id.clone());
                self.pending_inferred_session_titles.remove(session_id);
                self.title_hydration_in_flight.remove(session_id);
                let rev = self
                    .session_title_revisions
                    .entry(session_id.clone())
                    .or_insert(0);
                *rev += 1;
                if let Some(session) = self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                {
                    session.title = trimmed.to_string();
                    session.title_is_explicit = true;
                }
                cx.notify();
            }
            return;
        }

        match event {
            AcpEvent::TodosUpdated { session_id, todos } => {
                self.apply_todo_snapshot(&session_id, todos);
                self.sync_transport_state();
                cx.notify();
                return;
            }
            AcpEvent::PlanArtifactReady { session_id, plan } => {
                self.apply_plan_artifact(&session_id, plan);
                self.sync_transport_state();
                cx.notify();
                return;
            }
            AcpEvent::ClarificationRequested(request) => {
                self.apply_clarification_request(request);
                self.sync_transport_state();
                cx.notify();
                return;
            }
            _ => {}
        }

        if self.notebooks_workspace.owns_acp_session(&sid)
            && self.handle_notebook_acp_event(event.clone(), cx)
        {
            return;
        }

        let is_active = self.shell.active_session_id.as_deref() == Some(sid.as_str());
        let running = self.running_turns.contains(&sid);
        let turn_assistant = self.turn_assistants.get(&sid).cloned();
        // Elapsed reasoning time only when this notification ends the turn.
        let thought_elapsed = if matches!(event, AcpEvent::TurnComplete { .. }) {
            self.thought_starts
                .remove(&sid)
                .map(|t| t.elapsed().as_secs_f64())
        } else {
            None
        };
        // Stamp the reasoning clock before the feed borrow (same field can't
        // be touched while `feed` aliases into `self`).
        if matches!(event, AcpEvent::ThoughtChunk { .. }) {
            self.thought_starts
                .entry(sid.clone())
                .or_insert_with(Instant::now);
        }

        let mut refresh_git_after_event = false;
        let mut refresh_subagents_sid: Option<String> = None;
        {
            let feed: &mut MessageFeed = if is_active {
                &mut self.shell.feed
            } else if let Some(state) =
                Self::cached_session_mut_parts(&mut self.tab_sessions, &mut self.sessions, &sid)
            {
                &mut state.feed
            } else {
                self.sync_transport_state();
                return;
            };

            match event {
                AcpEvent::TokenChunk { text, .. } => {
                    let mut changed = false;
                    if let Some(assistant) = turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        // While the turn is running always append; after the
                        // authoritative response only fill a still-empty message
                        // (late deltas must not duplicate the final text).
                        if running || assistant.content.is_empty() {
                            assistant.content.push_str(&text);
                            changed = true;
                        }
                    } else if running {
                        if !feed.is_streaming {
                            feed.start_assistant_streaming();
                        }
                        feed.append_streaming_chunk(&text);
                    }
                    if changed {
                        feed.mark_changed();
                    }
                }
                AcpEvent::ThoughtChunk { text, .. } => {
                    if let Some(assistant) = turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        assistant.append_thought_chunk(&text);
                        feed.mark_changed();
                    }
                }
                AcpEvent::TurnComplete { session_id } => {
                    feed.finish_streaming();
                    if let Some(assistant) = turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        assistant.finish_work(thought_elapsed);
                        feed.mark_changed();
                    }
                    let sid = session_id.clone();
                    refresh_git_after_event = true;
                    refresh_subagents_sid = Some(sid);
                }
                AcpEvent::ToolCall {
                    session_id,
                    call_id,
                    tool_name,
                    arguments_json,
                } => {
                    if is_planning_tool(&tool_name) {
                        return;
                    }
                    let is_subagent_tool = matches!(
                        tool_name.as_str(),
                        "delegate" | "subagent_status" | "subagent_wait"
                    );
                    let mut card = ToolCallCard::new(call_id, tool_name, arguments_json);
                    if let Some(presentation) = self
                        .extension_presentation
                        .card_for_tool(&card.tool_name)
                    {
                        card = card.with_presentation(presentation.clone());
                    }
                    let mut changed = false;
                    match turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        Some(assistant) => {
                            assistant.push_tool_call(card);
                            changed = true;
                        }
                        None => feed.add_tool_call(card),
                    }
                    if changed {
                        feed.mark_changed();
                    }
                    if is_subagent_tool {
                        refresh_subagents_sid = Some(session_id);
                    }
                }
                AcpEvent::ToolResult {
                    call_id,
                    output_text,
                    is_error,
                    diff,
                    ..
                } => {
                    feed.update_tool_result(&call_id, &output_text, is_error, diff.as_deref());
                }
                _ => {}
            }

            if let Some(assistant) = turn_assistant
                .as_deref()
                .and_then(|id| find_assistant_mut(feed, id))
            {
                assistant.model_name = self.current_model.clone();
            }
        }

        if refresh_git_after_event {
            self.start_git_branch_lookup(cx);
        }
        if let Some(sid) = refresh_subagents_sid {
            self.refresh_session_subagents(sid, cx);
        }

        self.sync_transport_state();
    }

    fn apply_todo_snapshot(&mut self, session_id: &str, todos: Vec<TodoItem>) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            let was_empty = self.planning.todos.is_empty();
            let was_complete = todos_all_complete(&self.planning.todos);
            let now_complete = todos_all_complete(&todos);
            self.planning.todos = todos;
            if was_empty || was_complete != now_complete {
                self.todos_expanded = !now_complete;
            }
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.planning.todos = todos;
        } else {
            self.deferred_planning(session_id).state.todos = todos;
        }
    }

    fn apply_plan_artifact(&mut self, session_id: &str, plan: PlanArtifact) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.shell
                .feed
                .add_plan_artifact(PlanArtifactCard::new(plan));
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.feed.add_plan_artifact(PlanArtifactCard::new(plan));
        } else {
            self.deferred_planning(session_id).plans.push(plan);
        }
    }

    fn apply_clarification_request(&mut self, request: ClarifyRequestNotification) {
        let session_id = request.session_id.clone();
        let replaced = if self.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
            self.planning.request_clarification(request)
        } else if let Some(state) = self.cached_session_mut(&session_id) {
            state.planning.request_clarification(request)
        } else {
            self.deferred_planning(&session_id)
                .state
                .request_clarification(request)
        };
        if let Some(previous) = replaced {
            self.record_clarify_outcome(
                &session_id,
                ClarifyCard {
                    request: previous,
                    outcome: ClarifyOutcome::Closed(
                        "Superseded by a new clarification.".to_string(),
                    ),
                },
            );
        }
    }

    fn record_clarify_outcome(&mut self, session_id: &str, card: ClarifyCard) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.shell.feed.add_clarify_card(card);
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.feed.add_clarify_card(card);
        } else {
            self.deferred_planning(session_id)
                .clarify_history
                .push(card);
        }
    }

    fn finish_clarification(&mut self, session_id: &str, clarify_id: &str) -> bool {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.planning.finish_clarification(clarify_id)
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.planning.finish_clarification(clarify_id)
        } else {
            self.pending_planning
                .get_mut(session_id)
                .is_some_and(|deferred| deferred.state.finish_clarification(clarify_id))
        }
    }

    fn close_clarification(&mut self, session_id: &str, reason: String) {
        let request = if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.planning
                .clarification
                .take()
                .map(|state| state.request)
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state
                .planning
                .clarification
                .take()
                .map(|state| state.request)
        } else {
            self.pending_planning
                .get_mut(session_id)
                .and_then(|deferred| deferred.state.clarification.take())
                .map(|state| state.request)
        };
        if let Some(request) = request {
            self.record_clarify_outcome(
                session_id,
                ClarifyCard {
                    request,
                    outcome: ClarifyOutcome::Closed(reason),
                },
            );
        }
    }

    fn sync_transport_state(&mut self) {
        let running = self.active_turn_running();
        self.shell.composer.set_streaming(running);
        let adapter_connected = match self.shell.active_session_id.as_deref() {
            Some(sid) if !self.harness.is_hex_session(sid) => {
                self.harness.adapter_for_session(sid).is_connected()
            }
            _ if !self.harness.is_hex_active() => self.harness.active_adapter().is_connected(),
            _ => self.bridge.is_connected(),
        };
        let is_hex_context = match self.shell.active_session_id.as_deref() {
            Some(sid) => self.harness.is_hex_session(sid),
            None => self.harness.is_hex_active(),
        };
        self.shell.sidebar.provider_status.state = if is_hex_context && self.supervisor_active {
            ProviderState::Reconnecting
        } else if !adapter_connected {
            ProviderState::Offline
        } else if running {
            ProviderState::Generating
        } else {
            ProviderState::Connected
        };
    }

    fn open_harness_approval(
        &mut self,
        session_id: String,
        approval_id: String,
        tool_name: String,
        risk_level: String,
        command: String,
        description: Option<String>,
    ) {
        let owns_request = self.shell.active_session_id.as_deref() == Some(session_id.as_str())
            || self.cached_session_exists(&session_id);
        if !owns_request {
            self.sync_transport_state();
            return;
        }
        let mut modal = ToolApprovalModal::new(
            approval_id.clone(),
            tool_name.clone(),
            command.clone(),
            risk_level.clone(),
        );
        modal.session_id = Some(session_id.clone());
        if let Some(desc) = description.clone() {
            modal = modal.with_description(desc);
        }
        self.shell.open_approval(modal);
        self.notify_approval_needed(&tool_name, &command, description.as_deref());

        let summary_source = if command.trim().is_empty() {
            description.as_deref().unwrap_or_default()
        } else {
            command.as_str()
        };
        let summary: String = summary_source.chars().take(200).collect();
        let summary = if summary.trim().is_empty() {
            tool_name.clone()
        } else {
            summary
        };
        let feed: &mut MessageFeed =
            if self.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                &mut self.shell.feed
            } else {
                match self.cached_session_mut(&session_id) {
                    Some(state) => &mut state.feed,
                    None => {
                        self.sync_transport_state();
                        return;
                    }
                }
            };
        feed.add_approval_card(ApprovalCard::new(
            approval_id,
            tool_name,
            summary,
            risk_level,
        ));
        self.sync_transport_state();
    }

    fn settle_harness_disconnect(
        &mut self,
        kind: hex_harness::HarnessKind,
        reason: &str,
        cx: &mut Context<Self>,
    ) {
        let affected_turns: Vec<String> = self
            .running_turns
            .iter()
            .filter(|sid| self.harness.kind_for_session(sid) == kind)
            .cloned()
            .collect();
        for sid in &affected_turns {
            self.running_turns.remove(sid);
            self.turn_started.remove(sid);
            let elapsed = self
                .thought_starts
                .remove(sid)
                .map(|start| start.elapsed().as_secs_f64());
            let assistant_id = self.turn_assistants.remove(sid);
            let dismissed = self.shell.dismiss_approvals_for_session(sid);
            if self.shell.active_session_id.as_deref() == Some(sid.as_str()) {
                self.shell.feed.finish_streaming();
                if let Some(assistant) = assistant_id
                    .as_deref()
                    .and_then(|id| find_assistant_mut(&mut self.shell.feed, id))
                {
                    assistant.finish_work(elapsed);
                    self.shell.feed.mark_changed();
                }
                for approval_id in dismissed {
                    self.shell
                        .feed
                        .update_approval_state(&approval_id, ApprovalCardState::Denied);
                }
            } else if let Some(state) = self.cached_session_mut(sid) {
                state.feed.finish_streaming();
                if let Some(assistant) = assistant_id
                    .as_deref()
                    .and_then(|id| find_assistant_mut(&mut state.feed, id))
                {
                    assistant.finish_work(elapsed);
                    state.feed.mark_changed();
                }
                for approval_id in dismissed {
                    state
                        .feed
                        .update_approval_state(&approval_id, ApprovalCardState::Denied);
                }
            }
            self.close_clarification(sid, format!("{} disconnected.", kind.display_name()));
        }
        self.shell.feed.add_system_notice(format!(
            "{} disconnected ({reason}).",
            kind.display_name()
        ));
        self.sync_transport_state();
        cx.notify();
    }

    fn active_turn_running(&self) -> bool {
        self.shell
            .active_session_id
            .as_deref()
            .map(|id| self.running_turns.contains(id))
            .unwrap_or(false)
    }

    // ------------------------------------------------------------------
    // Sessions
    // ------------------------------------------------------------------

    fn begin_session_navigation(&mut self) -> u64 {
        if self.show_teams {
            self.persist_team_selection();
        }
        if self.show_notebooks {
            self.persist_active_notebook();
        }
        self.show_teams = false;
        self.shell.sidebar.team_active = false;
        self.show_notebooks = false;
        self.shell.sidebar.notebooks_active = false;
        self.show_extensions = false;
        self.shell.sidebar.extensions_active = false;
        self.show_tasks = false;
        self.shell.sidebar.tasks_active = false;
        self.session_load_generation = self.session_load_generation.wrapping_add(1);
        self.model_picker_generation = self.model_picker_generation.wrapping_add(1);
        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        self.shell
            .modal_queue
            .retain(|modal| !matches!(modal, ActiveModal::ModelPicker(_)));
        if matches!(self.shell.active_modal, ActiveModal::ModelPicker(_)) {
            self.shell.dismiss_modal();
        }
        self.session_load_generation
    }

    fn capture_session_transition(&self, visible: bool) -> SessionTransition {
        let has_conversation = self.shell.feed.messages.iter().any(|item| {
            matches!(
                item.as_ref(),
                MessageItem::User(_) | MessageItem::Assistant(_) | MessageItem::Approval(_)
                    | MessageItem::Clarify(_)
                    | MessageItem::PlanArtifact(_)
            )
        });
        SessionTransition {
            outgoing: (visible && has_conversation)
                .then(|| self.shell.feed.snapshot_without_entrances()),
        }
    }

    fn session_motion_layers(
        &mut self,
        cx: &Context<Self>,
    ) -> (motion::RevealMotion, motion::RevealMotion) {
        let owner = cx.entity().entity_id();
        if self.session_incoming_motion.is_none() {
            self.session_incoming_motion = Some(motion::RevealMotion::for_identity(
                owner,
                "session_transition",
                "incoming",
            ));
        }
        if self.session_outgoing_motion.is_none() {
            self.session_outgoing_motion = Some(motion::RevealMotion::for_identity(
                owner,
                "session_transition",
                "outgoing",
            ));
        }
        (
            self.session_incoming_motion
                .expect("incoming layer initialized"),
            self.session_outgoing_motion
                .expect("outgoing layer initialized"),
        )
    }

    fn clear_session_transition(&mut self, cx: &mut Context<Self>) {
        if let Some(motion) = self.session_incoming_motion.take() {
            motion.remove(cx);
        }
        if let Some(motion) = self.session_outgoing_motion.take() {
            motion.remove(cx);
        }
        self.pending_session_transition = None;
        self.deferred_session_transition = None;
        self.outgoing_session_feed = None;
        self.outgoing_feed_list.reset(0);
    }

    fn sync_session_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(transition) = self.pending_session_transition.take() {
            let (mut incoming, mut outgoing) = self.session_motion_layers(cx);
            let has_outgoing =
                transition.outgoing.is_some() || self.outgoing_session_feed.is_some();
            if transition.outgoing.is_some() && self.outgoing_session_feed.is_some() {
                std::mem::swap(
                    &mut self.session_incoming_motion,
                    &mut self.session_outgoing_motion,
                );
                (incoming, outgoing) = self.session_motion_layers(cx);
            }
            if let Some(feed) = transition.outgoing {
                self.outgoing_feed_list.reset(feed.len());
                self.outgoing_session_feed = Some(feed);
                outgoing.exit(window, cx);
            } else if let Some(motion) = self.session_outgoing_motion {
                motion.exit(window, cx);
            }
            if has_outgoing {
                incoming.enter(window, cx);
            } else {
                incoming.ensure(window, cx, 1.0);
            }
        }

        if let Some(motion) = self.session_outgoing_motion {
            let settled = motion::MotionSystem::is_settled(&*cx, motion.spatial)
                && motion::MotionSystem::is_settled(&*cx, motion.opacity);
            if settled && !motion.values(&*cx).is_visible() {
                motion.remove(cx);
                self.session_outgoing_motion = None;
                self.outgoing_session_feed = None;
                self.outgoing_feed_list.reset(0);
            }
        }
        if self.outgoing_session_feed.is_none() {
            if let Some(motion) = self.session_incoming_motion {
                if motion::MotionSystem::is_settled(&*cx, motion.spatial)
                    && motion::MotionSystem::is_settled(&*cx, motion.opacity)
                {
                    motion.remove(cx);
                    self.session_incoming_motion = None;
                }
            }
        }
    }

    fn home_glide_key(cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity_id(), "home_chat_glide")
    }

    fn home_chrome_key(cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity_id(), "home_chat_chrome")
    }

    fn trigger_home_to_chat_transition(&mut self) {
        self.home_transition_dir = Some(HomeTransitionDir::ToChat);
        self.home_transition_needs_start = true;
        self.transition_session_height.set(None);
    }

    fn trigger_chat_to_home_transition(&mut self) {
        self.home_transition_dir = Some(HomeTransitionDir::ToHome);
        self.home_transition_needs_start = true;
    }

    fn sync_home_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let glide = Self::home_glide_key(cx);
        let chrome = Self::home_chrome_key(cx);
        if self.home_transition_needs_start {
            self.home_transition_needs_start = false;
            match self.home_transition_dir {
                Some(HomeTransitionDir::ToChat) => {
                    if !motion::MotionSystem::has(&*cx, glide) {
                        motion::MotionSystem::snap(window, cx, glide, 0.0, motion::SMOOTH);
                    }
                    motion::MotionSystem::snap(window, cx, chrome, 0.0, motion::SNAPPY);
                    motion::MotionSystem::set_target(window, cx, glide, 1.0, motion::SMOOTH);
                    motion::MotionSystem::set_opacity_target(
                        window,
                        cx,
                        chrome,
                        1.0,
                        motion::SNAPPY,
                    );
                }
                Some(HomeTransitionDir::ToHome) => {
                    if !motion::MotionSystem::has(&*cx, glide) {
                        motion::MotionSystem::snap(window, cx, glide, 1.0, motion::SMOOTH);
                    }
                    motion::MotionSystem::snap(window, cx, chrome, 0.0, motion::SNAPPY);
                    motion::MotionSystem::set_target(window, cx, glide, 0.0, motion::SMOOTH);
                    motion::MotionSystem::set_opacity_target(
                        window,
                        cx,
                        chrome,
                        1.0,
                        motion::SNAPPY,
                    );
                }
                None => {}
            }
        }
        if self.home_transition_dir.is_some()
            && motion::MotionSystem::is_settled(&*cx, glide)
            && motion::MotionSystem::is_settled(&*cx, chrome)
        {
            motion::MotionSystem::remove(cx, glide);
            motion::MotionSystem::remove(cx, chrome);
            self.home_transition_dir = None;
        }
    }

    fn force_feed_resync(&mut self) {
        self.feed_synced_count = usize::MAX;
        self.feed_scrolled_up
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    fn session_is_tab_open(&self, session_id: &str) -> bool {
        self.tabs
            .iter()
            .any(|tab| matches!(tab, BrowserTab::Session { session_id: id } if id == session_id))
    }

    fn cached_session_exists(&self, session_id: &str) -> bool {
        self.tab_sessions.contains_key(session_id) || self.sessions.peek(session_id).is_some()
    }

    fn cached_session_peek(&self, session_id: &str) -> Option<&SessionState> {
        self.tab_sessions
            .get(session_id)
            .or_else(|| self.sessions.peek(session_id))
    }

    fn cached_session_mut_parts<'a>(
        tab_sessions: &'a mut HashMap<String, SessionState>,
        sessions: &'a mut lru::LruCache<String, SessionState>,
        session_id: &str,
    ) -> Option<&'a mut SessionState> {
        if let Some(state) = tab_sessions.get_mut(session_id) {
            Some(state)
        } else {
            sessions.get_mut(session_id)
        }
    }

    fn cached_session_mut(&mut self, session_id: &str) -> Option<&mut SessionState> {
        Self::cached_session_mut_parts(&mut self.tab_sessions, &mut self.sessions, session_id)
    }

    fn pop_cached_session(&mut self, session_id: &str) -> Option<SessionState> {
        self.tab_sessions
            .remove(session_id)
            .or_else(|| self.sessions.pop(session_id))
    }

    fn sync_sidebar_agent_pill(&mut self) {
        self.shell.sidebar.active_agent_name = self.harness.active_instance_name();
        self.shell.sidebar.active_agent_id = self.harness.active_id().as_str().to_string();
    }

    fn upsert_session_tab(&mut self, session_id: String, force_new_tab: bool) {
        if let Some(existing) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, BrowserTab::Session { session_id: id } if id == &session_id))
        {
            self.active_tab_index = existing;
            self.unread_tabs.remove(&session_id);
            return;
        }
        if !force_new_tab {
            if let Some(BrowserTab::NewTab { .. }) = self.tabs.get(self.active_tab_index) {
                self.tabs[self.active_tab_index] = BrowserTab::Session {
                    session_id: session_id.clone(),
                };
                self.unread_tabs.remove(&session_id);
                return;
            }
        }
        let insert_at = if self.tabs.is_empty() {
            0
        } else {
            (self.active_tab_index + 1).min(self.tabs.len())
        };
        self.tabs.insert(
            insert_at,
            BrowserTab::Session {
                session_id: session_id.clone(),
            },
        );
        self.active_tab_index = insert_at;
        self.unread_tabs.remove(&session_id);
    }

    fn save_active_session(&mut self) {
        if let Some(current) = self.shell.active_session_id.clone() {
            let feed = std::mem::replace(&mut self.shell.feed, MessageFeed::new());
            let draft = self.content.clone();
            let attachments = self.attachments.clone();
            let state = SessionState {
                feed,
                draft,
                attachments,
                model_id: self.model_id.clone(),
                current_model: self.current_model.clone(),
                current_provider: self.current_provider.clone(),
                mode: self.session_mode,
                planning: std::mem::take(&mut self.planning),
            };
            if self.session_is_tab_open(&current) {
                self.sessions.pop(&current);
                self.tab_sessions.insert(current, state);
            } else {
                self.sessions.put(current, state);
            }
        }
    }

    /// Deferred planning slot for a session that is neither active nor cached.
    /// Past the cap, snapshots whose turn already finished are dropped so a
    /// long run of background sessions cannot accumulate drained plan artifacts.
    fn deferred_planning(&mut self, session_id: &str) -> &mut DeferredPlanning {
        if self.pending_planning.len() >= PENDING_PLANNING_CAP
            && !self.pending_planning.contains_key(session_id)
        {
            self.pending_planning
                .retain(|pending_id, _| self.running_turns.contains(pending_id));
        }
        self.pending_planning
            .entry(session_id.to_string())
            .or_default()
    }

    fn adopt_planning_updates(&mut self, session_id: &str) {
        let deferred = self.pending_planning.remove(session_id).unwrap_or_default();
        self.planning = deferred.state;
        self.todos_expanded = default_todos_expanded(&self.planning.todos);
        for plan in deferred.plans {
            self.shell
                .feed
                .add_plan_artifact(PlanArtifactCard::new(plan));
        }
        for card in deferred.clarify_history {
            self.shell.feed.add_clarify_card(card);
        }
    }

    fn adopt_session(
        &mut self,
        resp: SessionNewResponse,
        opens_view: bool,
        cx: &mut Context<Self>,
    ) {
        self.find.reset();
        self.begin_session_navigation();
        self.deferred_session_transition = None;
        self.pending_session_transition = Some(self.capture_session_transition(!self.show_home));
        self.save_active_session();
        let id = resp.session_id.clone();
        // Route this UI session to the harness instance that owns it; only
        // harnesses that advertise resume may claim it.
        if self.harness.resume_target(&id).is_none() {
            let resume = self.harness.active_capabilities().session_resume;
            self.harness.record_session(&id, &id, resume);
        }
        self.shell.feed = MessageFeed::new();
        self.force_feed_resync();
        self.adopt_planning_updates(&id);
        self.reset_editor(cx);
        self.shell.sidebar.add_session(
            SessionItem::new(id.clone(), "New Chat")
                .with_model(resp.model.clone())
                .with_cwd(resp.cwd.clone()),
        );
        if opens_view {
            self.upsert_session_tab(id.clone(), false);
        }
        self.shell.select_session(id);
        let provider =
            self.provider_for_model(&resp.model, resp.provider.clone().unwrap_or_default());
        self.update_model_identity(resp.model.clone(), provider);
        // A Home slash command selects the mode before the session exists.
        let home_mode = self.pending_home_prompt.as_ref().map(|_| self.session_mode);
        self.session_mode = home_mode.unwrap_or_else(|| resp.mode.unwrap_or(SessionMode::Agent));
        if self.session_mode != SessionMode::Chat {
            self.last_project_mode = self.session_mode;
        }
        self.home_connection_error = None;
        let was_home = self.show_home;
        let home_prompt = self.pending_home_prompt.take();
        if let Some(text) = home_prompt {
            self.show_home = false;
            self.shell
                .sidebar
                .collapse_projects_except((!resp.cwd.trim().is_empty()).then_some(resp.cwd.as_str()));
            if was_home {
                self.trigger_home_to_chat_transition();
            }
            self.submit_text(text, cx);
        } else if opens_view {
            self.show_home = false;
            self.shell
                .sidebar
                .collapse_projects_except((!resp.cwd.trim().is_empty()).then_some(resp.cwd.as_str()));
            if was_home {
                self.trigger_home_to_chat_transition();
            }
        }
        self.sync_transport_state();
        cx.notify();
    }

    /// Adopt a session restored from durable backend history (B28 / resume).
    fn adopt_loaded_session(
        &mut self,
        load: PagedSessionLoad,
        feed: MessageFeed,
        cx: &mut Context<Self>,
    ) {
        self.find.reset();
        self.begin_session_navigation();
        let transition = self
            .deferred_session_transition
            .take()
            .unwrap_or_else(|| self.capture_session_transition(!self.show_home));
        self.pending_session_transition = Some(transition);
        self.save_active_session();
        let id = load.session_id.clone();
        // A resumed session keeps its routing entry on its owning harness.
        if self.harness.resume_target(&id).is_none() {
            self.harness.record_session(&id, &id, true);
        }
        self.running_turns.remove(&id);
        self.turn_assistants.remove(&id);
        self.shell.feed = feed;
        self.force_feed_resync();
        self.adopt_planning_updates(&id);
        self.reset_editor(cx);
        let existing = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|session| session.id == id)
            .cloned();
        let needs_inferred_title = existing
            .as_ref()
            .map(|session| !session.title_is_explicit && is_placeholder_session_title(&session.title))
            .unwrap_or(true);
        let title_is_explicit = existing
            .as_ref()
            .map(|session| session.title_is_explicit)
            .unwrap_or(false);
        let prompted_title = self
            .shell
            .feed
            .messages
            .iter()
            .find_map(|m| match m.as_ref() {
                MessageItem::User(u) => Some(u.content.clone()),
                _ => None,
            })
            .map(|text| session_title_from_prompt(&text))
            .filter(|title| title != "Untitled chat");
        let title = existing
            .as_ref()
            .map(|session| session.title.clone())
            .filter(|title| !title.trim().is_empty() && !is_placeholder_session_title(title))
            .or_else(|| prompted_title.clone())
            .unwrap_or_else(|| "Untitled chat".to_string());
        let mut item = existing.unwrap_or_else(|| {
            SessionItem::with_optional_timestamps(id.clone(), title.clone(), None, None)
        });
        item.title = title;
        item.title_is_explicit = title_is_explicit;
        item.model_name = Some(load.model.clone());
        item.cwd = if load.cwd.trim().is_empty() {
            None
        } else {
            Some(load.cwd.clone())
        };
        item.message_count = item.message_count.max(load.page.history_count);
        self.shell.sidebar.add_session(item);
        self.upsert_session_tab(id.clone(), false);
        self.shell.select_session(id.clone());
        let loaded_cwd = (!load.cwd.trim().is_empty()).then_some(load.cwd.as_str());
        self.shell.sidebar.collapse_projects_except(loaded_cwd);
        self.reset_context_usage();
        self.restore_draft(&id, cx);
        if needs_inferred_title {
            if let Some(inferred_title) = prompted_title {
                self.pending_inferred_session_titles
                    .insert(id.clone(), inferred_title.clone());
                if self.title_hydration_in_flight.insert(id.clone()) {
                    self.pending_inferred_session_titles.remove(&id);
                    self.title_hydration_attempted.insert(id.clone());
                    self.persist_inferred_session_title(&id, inferred_title, cx);
                }
            }
        }
        self.update_model_identity(load.model.clone(), String::new());
        self.session_mode = load.mode.unwrap_or(SessionMode::Agent);
        if self.session_mode != SessionMode::Chat {
            self.last_project_mode = self.session_mode;
        }
        self.request_model_identity(cx);
        self.sync_transport_state();
        cx.notify();
    }

    fn switch_session(&mut self, id: String, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        self.pending_edit_resend = None;
        self.find.reset();
        if self.shell.active_session_id.as_deref() == Some(id.as_str()) {
            if self.show_teams {
                self.close_teams(cx);
            }
            if self.show_notebooks {
                self.close_notebooks(cx);
            }
            if self.show_extensions {
                self.close_extensions(cx);
            }
            if self.show_tasks {
                self.close_tasks(cx);
            }
            return;
        }
        let target_cwd = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.cwd.clone());
        let Some(target_cwd) = target_cwd.map(Some).or_else(|| {
            self.shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .any(|s| s.id == id)
                .then_some(None)
        }) else {
            return;
        };
        if let Some(cwd) = target_cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            let cwd_path = PathBuf::from(cwd);
            if cwd_path != self.workspace && cwd_path.is_dir() {
                self.apply_active_workspace(cwd_path, cx);
                if self.running_turns.is_empty() && self.bridge.is_connected() {
                    let bridge = self.bridge.clone();
                    let rt = self.rt.clone();
                    let path_owned = cwd.to_string();
                    rt.spawn(async move {
                        let _ = bridge.project_switch(&path_owned).await;
                    });
                }
            }
        }
        let was_home = self.show_home;
        let transition = self.capture_session_transition(!was_home);
        self.show_home = false;
        self.shell
            .sidebar
            .collapse_projects_except(target_cwd.as_deref());
        let generation = self.begin_session_navigation();
        if let Some(SessionState {
            feed,
            draft,
            attachments,
            model_id,
            current_model,
            current_provider,
            mode,
            planning,
        }) = self.pop_cached_session(&id)
        {
            if was_home {
                self.trigger_home_to_chat_transition();
            }
            self.pending_session_transition = Some(transition);
            self.save_active_session();
            self.clear_attachment_motion(cx);
            self.shell.feed = feed;
            self.force_feed_resync();
            self.set_editor_content(draft, cx);
            self.attachments = attachments;
            self.current_model = current_model;
            self.model_id = model_id;
            self.current_provider = current_provider;
            self.session_mode = mode;
            self.planning = planning;
            self.todos_expanded = default_todos_expanded(&self.planning.todos);
            self.update_model_identity(
                self.current_model.clone(),
                self.current_provider.clone(),
            );
            self.upsert_session_tab(id.clone(), false);
            self.shell.select_session(id.clone());
            self.reset_context_usage();
            self.restore_draft(&id, cx);
            self.drain_prompt_queue(&id, cx);
            self.sync_transport_state();
            self.request_model_identity(cx);
            cx.notify();
            return;
        }
        // Never hydrated in this process: resume from durable backend history
        // or the owning non-HEX harness adapter.
        if !self.harness.is_hex_session(&id) {
            let adapter = self.harness.adapter_for_session(&id);
            if !adapter.capabilities().session_resume || self.harness.needs_transcript_replay(&id) {
                self.show_home = was_home;
                self.shell.feed.add_system_notice(format!(
                    "{} cannot resume this session after restart — start a new session to continue.",
                    adapter.instance().name
                ));
                cx.notify();
                return;
            }
            let native_id = self
                .harness
                .resume_target(&id)
                .map(|entry| entry.native_session_id)
                .unwrap_or_else(|| id.clone());
            if was_home {
                self.trigger_home_to_chat_transition();
            }
            self.deferred_session_transition = Some(transition);
            let rt = self.rt.clone();
            let workspace = self.workspace.clone();
            let instance_name = adapter.instance().name.clone();
            let ui_id = id.clone();
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move {
                        if !adapter.is_connected() {
                            adapter.connect(&workspace).await?;
                        }
                        adapter.load_session(&native_id).await
                    })
                    .await;
                this.update(cx, |view, cx| {
                    if view.session_load_generation != generation {
                        return;
                    }
                    match res {
                        Ok(Ok(_session)) => {
                            view.deferred_session_transition = None;
                            view.save_active_session();
                            view.shell.feed = MessageFeed::new();
                            view.force_feed_resync();
                            view.adopt_planning_updates(&ui_id);
                            view.reset_editor(cx);
                            view.upsert_session_tab(ui_id.clone(), false);
                            view.shell.select_session(ui_id.clone());
                            view.reset_context_usage();
                            view.update_model_identity(String::new(), instance_name);
                            view.restore_draft(&ui_id, cx);
                            view.show_home = false;
                            view.sync_transport_state();
                            cx.notify();
                        }
                        Ok(Err(err)) => {
                            view.deferred_session_transition = None;
                            view.shell.feed.add_system_notice(format!(
                                "Could not resume session {ui_id}: {}",
                                err.detail()
                            ));
                            cx.notify();
                        }
                        Err(err) => {
                            view.deferred_session_transition = None;
                            view.shell.feed.add_system_notice(format!(
                                "Could not resume session {ui_id}: {err}"
                            ));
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
            self.show_home = was_home;
            let message =
                "Not connected to the HEX runtime — cannot resume that session.".to_string();
            if was_home {
                self.home_connection_error = Some(message.clone());
            }
            self.shell.feed.add_system_notice(message);
            cx.notify();
            return;
        }
        if was_home {
            self.trigger_home_to_chat_transition();
        }
        self.deferred_session_transition = Some(transition);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let sid = id.clone();
        cx.spawn(async move |this, cx| {
            let b = bridge.clone();
            let loaded = rt
                .spawn(async move { b.load_session_paged(&sid).await })
                .await;
            let restored = match loaded {
                Ok(Ok(load)) => {
                    let feed = build_restored_feed(&bridge, &rt, &load).await;
                    Some((load, feed))
                }
                _ => None,
            };
            this.update(cx, |view, cx| {
                if view.session_load_generation != generation {
                    return;
                }
                match restored {
                    Some((load, feed)) => view.adopt_loaded_session(load, feed, cx),
                    None => {
                        view.deferred_session_transition = None;
                        view.shell.feed.add_system_notice(format!(
                            "Could not resume session {id}: durable history was unavailable."
                        ));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Phase 2: full Home / start screen — h60 top bar (panel toggle, search,
    /// bell, settings), centered column with the rising ASCII logo and glowing
    /// prompt card, the Continue list of recent sessions (running dots, Review
    /// chips, compact times). Submitting a prompt requests a new session
    /// (adopted on creation) and opens it.
    fn render_home(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let workspace_bounds = Rc::clone(&self.home_workspace_bounds);
        let content = self.render_home_inner(theme, window, cx, true, 1.0, 0.0, 1.0, 0.0, 1.0);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    workspace_bounds.set(Some(bounds));
                }
            })
            .child(content)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_home_inner(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
        include_composer: bool,
        logo_opacity: f32,
        logo_offset_y: f32,
        continue_opacity: f32,
        continue_offset_y: f32,
        dock_opacity: f32,
    ) -> Div {
        let reduced = motion::MotionSystem::is_reduced(cx);
        // Continue list: up to 3 most recent real sessions by default (with a
        // `+ x more` / `Show less` toggle for the rest), synced with running
        // and Review state by sync_sidebar_live_state each frame.
        let now = chrono::Utc::now();
        let workspace = self.shell.sidebar.workspace_name.clone();
        let pending_sessions = self.shell.sidebar.review_sessions.clone();
        let (rows, total_recent, hidden_recent) = {
            let mut recent: Vec<_> = self
                .shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .filter(|s| !s.is_archived)
                .collect();
            recent.sort_by(|a, b| {
                b.is_pinned
                    .cmp(&a.is_pinned)
                    .then_with(|| b.effective_timestamp().cmp(&a.effective_timestamp()))
                    .then_with(|| a.id.cmp(&b.id))
            });
            let total = recent.len();
            let limit = if self.home_continue_expanded {
                total
            } else {
                home::CONTINUE_DEFAULT_LIMIT
            };
            let hidden = total.saturating_sub(limit);
            let rows: Vec<ContinueRow> = recent
                .into_iter()
                .take(limit)
                .map(|s| ContinueRow {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    relative_time: s.compact_relative_time(now),
                    is_cloud: s.is_cloud,
                    project: s
                        .project_name()
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if s.cwd.as_deref().unwrap_or("").trim().is_empty() {
                                "Chat".to_string()
                            } else {
                                workspace.clone()
                            }
                        }),
                    running: self.running_turns.contains(&s.id),
                    pending_review: pending_sessions.contains(&s.id),
                })
                .collect();
            (rows, total, hidden)
        };
        let show_continue_toggle =
            hidden_recent > 0 || (self.home_continue_expanded && total_recent > home::CONTINUE_DEFAULT_LIMIT);

        let (dock_retract, dock_visible) = self.home_dock_retract_state(cx);
        let effective_dock_opacity = (dock_opacity * dock_retract).clamp(0.0, 1.0);
        let dock_interactive = dock_retract > 0.02;
        let dock_mt = -14.0 - (1.0 - dock_retract) * 38.0;

        let home_dock = if dock_visible {
            let has_proj = self.shell.sidebar.has_active_project;
            let project_label = if has_proj {
                self.shell.sidebar.workspace_name.clone()
            } else {
                "Choose project".to_string()
            };
            let raw_branch = self.shell.sidebar.git_branch.trim();
            let has_branch = has_proj
                && !raw_branch.is_empty()
                && raw_branch != "…"
                && raw_branch != "no git";
            let branch_label = if !has_proj {
                "No branch".to_string()
            } else if raw_branch == "…" {
                "…".to_string()
            } else if raw_branch.is_empty() || raw_branch == "no git" {
                "No git".to_string()
            } else {
                raw_branch.to_string()
            };

            let active_is_cloud = self.shell.sidebar.active_project_is_cloud();
            let project_button = div()
                .id("home_project_dock_button")
                .debug_selector(|| "home_project_dock_button".to_string())
                .cursor_pointer()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(999.0))
                .hover(|s| s.bg(theme.mockup_hover))
                .tooltip(text_tooltip("Add or switch HEX project"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.add_project_via_picker(cx);
                }))
                .child(
                    crate::ui::icon_svg(
                        crate::ui::sidebar::project_icon_name(has_proj && active_is_cloud),
                        13.5,
                    )
                    .text_color(if has_proj {
                        theme.mockup_text_muted
                    } else {
                        theme.accent_blue
                    }),
                )
                .child(
                    div()
                        .max_w(px(210.0))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(if has_proj {
                            theme.mockup_text_muted
                        } else {
                            theme.mockup_text
                        })
                        .child(project_label),
                );

            let branch_button = div()
                .id("home_branch_dock_button")
                .debug_selector(|| "home_branch_dock_button".to_string())
                .cursor_pointer()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(999.0))
                .hover(|s| s.bg(theme.mockup_hover))
                .tooltip(text_tooltip(if has_proj {
                    "Switch or create git branch"
                } else {
                    "Choose a project to view its branch"
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.shell.sidebar.has_active_project {
                        this.open_branch_picker(cx);
                    } else {
                        this.add_project_via_picker(cx);
                    }
                }))
                .child(crate::ui::icon_svg("git-branch", 13.5).text_color(
                    if has_branch {
                        theme.mockup_text_muted
                    } else {
                        theme.mockup_text_dim
                    },
                ))
                .child(
                    div()
                        .max_w(px(210.0))
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(if has_branch {
                            theme.mockup_text_muted
                        } else {
                            theme.mockup_text_dim
                        })
                        .child(branch_label),
                );

            div()
                .absolute()
                .top(relative(1.0))
                .left_0()
                .right_0()
                .mt(px(dock_mt))
                .px(px(24.0))
                .child(
                    div()
                        .debug_selector(|| "home_context_dock".to_string())
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .pt(px(19.0))
                        .pb(px(6.0))
                        .px(px(10.0))
                        .rounded_b(px(14.0))
                        .bg(theme.mockup_dock)
                        .border_1()
                        .border_t_0()
                        .border_color(theme.mockup_dock_border)
                        .when(dock_interactive, |dock| {
                            dock.child(project_button).child(branch_button)
                        }),
                )
        } else {
            div()
        };

        // Top-level titlebar owns the Home top bar and navigation cluster so
        // `[◫] [←] [→]` stays pinned beside the macOS traffic lights above the
        // `[Sidebar | Content]` split regardless of sidebar collapse state.
        //
        // Equal-flex top and bottom slots anchor the composer text field at the
        // vertical midpoint of the Home canvas whenever both slots fit half the
        // viewport height, while expanding cleanly for long Continue lists.
        let center = div()
            .debug_selector(|| "home_center_scroll".to_string())
            .id("home_center_scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(
                                crate::ui::feed::FEED_COLUMN_WIDTH
                                    + 2.0 * crate::ui::feed::FEED_GUTTER,
                            ))
                            .min_w_0()
                            .flex_1()
                            .pt(px(24.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_end()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .opacity(logo_opacity.clamp(0.0, 1.0))
                                    .mt(px(logo_offset_y))
                                    .child(crate::ui::home::render_logo(theme, reduced)),
                            ),
                    )
                    .child({
                        let composer_bounds = Rc::clone(&self.home_composer_bounds);
                        let placeholder_h = self
                            .home_composer_bounds
                            .get()
                            .map(|b| b.size.height.into())
                            .unwrap_or(116.0_f32);
                        div()
                            .debug_selector(|| "home_composer_slot".to_string())
                            .w_full()
                            .max_w(px(
                                crate::ui::feed::FEED_COLUMN_WIDTH
                                    + 2.0 * crate::ui::feed::FEED_GUTTER,
                            ))
                            .min_w_0()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(if include_composer {
                                div()
                                    .relative()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                    .min_w_0()
                                    .on_children_prepainted(move |children, _window, _cx| {
                                        if let Some(&bounds) = children.get(1) {
                                            composer_bounds.set(Some(bounds));
                                        }
                                    })
                                    .when(dock_visible && effective_dock_opacity > 0.01, |d| {
                                        d.child(home_dock.opacity(effective_dock_opacity))
                                    })
                                    .child(self.render_home_composer(theme, window, cx))
                            } else {
                                div()
                                    .relative()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                    .h(px(placeholder_h))
                                    .min_w_0()
                                    .when(dock_visible && effective_dock_opacity > 0.01, |d| {
                                        d.child(home_dock.opacity(effective_dock_opacity))
                                    })
                            })
                    })
                    .child(
                        div()
                            .w(px(home::CONTINUE_WIDTH + 2.0 * crate::ui::feed::FEED_GUTTER))
                            .max_w_full()
                            .min_w_0()
                            .flex_1()
                            .pb(px(24.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_start()
                            .when_some(self.home_connection_error.clone(), |c, msg| {
                                c.child(
                                div()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                        .mt(px(34.0))
                                        .px(px(14.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(theme.mockup_surface)
                                        .border_1()
                                        .border_color(theme.mockup_border)
                                        .text_sm()
                                        .text_color(theme.mockup_text_dim)
                                        .child(SharedString::from(msg)),
                                )
                            })
                            .child(
                                // Continue list: w600, margin-top 48, `.sl` header padding
                                // 0 14px 4px 33px.
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .px(px(crate::ui::feed::FEED_GUTTER))
                                    .mt(px(home::CONTINUE_MARGIN_TOP + 32.0 + continue_offset_y))
                                    .opacity(continue_opacity.clamp(0.0, 1.0))
                                    .when(!rows.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .text_size(px(
                                                    crate::theme::MockupTypeScale::CONTINUE_HEADER_SIZE,
                                                ))
                                                .text_color(theme.mockup_text_dim)
                                                .pl(px(home::CONTINUE_HEADER_PAD_LEFT))
                                                .pr(px(14.0))
                                                .pb(px(home::CONTINUE_HEADER_PAD_BOTTOM))
                                                .child("Continue"),
                                        )
                                    })
                                    .children(rows.iter().map(|row| {
                                        let id = row.id.clone();
                                        crate::ui::home::render_continue_row(theme, row, reduced, {
                                            let this = cx.entity().downgrade();
                                            move |_, _, cx| {
                                                let _ = this.update(cx, |view, cx| {
                                                    view.switch_session(id.clone(), cx);
                                                    cx.notify();
                                                });
                                            }
                                        })
                                    }))
                                    .when(show_continue_toggle, |c| {
                                        c.child(crate::ui::home::render_continue_toggle(
                                            theme,
                                            hidden_recent,
                                            self.home_continue_expanded,
                                            cx.listener(|this, _, _, cx| {
                                                this.home_continue_expanded =
                                                    !this.home_continue_expanded;
                                                cx.notify();
                                            }),
                                        ))
                                    }),
                            ),
                    ),
            );

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .font_family(theme.font_sans()[0].clone())
            .bg(theme.mockup_canvas)
            .overflow_hidden()
            .child(center)
    }

    /// Home prompt card: the pulsating glow composer with pills and buttons.
    /// Delegates to the shared composer in its Home variant so Home and
    /// Session stay visually identical; submit routes into the session (see
    /// adopt_session).
    fn render_home_composer(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.render_composer(theme, window, cx, ComposerVariant::Home)
    }

    fn clear_feature_overlays(&mut self, cx: &mut Context<Self>) {
        if self.show_teams {
            self.close_teams(cx);
        }
        if self.show_notebooks {
            self.close_notebooks(cx);
        }
        if self.show_extensions {
            self.close_extensions(cx);
        }
        if self.show_tasks {
            self.close_tasks(cx);
        }
    }

    fn reset_home_surface(&mut self, cx: &mut Context<Self>) {
        self.pending_edit_resend = None;
        self.shell.active_session_id = None;
        self.shell.sidebar.session_list.selected_session_id = None;
        self.shell.feed = MessageFeed::new();
        self.force_feed_resync();
        self.reset_editor(cx);
        self.attachments.clear();
        self.outgoing_attachments.clear();
        let was_chat = !self.show_home;
        self.pending_home_prompt = None;
        self.show_home = true;
        if was_chat {
            self.trigger_chat_to_home_transition();
        }
        self.session_mode = SessionMode::Agent;
        self.planning = PlanningState::default();
        self.todos_expanded = true;
        self.home_connection_error = None;
        self.home_continue_expanded = false;
        if !self.draft_model_manual {
            self.current_model.clear();
            self.current_provider.clear();
            self.model_id = None;
            self.shell.composer.model_pill.set_loading();
            self.shell.sidebar.provider_status.provider_name.clear();
            self.shell.sidebar.provider_status.model_name.clear();
            self.request_model_identity(cx);
        }
        self.sync_transport_state();
        cx.notify();
    }

    fn activate_tab_harness(&mut self, harness_id: &str, cx: &mut Context<Self>) {
        if harness_id.is_empty()
            || harness_id == self.harness.active_id().as_str()
            || !self.harness.contains(harness_id)
        {
            return;
        }
        let id = hex_harness::HarnessInstanceId::new(harness_id);
        self.harness.set_active(&id);
        self.preferences.harness_instance = harness_id.to_string();
        self.sync_sidebar_agent_pill();
        self.apply_harness_gating(cx);
        self.start_backend(cx);
    }

    fn request_new_chat(&mut self, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        self.begin_session_navigation();
        self.clear_session_transition(cx);
        self.save_active_session();
        if !matches!(
            self.tabs.get(self.active_tab_index),
            Some(BrowserTab::NewTab { .. })
        ) {
            if let Some(existing_new) = self
                .tabs
                .iter()
                .position(|tab| matches!(tab, BrowserTab::NewTab { .. }))
            {
                self.active_tab_index = existing_new;
                if let Some(BrowserTab::NewTab { harness_id, .. }) =
                    self.tabs.get_mut(self.active_tab_index)
                {
                    *harness_id = self.harness.active_id().as_str().to_string();
                }
            } else {
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                let insert_at = if self.tabs.is_empty() {
                    0
                } else {
                    (self.active_tab_index + 1).min(self.tabs.len())
                };
                self.tabs.insert(
                    insert_at,
                    BrowserTab::NewTab {
                        id,
                        harness_id: self.harness.active_id().as_str().to_string(),
                    },
                );
                self.active_tab_index = insert_at;
            }
        }
        self.reset_home_surface(cx);
    }

    fn open_new_tab(&mut self, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        self.clear_feature_overlays(cx);
        self.begin_session_navigation();
        self.clear_session_transition(cx);
        self.save_active_session();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let insert_at = if self.tabs.is_empty() {
            0
        } else {
            (self.active_tab_index + 1).min(self.tabs.len())
        };
        self.tabs.insert(
            insert_at,
            BrowserTab::NewTab {
                id,
                harness_id: self.harness.active_id().as_str().to_string(),
            },
        );
        self.active_tab_index = insert_at;
        self.reset_home_surface(cx);
    }

    fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() || self.creating_session {
            return;
        }
        self.clear_feature_overlays(cx);
        match self.tabs[index].clone() {
            BrowserTab::Session { session_id } => {
                self.active_tab_index = index;
                self.unread_tabs.remove(&session_id);
                if self.shell.active_session_id.as_deref() == Some(session_id.as_str())
                    && self.show_home
                {
                    self.show_home = false;
                    cx.notify();
                } else {
                    self.switch_session(session_id, cx);
                }
            }
            BrowserTab::NewTab { harness_id, .. } => {
                if index == self.active_tab_index
                    && self.show_home
                    && self.shell.active_session_id.is_none()
                {
                    cx.notify();
                    return;
                }
                self.begin_session_navigation();
                self.clear_session_transition(cx);
                self.save_active_session();
                self.active_tab_index = index;
                self.activate_tab_harness(&harness_id, cx);
                self.reset_home_surface(cx);
            }
        }
    }

    fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.tabs.len() || self.creating_session {
            return;
        }
        let was_active = index == self.active_tab_index;
        let removed = self.tabs.remove(index);
        if let BrowserTab::Session { ref session_id } = removed {
            self.unread_tabs.remove(session_id);
            if was_active {
                self.save_active_session();
            } else if let Some(state) = self.tab_sessions.remove(session_id) {
                self.sessions.put(session_id.clone(), state);
            }
        }
        if self.tabs.is_empty() {
            if !was_active {
                self.save_active_session();
            }
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            self.tabs.push(BrowserTab::NewTab {
                id,
                harness_id: self.harness.active_id().as_str().to_string(),
            });
            self.active_tab_index = 0;
            self.reset_home_surface(cx);
            return;
        }
        if index < self.active_tab_index {
            self.active_tab_index -= 1;
            cx.notify();
            return;
        }
        if !was_active {
            cx.notify();
            return;
        }
        let next_index = index.min(self.tabs.len() - 1);
        match self.tabs[next_index].clone() {
            BrowserTab::Session { session_id } => {
                self.active_tab_index = next_index;
                self.unread_tabs.remove(&session_id);
                self.switch_session(session_id, cx);
            }
            BrowserTab::NewTab { harness_id, .. } => {
                self.begin_session_navigation();
                self.clear_session_transition(cx);
                self.active_tab_index = next_index;
                self.activate_tab_harness(&harness_id, cx);
                self.reset_home_surface(cx);
            }
        }
    }

    fn cycle_tab(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 {
            return;
        }
        let len = self.tabs.len() as isize;
        let target = (self.active_tab_index as isize + delta).rem_euclid(len) as usize;
        self.select_tab(target, cx);
    }

    fn session_has_pending_approval(&self, session_id: &str) -> bool {
        let matches_modal = |modal: &ActiveModal| match modal {
            ActiveModal::Approval(approval) => approval.session_id.as_deref() == Some(session_id),
            _ => false,
        };
        matches_modal(&self.shell.active_modal) || self.shell.modal_queue.iter().any(matches_modal)
    }

    fn harness_kind_icon(kind: hex_harness::HarnessKind) -> &'static str {
        match kind {
            hex_harness::HarnessKind::Hex => "hex",
            hex_harness::HarnessKind::Claude => "sparkles",
            hex_harness::HarnessKind::Codex => "terminal",
            hex_harness::HarnessKind::Acp => "bolt",
        }
    }

    fn short_agent_label(name: &str) -> &str {
        if name.len() <= 8 {
            name
        } else {
            name.split_whitespace().next().unwrap_or(name)
        }
    }

    fn render_tab_strip(
        &self,
        theme: &HermesTheme,
        drag_selector: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let show_close = self.tabs.len() > 1
            || matches!(self.tabs.first(), Some(BrowserTab::Session { .. }));
        let reduced_motion = motion::MotionSystem::is_reduced(cx);
        let mut row = div()
            .debug_selector(|| "browser_tab_strip".to_string())
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(6.0))
            .pr(px(4.0))
            .overflow_hidden();

        for (idx, tab) in self.tabs.iter().enumerate() {
            let is_active = idx == self.active_tab_index
                && !self.show_teams
                && !self.show_notebooks
                && !self.show_extensions
                && !self.show_tasks;
            let (title, icon_name, agent_tag, running, needs_approval, unread, tooltip_text) =
                match tab {
                    BrowserTab::Session { session_id } => {
                        let title = self
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter()
                            .find(|s| s.id == *session_id)
                            .map(|s| s.title.clone())
                            .unwrap_or_else(|| "New thread".to_string());
                        let adapter = self.harness.adapter_for_session(session_id);
                        let inst = adapter.instance();
                        let kind = inst.kind;
                        let tag = (kind != hex_harness::HarnessKind::Hex)
                            .then(|| Self::short_agent_label(&inst.name).to_string());
                        let tip = format!("{} · {}", title, inst.name);
                        (
                            title,
                            Self::harness_kind_icon(kind),
                            tag,
                            self.running_turns.contains(session_id),
                            self.session_has_pending_approval(session_id),
                            self.unread_tabs.contains(session_id),
                            tip,
                        )
                    }
                    BrowserTab::NewTab { harness_id, .. } => {
                        let inst = self
                            .harness
                            .adapter_for_instance(&hex_harness::HarnessInstanceId::new(harness_id))
                            .map(|a| a.instance().clone());
                        let (kind, name) = inst
                            .map(|i| (i.kind, i.name))
                            .unwrap_or((hex_harness::HarnessKind::Hex, "HEX Agent".to_string()));
                        let title = if kind == hex_harness::HarnessKind::Hex {
                            "New chat".to_string()
                        } else {
                            format!("New · {}", Self::short_agent_label(&name))
                        };
                        (
                            title,
                            Self::harness_kind_icon(kind),
                            None,
                            false,
                            false,
                            false,
                            format!("New tab · {name}"),
                        )
                    }
                };

            let status_indicator: AnyElement = if running {
                if reduced_motion {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .text_color(theme.accent_blue)
                        .child(motion::spinner_frame(Duration::ZERO).to_string())
                        .into_any_element()
                } else {
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .h(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.0))
                        .text_color(theme.accent_blue)
                        .with_animation(
                            SharedString::from(format!("tab_spin_{idx}")),
                            Animation::new(motion::SPIN_PERIOD).repeat(),
                            |el, phase| {
                                let elapsed = Duration::from_secs_f32(
                                    phase * motion::SPIN_PERIOD.as_secs_f32(),
                                );
                                el.child(motion::spinner_frame(elapsed).to_string())
                            },
                        )
                        .into_any_element()
                }
            } else if needs_approval {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.5)).rounded_full().bg(theme.warning_amber))
                    .into_any_element()
            } else if unread {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().size(px(6.5)).rounded_full().bg(theme.accent_blue))
                    .into_any_element()
            } else {
                div()
                    .flex_none()
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::icon_svg(icon_name, 12.0).text_color(if is_active {
                        theme.accent_blue
                    } else {
                        theme.mockup_text_dim
                    }))
                    .into_any_element()
            };

            let mut tab_el = div()
                .id(SharedString::from(format!("browser_tab_{idx}")))
                .debug_selector(move || format!("browser_tab_{idx}"))
                .flex_1()
                .min_w(px(72.0))
                .max_w(px(188.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(8.0))
                .border_1()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .overflow_hidden()
                .tooltip(text_tooltip(tooltip_text))
                .when(is_active, |el| {
                    el.bg(theme.mockup_surface)
                        .border_color(theme.mockup_border_strong)
                        .text_color(theme.mockup_text_bright)
                })
                .when(!is_active, |el| {
                    el.border_color(gpui::transparent_black())
                        .text_color(theme.mockup_text_muted)
                        .hover(|s| {
                            s.bg(theme.mockup_row_hover)
                                .text_color(theme.mockup_text)
                        })
                })
                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_tab(idx, cx);
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_tab(idx, cx);
                }))
                .child(status_indicator)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(12.0))
                        .font_weight(if is_active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(title),
                );

            if let Some(tag) = agent_tag {
                tab_el = tab_el.child(
                    div()
                        .flex_none()
                        .px(px(4.5))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(theme.mockup_pill)
                        .text_size(theme.font(9.5))
                        .text_color(theme.mockup_text_dim)
                        .child(tag),
                );
            }

            if show_close {
                tab_el = tab_el.child(
                    div()
                        .id(SharedString::from(format!("browser_tab_close_{idx}")))
                        .debug_selector(move || format!("browser_tab_close_{idx}"))
                        .flex_none()
                        .size(px(16.0))
                        .rounded(px(4.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(theme.mockup_text_dim)
                        .hover(|s| {
                            s.bg(theme.mockup_pill_hover)
                                .text_color(theme.mockup_text_bright)
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_tab(idx, cx);
                        }))
                        .child(crate::ui::icon_svg("x", 10.5)),
                );
            }

            row = row.child(tab_el);
        }

        let new_tab_btn = div()
            .id("browser_new_tab")
            .debug_selector(|| "browser_new_tab".to_string())
            .flex_none()
            .size(px(26.0))
            .rounded(px(7.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(theme.mockup_text_muted)
            .hover(|s| {
                s.bg(theme.mockup_row_hover)
                    .text_color(theme.mockup_text_bright)
            })
            .tooltip(text_tooltip("New tab (\u{2318}T)"))
            .on_click(cx.listener(|this, _, _, cx| this.open_new_tab(cx)))
            .child(crate::ui::icon_svg("plus", 13.0));

        row.child(new_tab_btn).child(
            platform::titlebar_drag_region(drag_selector)
                .flex_1()
                .h_full()
                .min_w(px(28.0)),
        )
    }

    fn create_session_for_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        if !self.harness.is_hex_active() {
            self.create_harness_session_for_prompt(text, cx);
            return;
        }
        if !self.bridge.is_connected() {
            self.home_connection_error = Some(
                "Not connected to the HEX runtime — cannot start a new chat.".to_string(),
            );
            cx.notify();
            return;
        }
        self.pending_home_prompt = Some(text);
        self.creating_session = true;
        self.home_connection_error = None;
        let generation = self.begin_session_navigation();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let mode = self.session_mode;
        let cwd = (mode != SessionMode::Chat).then(|| self.workspace.to_string_lossy().to_string());
        let model = self.model_id.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .new_session_full_with_mode(cwd.as_deref(), model.as_deref(), Some(mode))
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.creating_session = false;
                if view.session_load_generation != generation {
                    view.pending_home_prompt = None;
                    return;
                }
                match res {
                    Ok(Ok(resp)) => view.adopt_session(resp, true, cx),
                    Ok(Err(err)) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error = Some(format!("Could not create session: {err}"));
                        cx.notify();
                    }
                    Err(err) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error = Some(format!("Session task aborted: {err}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Turns
    // ------------------------------------------------------------------

    fn trigger_composer_bloom(&mut self) {
        self.composer_bloom_gen = self.composer_bloom_gen.wrapping_add(1).max(1);
    }

    fn submit_prompt(&mut self, cx: &mut Context<Self>) {
        let text = self.content.trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        self.trigger_composer_bloom();
        self.submit_text(text, cx);
    }

    fn prompt_params(
        &self,
        session_id: &str,
        text: &str,
        attachments: Vec<String>,
    ) -> SessionPromptParams {
        let mut params = if attachments.is_empty() {
            SessionPromptParams::new_text(session_id, text)
        } else {
            SessionPromptParams::new_text_with_attachments(session_id, text, attachments)
        };
        params.project_session_id = self
            .team_workspace
            .live_status()
            .map(|status| status.project_session_id.clone());
        params.with_mode(self.session_mode)
    }

    fn apply_session_mode(&mut self, session_id: &str, mode: SessionMode) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.session_mode = mode;
            if mode != SessionMode::Chat {
                self.last_project_mode = mode;
            }
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.mode = mode;
        }
    }

    fn toggle_chat_mode(&mut self, cx: &mut Context<Self>) {
        if self.active_turn_running() {
            return;
        }
        let target = if self.session_mode == SessionMode::Chat {
            self.last_project_mode
        } else {
            self.last_project_mode = self.session_mode;
            SessionMode::Chat
        };
        self.set_session_mode(target, cx);
    }

    /// Canonical composer mode → harness-native mode id. HEX speaks its own wire
    /// modes through the bridge; Claude Code names its permission modes
    /// differently; ACP agents advertise their own ids, where the lowercase
    /// canonical name is the only honest guess; Codex fixes its policy when the
    /// thread starts.
    fn harness_mode_id(kind: hex_harness::HarnessKind, mode: SessionMode) -> Option<&'static str> {
        match (kind, mode) {
            (hex_harness::HarnessKind::Hex, _) | (hex_harness::HarnessKind::Codex, _) => None,
            (hex_harness::HarnessKind::Claude, SessionMode::Plan) => Some("plan"),
            (hex_harness::HarnessKind::Claude, SessionMode::Agent | SessionMode::Code) => {
                Some("acceptEdits")
            }
            (hex_harness::HarnessKind::Claude, SessionMode::Chat) => Some("default"),
            (hex_harness::HarnessKind::Acp, SessionMode::Plan) => Some("plan"),
            (hex_harness::HarnessKind::Acp, SessionMode::Agent) => Some("agent"),
            (hex_harness::HarnessKind::Acp, SessionMode::Code) => Some("code"),
            (hex_harness::HarnessKind::Acp, SessionMode::Chat) => Some("chat"),
        }
    }

    fn set_session_mode(&mut self, mode: SessionMode, cx: &mut Context<Self>) {
        if mode != SessionMode::Chat {
            self.last_project_mode = mode;
        }
        self.session_mode = mode;
        self.trigger_composer_bloom();
        if let Some(session_id) = self.shell.active_session_id.clone() {
            let bridge = self.bridge.clone();
            let adapter = self.harness.adapter_for_session(&session_id);
            let harness_kind = adapter.kind();
            // A resumed session can be keyed by a UI id that differs from its
            // native one; the adapter needs the native id.
            let native_id = self
                .harness
                .resume_target(&session_id)
                .map(|entry| entry.native_session_id)
                .unwrap_or_else(|| session_id.clone());
            let rt = self.rt.clone();
            let sid = session_id.clone();
            cx.spawn(async move |this, cx| {
                let result = rt
                    .spawn(async move {
                        if harness_kind == hex_harness::HarnessKind::Hex {
                            return bridge
                                .set_session_mode(&sid, mode)
                                .await
                                .map(|_| ())
                                .map_err(|error| error.to_string());
                        }
                        match Self::harness_mode_id(harness_kind, mode) {
                            Some(native_mode) => {
                                let target = hex_harness::SessionRef::new(
                                    adapter.instance().id.clone(),
                                    native_id,
                                );
                                adapter
                                    .set_mode(&target, native_mode)
                                    .await
                                    .map_err(|error| error.detail())
                            }
                            None => Err(format!(
                                "{} takes its mode when a session starts",
                                adapter.instance().name
                            )),
                        }
                    })
                    .await;
                this.update(cx, |view, cx| {
                    let error = match result {
                        Ok(Ok(())) => None,
                        Ok(Err(error)) => Some(error),
                        Err(error) => Some(error.to_string()),
                    };
                    if let Some(error) = error {
                        if view.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                            view.shell.feed.add_system_notice(format!(
                                "Could not apply {} mode to the runtime: {error}",
                                mode.label()
                            ));
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
        }
        cx.notify();
    }

    fn route_slash_command(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(dispatch) = parse_slash_dispatch(text) else {
            return false;
        };
        self.reset_editor(cx);
        match dispatch {
            SlashDispatch::SetMode { mode, goal } => {
                self.set_session_mode(mode, cx);
                if goal.is_empty() {
                    let detail = match mode {
                        SessionMode::Plan => "Read-only planning enabled.",
                        SessionMode::Agent => "Autonomous agent execution enabled.",
                        SessionMode::Code => "Direct code execution enabled.",
                        SessionMode::Chat => "General chat mode enabled.",
                    };
                    self.shell.feed.add_system_notice(detail);
                    cx.notify();
                } else {
                    self.submit_text(goal, cx);
                }
            }
            SlashDispatch::CycleMode => {
                let mode = self.session_mode.next();
                self.set_session_mode(mode, cx);
                self.shell
                    .feed
                    .add_system_notice(format!("Switched to {} mode.", mode.label()));
                cx.notify();
            }
            SlashDispatch::InvalidMode(mode) => {
                self.shell.feed.add_system_notice(format!(
                    "Unknown mode \"{mode}\". Choose /plan, /agent, /code, or /chat."
                ));
                cx.notify();
            }
        }
        true
    }

    fn submit_clarification_choice(&mut self, option: String, cx: &mut Context<Self>) {
        self.send_clarification_response(option.clone(), Some(option), false, cx);
    }

    fn skip_clarification(&mut self, cx: &mut Context<Self>) {
        self.send_clarification_response(String::new(), None, true, cx);
    }

    fn send_clarification_response(
        &mut self,
        answer: String,
        selected_option: Option<String>,
        skipped: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.planning.clarification.as_ref() else {
            return;
        };
        if state.submitting {
            return;
        }
        let request = state.request.clone();
        let answer = answer.trim().to_string();
        if !skipped {
            if answer.chars().count() > 4000 {
                self.shell.feed.add_system_notice(
                    "Clarification answers must be 4,000 characters or fewer.".to_string(),
                );
                cx.notify();
                return;
            }
            if let Some(option) = &selected_option {
                if !request.options.iter().any(|candidate| candidate == option) {
                    self.shell.feed.add_system_notice(
                        "That clarification option is no longer available.".to_string(),
                    );
                    cx.notify();
                    return;
                }
            } else if !request.allow_freeform {
                self.shell.feed.add_system_notice(
                    "Choose one of the clarification options or skip the question.".to_string(),
                );
                cx.notify();
                return;
            }
            if answer.is_empty() && selected_option.is_none() {
                self.shell.feed.add_system_notice(
                    "Type a clarification answer or skip the question.".to_string(),
                );
                cx.notify();
                return;
            }
        }
        if !self.bridge.is_connected() {
            self.close_clarification(
                &request.session_id,
                "Clarification closed because the runtime connection was lost.".to_string(),
            );
            self.sync_transport_state();
            cx.notify();
            return;
        }

        self.planning
            .clarification
            .as_mut()
            .expect("clarification present")
            .submitting = true;
        let session_id = request.session_id.clone();
        let clarify_id = request.clarify_id.clone();
        let freeform = selected_option.is_none() && !skipped;
        let params = ClarifyResponseParams {
            clarify_id: clarify_id.clone(),
            session_id: Some(session_id.clone()),
            answer: answer.clone(),
            selected_option,
            skipped,
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { bridge.send_clarify_response(params).await })
                .await;
            this.update(cx, |view, cx| {
                if !view.finish_clarification(&session_id, &clarify_id) {
                    return;
                }
                let outcome = match result {
                    Ok(Ok(response)) if response.applied != Some(false) => {
                        if skipped {
                            ClarifyOutcome::Skipped
                        } else {
                            ClarifyOutcome::Answered(answer.clone())
                        }
                    }
                    Ok(Ok(_)) => ClarifyOutcome::Closed(
                        "Clarification was closed before the response was applied.".to_string(),
                    ),
                    Ok(Err(error)) => {
                        ClarifyOutcome::Closed(format!("Clarification response failed: {error}"))
                    }
                    Err(error) => ClarifyOutcome::Closed(format!(
                        "Clarification response task aborted: {error}"
                    )),
                };
                view.record_clarify_outcome(&session_id, ClarifyCard { request, outcome });
                if view.shell.active_session_id.as_deref() == Some(session_id.as_str())
                    && freeform
                    && view.content.trim() == answer
                {
                    view.reset_editor(cx);
                }
                view.sync_transport_state();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn latest_plan_card(&self, path: &str) -> Option<PlanArtifactCard> {
        self.shell
            .feed
            .messages
            .iter()
            .rev()
            .find_map(|item| match item.as_ref() {
                MessageItem::PlanArtifact(card) if card.plan.path == path => Some(card.clone()),
                _ => None,
            })
    }

    fn handle_plan_action(
        &mut self,
        path: &str,
        action: PlanAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.latest_plan_card(path) else {
            self.shell
                .feed
                .add_system_notice("That plan is no longer available in this session.".to_string());
            cx.notify();
            return;
        };
        match action {
            PlanAction::Copy => {
                let Some(markdown) = card.plan.markdown else {
                    self.shell.feed.add_system_notice(
                        "Plan content was not included in the notification.".to_string(),
                    );
                    cx.notify();
                    return;
                };
                cx.write_to_clipboard(ClipboardItem::new_string(markdown));
            }
            PlanAction::Open => {
                let Some(target) = card.confined_workspace_path(&self.workspace) else {
                    self.shell.feed.add_system_notice(
                        "Plan file is missing or outside the workspace's .hex/plans/ directory."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                };
                #[cfg(target_os = "macos")]
                {
                    let rt = self.rt.clone();
                    cx.spawn(async move |this, cx| {
                        let result = rt
                            .spawn(async move {
                                tokio::process::Command::new("open")
                                    .arg(target)
                                    .output()
                                    .await
                            })
                            .await;
                        this.update(cx, |view, cx| {
                            if !matches!(result, Ok(Ok(output)) if output.status.success()) {
                                view.shell.feed.add_system_notice(
                                    "macOS could not open the plan file.".to_string(),
                                );
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = target;
                    self.shell.feed.add_system_notice(
                        "Opening plan files is supported on macOS only.".to_string(),
                    );
                    cx.notify();
                }
            }
            PlanAction::Implement => {
                if self.active_turn_running() || self.planning.clarification.is_some() {
                    self.shell.feed.add_system_notice(
                        "Finish the current turn or clarification before implementing the plan."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                }
                let Some(_) = card.confined_workspace_path(&self.workspace) else {
                    self.shell.feed.add_system_notice(
                        "Plan file is missing or outside the workspace's .hex/plans/ directory."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                };
                let Some(session_id) = self.shell.active_session_id.clone() else {
                    return;
                };
                let prompt = format!(
                    "Implement the plan at {}. Follow it and complete the work.",
                    card.plan.path
                );
                let bridge = self.bridge.clone();
                let rt = self.rt.clone();
                let mode_session_id = session_id.clone();
                cx.spawn(async move |this, cx| {
                    let result = rt
                        .spawn(async move {
                            bridge.set_session_mode(&mode_session_id, SessionMode::Agent).await
                        })
                        .await;
                    this.update(cx, |view, cx| {
                        match result {
                            Ok(Ok(_)) => {
                                view.apply_session_mode(&session_id, SessionMode::Agent);
                                if view.shell.active_session_id.as_deref() == Some(session_id.as_str())
                                    && !view.active_turn_running()
                                    && view.planning.clarification.is_none()
                                {
                                    view.submit_text(prompt, cx);
                                }
                            }
                            Ok(Err(error)) => {
                                if view.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                                    view.shell.feed.add_system_notice(format!(
                                        "Could not switch to Agent mode before implementing the plan: {error}"
                                    ));
                                    cx.notify();
                                }
                            }
                            Err(error) => {
                                if view.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                                    view.shell.feed.add_system_notice(format!(
                                        "Mode-switch task aborted before implementing the plan: {error}"
                                    ));
                                    cx.notify();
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
            PlanAction::Refine => {
                if self.active_turn_running() || self.planning.clarification.is_some() {
                    self.shell.feed.add_system_notice(
                        "Finish the current turn or clarification before refining the plan."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                }
                if card.confined_workspace_path(&self.workspace).is_none() {
                    self.shell.feed.add_system_notice(
                        "Plan file is missing or outside the workspace's .hex/plans/ directory."
                            .to_string(),
                    );
                    cx.notify();
                    return;
                }
                self.set_session_mode(SessionMode::Plan, cx);
                self.set_editor_content(format!("Refine the plan at {}: ", card.plan.path), cx);
                self.sync_draft(false, cx);
                self.focus_handle.focus(window);
            }
        }
    }

    fn submit_text(&mut self, text: String, cx: &mut Context<Self>) {
        if self.planning.clarification.is_some() {
            self.send_clarification_response(text, None, false, cx);
            return;
        }
        if self.active_turn_running() {
            self.queue_prompt(text, cx);
            return;
        }
        if self.route_slash_command(&text, cx) {
            return;
        }
        if let Some(plan) = self.pending_edit_resend.clone() {
            if self.shell.active_session_id.as_deref() == Some(plan.session_id.as_str()) {
                if self.creating_session {
                    self.shell
                        .feed
                        .add_system_notice("Already creating a session — try again in a moment.");
                    cx.notify();
                    return;
                }
                if !self.bridge.is_connected() {
                    self.shell.feed.add_system_notice(
                        "Not connected to the HEX runtime — cannot fork the chat.",
                    );
                    cx.notify();
                    return;
                }
                self.pending_edit_resend = None;
                let attachments = self.take_composer_input(&plan.session_id, cx);
                self.create_fork(plan.items, plan.turns, Some((text, attachments)), plan.title, cx);
                return;
            }
            self.pending_edit_resend = None;
        }
        if self.show_home {
            self.create_session_for_prompt(text, cx);
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            self.shell
                .feed
                .add_system_notice("No active session yet — waiting for the HEX runtime.");
            cx.notify();
            return;
        };

        let attachments = self.take_composer_input(&session_id, cx);
        self.start_turn(session_id, text, attachments, cx);
    }

    /// Clears the composer once its contents head for a turn or the queue.
    fn take_composer_input(&mut self, session_id: &str, cx: &mut Context<Self>) -> Vec<String> {
        let attachments = std::mem::take(&mut self.attachments);
        for path in &attachments {
            self.attachment_reveal(cx, path).remove(cx);
        }
        self.outgoing_attachments.clear();
        self.reset_editor(cx);
        if self.drafts.remove(session_id) {
            self.flush_drafts();
        }
        attachments
    }

    /// Holds a prompt while the active turn runs; the next one starts
    /// automatically when the turn finishes. Slash commands keep their
    /// existing no-op treatment mid-turn.
    fn queue_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim_start().starts_with('/') {
            self.shell.feed.add_system_notice(
                "Slash commands run at the start of a turn — send it when the current turn finishes.",
            );
            cx.notify();
            return;
        }
        if text.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        // A queued send must never silently fork: cancel any armed
        // edit-and-resend so the queued prompt sends as a normal turn.
        if let Some(plan) = &self.pending_edit_resend {
            if plan.session_id == session_id {
                self.pending_edit_resend = None;
                self.shell.feed.add_system_notice(
                    "Edit-and-resend cancelled — the queued prompt will send as a normal turn.",
                );
            }
        }
        let text_chars = text.chars().count();
        if let Some(queue) = self.queued_prompts.get(&session_id) {
            if queue.at_prompt_cap() {
                self.shell.feed.add_system_notice(format!(
                    "Prompt queue is full ({} prompts); send this one after the turn finishes.",
                    crate::prompt_queue::MAX_QUEUED_PROMPTS
                ));
                cx.notify();
                return;
            }
            if queue.at_char_cap(text_chars) {
                self.shell.feed.add_system_notice(format!(
                    "Queued prompts would exceed the {}-character budget; send this one after the turn finishes.",
                    crate::prompt_queue::MAX_QUEUED_CHARS
                ));
                cx.notify();
                return;
            }
        }
        let attachments = self.take_composer_input(&session_id, cx);
        self.queued_prompts
            .entry(session_id)
            .or_default()
            .push(text, attachments);
        cx.notify();
    }

    /// Runs the next queued prompt after a turn ends or its session becomes
    /// active again. Background sessions keep their queue until selected.
    fn drain_prompt_queue(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.shell.active_session_id.as_deref() != Some(session_id) {
            return;
        }
        if self.active_turn_running() || self.planning.clarification.is_some() {
            return;
        }
        let next = self
            .queued_prompts
            .get_mut(session_id)
            .and_then(PromptQueue::take_front);
        let Some(next) = next else {
            self.queued_prompts.remove(session_id);
            return;
        };
        if self
            .queued_prompts
            .get(session_id)
            .is_some_and(PromptQueue::is_empty)
        {
            self.queued_prompts.remove(session_id);
        }
        // A queued send must never silently fork over an armed edit.
        if let Some(plan) = &self.pending_edit_resend {
            if plan.session_id == session_id {
                self.pending_edit_resend = None;
                self.shell.feed.add_system_notice(
                    "Edit-and-resend cancelled — the queued prompt sends as a normal turn.",
                );
            }
        }
        self.trigger_composer_bloom();
        self.start_turn(session_id.to_string(), next.text, next.attachments, cx);
    }

    /// Sends a queued prompt now: stops the running turn, then the promoted
    /// entry starts as soon as the turn unwinds.
    fn steer_queued_prompt(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        let Some(queue) = self.queued_prompts.get_mut(&session_id) else {
            return;
        };
        if !queue.promote(id) {
            return;
        }
        if self.active_turn_running() {
            self.cancel_turn(cx);
        } else {
            self.drain_prompt_queue(&session_id, cx);
        }
        cx.notify();
    }

    /// Drops a queued prompt, returning its text to the composer when blank.
    fn remove_queued_prompt(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        let removed = self
            .queued_prompts
            .get_mut(&session_id)
            .and_then(|queue| queue.remove(id));
        let Some(entry) = removed else {
            return;
        };
        if self.content.trim().is_empty() && self.attachments.is_empty() {
            self.attachments = entry.attachments;
            self.set_editor_content(entry.text, cx);
            self.sync_draft(false, cx);
        }
        if self
            .queued_prompts
            .get(&session_id)
            .is_some_and(PromptQueue::is_empty)
        {
            self.queued_prompts.remove(&session_id);
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Workspace @-mentions
    // ------------------------------------------------------------------

    fn mention_query(&self) -> Option<(usize, String)> {
        crate::workspace_files::mention_token(&self.content, self.cursor_offset())
    }

    fn mention_entries(&self) -> Vec<MentionEntry> {
        let Some((at, query)) = self.mention_query() else {
            return Vec::new();
        };
        if self.mention_dismissed == Some(at) {
            return Vec::new();
        }
        let trimmed = query.trim();
        let browse_categories = [
            MentionEntry {
                section: "Browse",
                icon: "file",
                logo: None,
                label: "Files".to_string(),
                detail: "Search workspace files".to_string(),
                kind: MentionEntryKind::Scope(MentionScope::Files),
            },
            MentionEntry {
                section: "Browse",
                icon: "folder",
                logo: None,
                label: "Directories".to_string(),
                detail: "Search workspace folders".to_string(),
                kind: MentionEntryKind::Scope(MentionScope::Directories),
            },
            MentionEntry {
                section: "Browse",
                icon: "chat",
                logo: None,
                label: "Conversation".to_string(),
                detail: "Search conversations".to_string(),
                kind: MentionEntryKind::Scope(MentionScope::Conversations),
            },
            MentionEntry {
                section: "Browse",
                icon: "terminal",
                logo: None,
                label: "Terminal".to_string(),
                detail: "Reference terminal context".to_string(),
                kind: MentionEntryKind::TerminalContext,
            },
        ];

        let mut entries = Vec::new();
        match self.mention_scope {
            Some(MentionScope::Files) => {
                for relative in crate::workspace_files::rank(&self.mention_files, trimmed, 12) {
                    let (parent, name) = match relative.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), relative.clone()),
                    };
                    entries.push(MentionEntry {
                        section: "Files",
                        icon: "file",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::File(relative),
                    });
                }
            }
            Some(MentionScope::Directories) => {
                for relative in crate::workspace_files::rank(&self.mention_folders, trimmed, 12) {
                    let clean = relative.trim_end_matches('/');
                    let (parent, name) = match clean.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), clean.to_string()),
                    };
                    entries.push(MentionEntry {
                        section: "Directories",
                        icon: "folder",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::Directory(relative),
                    });
                }
            }
            Some(MentionScope::Conversations) => {
                let mut matched: Vec<_> = self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .filter(|s| !s.is_archived)
                    .filter_map(|s| {
                        crate::workspace_files::fuzzy_score(&s.title, trimmed)
                            .map(|score| (score, s))
                    })
                    .collect();
                matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                for (_, session) in matched.into_iter().take(10) {
                    let detail = session
                        .project_name()
                        .map(str::to_string)
                        .unwrap_or_default();
                    entries.push(MentionEntry {
                        section: "Conversations",
                        icon: "chat",
                        logo: None,
                        label: session.title.clone(),
                        detail,
                        kind: MentionEntryKind::Conversation {
                            id: session.id.clone(),
                            title: session.title.clone(),
                        },
                    });
                }
            }
            None if trimmed.is_empty() => {
                entries.extend(browse_categories);
                let mut seen_plugins = std::collections::HashSet::new();
                for ext in &self.extensions_page.extensions {
                    if seen_plugins.insert(ext.name.to_lowercase()) {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((ext.id.clone(), ext.category.clone())),
                            label: ext.name.clone(),
                            detail: ext.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: ext.name.clone(),
                            },
                        });
                    }
                }
                for skill in &self.extensions_page.runtime_skills {
                    if seen_plugins.insert(skill.name.to_lowercase()) {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((skill.name.clone(), "skill".to_string())),
                            label: skill.name.clone(),
                            detail: skill.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: skill.name.clone(),
                            },
                        });
                    }
                }
                if seen_plugins.is_empty() {
                    entries.push(MentionEntry {
                        section: "Plugins",
                        icon: "extensions",
                        logo: None,
                        label: "Browse Extensions & Skills".to_string(),
                        detail: "Install or enable plugins in Extensions".to_string(),
                        kind: MentionEntryKind::OpenExtensions,
                    });
                }
            }
            None => {
                for entry in browse_categories {
                    if crate::workspace_files::fuzzy_score(&entry.label, trimmed).is_some() {
                        entries.push(entry);
                    }
                }
                for relative in crate::workspace_files::rank(&self.mention_files, trimmed, 5) {
                    let (parent, name) = match relative.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), relative.clone()),
                    };
                    entries.push(MentionEntry {
                        section: "Files",
                        icon: "file",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::File(relative),
                    });
                }
                for relative in crate::workspace_files::rank(&self.mention_folders, trimmed, 3) {
                    let clean = relative.trim_end_matches('/');
                    let (parent, name) = match clean.rsplit_once('/') {
                        Some((parent, name)) => (format!("{parent}/"), name.to_string()),
                        None => (String::new(), clean.to_string()),
                    };
                    entries.push(MentionEntry {
                        section: "Directories",
                        icon: "folder",
                        logo: None,
                        label: name,
                        detail: parent,
                        kind: MentionEntryKind::Directory(relative),
                    });
                }
                let mut convos: Vec<_> = self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .filter(|s| !s.is_archived)
                    .filter_map(|s| {
                        crate::workspace_files::fuzzy_score(&s.title, trimmed)
                            .map(|score| (score, s))
                    })
                    .collect();
                convos.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                for (_, session) in convos.into_iter().take(3) {
                    entries.push(MentionEntry {
                        section: "Conversations",
                        icon: "chat",
                        logo: None,
                        label: session.title.clone(),
                        detail: session
                            .project_name()
                            .map(str::to_string)
                            .unwrap_or_default(),
                        kind: MentionEntryKind::Conversation {
                            id: session.id.clone(),
                            title: session.title.clone(),
                        },
                    });
                }
                for ext in &self.extensions_page.extensions {
                    if crate::workspace_files::fuzzy_score(&ext.name, trimmed).is_some() {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((ext.id.clone(), ext.category.clone())),
                            label: ext.name.clone(),
                            detail: ext.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: ext.name.clone(),
                            },
                        });
                    }
                }
                for skill in &self.extensions_page.runtime_skills {
                    if crate::workspace_files::fuzzy_score(&skill.name, trimmed).is_some() {
                        entries.push(MentionEntry {
                            section: "Plugins",
                            icon: "extensions",
                            logo: Some((skill.name.clone(), "skill".to_string())),
                            label: skill.name.clone(),
                            detail: skill.description.clone(),
                            kind: MentionEntryKind::Extension {
                                name: skill.name.clone(),
                            },
                        });
                    }
                }
            }
        }
        entries
    }

    fn mention_popover_open(&self) -> bool {
        self.mention_query().is_some()
            && (self.mention_scope.is_some() || !self.mention_entries().is_empty())
    }

    /// Indexes the workspace on first use, re-indexes after a workspace
    /// switch, and rescans in the background once the index goes stale so
    /// files created mid-session appear in `@`-mentions.
    fn ensure_mention_files(&mut self, cx: &mut Context<Self>) {
        if self.mention_scan_started {
            return;
        }
        let same_workspace = self.mention_scan_workspace.as_deref() == Some(self.workspace.as_path());
        if same_workspace
            && self
                .mention_scanned_at
                .is_some_and(|scanned| scanned.elapsed() < MENTION_RESCAN_TTL)
        {
            return;
        }
        self.mention_scan_started = true;
        self.mention_scan_workspace = Some(self.workspace.clone());
        if !same_workspace {
            self.mention_files.clear();
            self.mention_folders.clear();
            self.mention_selected = 0;
            self.mention_scanned_at = None;
        }
        let workspace = self.workspace.clone();
        let scanned = workspace.clone();
        cx.spawn(async move |this, cx| {
            let (files, folders) = cx
                .background_executor()
                .spawn(async move {
                    let files = crate::workspace_files::scan(&workspace);
                    let folders = crate::workspace_files::folders_from_files(&files);
                    (files, folders)
                })
                .await;
            this.update(cx, |view, cx| {
                view.mention_scan_started = false;
                // A workspace switch may have started a different scan; only
                // the scan for the current workspace may update the index.
                if view.mention_scan_workspace.as_deref() == Some(scanned.as_path()) {
                    view.mention_files = files;
                    view.mention_folders = folders;
                    view.mention_scanned_at = Some(Instant::now());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn move_mention_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.mention_entries().len();
        if count == 0 {
            return;
        }
        self.mention_selected =
            (self.mention_selected as isize + delta).rem_euclid(count as isize) as usize;
        if let Some(&child) = self.mention_child_indices.get(self.mention_selected) {
            self.mention_scroll.scroll_to_item(child);
        }
        cx.notify();
    }

    /// Replaces the active `@token` with the highlighted entry (or drills into a category).
    fn accept_mention(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let entries = self.mention_entries();
        let Some(entry) = entries
            .get(self.mention_selected.min(entries.len().saturating_sub(1)))
            .cloned()
        else {
            return false;
        };
        self.accept_mention_entry(entry, window, cx)
    }

    fn accept_mention_entry(
        &mut self,
        entry: MentionEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((start, _)) = self.mention_query() else {
            return false;
        };
        let cursor = self.cursor_offset();
        let replace_token = |this: &mut Self, insert: &str| {
            let mut content = String::with_capacity(this.content.len() + insert.len());
            content.push_str(&this.content[..start]);
            content.push_str(insert);
            content.push_str(&this.content[cursor..]);
            this.content = content;
            let position = start + insert.len();
            this.selected_range = position..position;
            this.selection_reversed = false;
            this.marked_range = None;
            this.mention_selected = 0;
            this.mention_dismissed = None;
            this.composer_undo_break = true;
        };
        match entry.kind {
            MentionEntryKind::Scope(scope) => {
                replace_token(self, "@");
                self.mention_scope = Some(scope);
                cx.notify();
                return true;
            }
            MentionEntryKind::File(relative) => {
                replace_token(self, &format!("@{relative} "));
                self.mention_scope = None;
                let path = self
                    .workspace
                    .join(&relative)
                    .to_string_lossy()
                    .to_string();
                self.stage_attachment(path, window, cx);
            }
            MentionEntryKind::Directory(relative) => {
                replace_token(self, &format!("@{relative} "));
                self.mention_scope = None;
            }
            MentionEntryKind::Conversation { title, .. } => {
                let token = if title.contains(char::is_whitespace) {
                    format!("@\"{title}\" ")
                } else {
                    format!("@{title} ")
                };
                replace_token(self, &token);
                self.mention_scope = None;
            }
            MentionEntryKind::TerminalContext => {
                replace_token(self, "@terminal ");
                self.mention_scope = None;
            }
            MentionEntryKind::Extension { name } => {
                replace_token(self, &format!("@{name} "));
                self.mention_scope = None;
            }
            MentionEntryKind::OpenExtensions => {
                replace_token(self, "");
                self.mention_scope = None;
                self.open_extensions(cx);
            }
        }
        self.sync_draft(true, cx);
        cx.notify();
        true
    }

    fn handle_mention_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control || keystroke.modifiers.alt
        {
            return false;
        }
        match keystroke.key.as_str() {
            "escape" => {
                self.mention_dismissed = self.mention_query().map(|(at, _)| at);
                self.mention_scope = None;
                cx.notify();
                true
            }
            "backspace" if self.mention_scope.is_some() => {
                if self
                    .mention_query()
                    .is_some_and(|(_, query)| query.is_empty())
                {
                    self.mention_scope = None;
                    self.mention_selected = 0;
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            "up" | "arrowup" => {
                self.move_mention_selection(-1, cx);
                true
            }
            "down" | "arrowdown" => {
                self.move_mention_selection(1, cx);
                true
            }
            "enter" | "tab" => self.accept_mention(window, cx),
            _ => false,
        }
    }

    fn start_turn(
        &mut self,
        session_id: String,
        text: String,
        attachments: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.shell
            .feed
            .add_user_message_with_attachments(text.clone(), attachments.clone());
        // Create the turn's assistant message up front so streamed deltas, tool
        // cards, and the authoritative response all reconcile into one message
        // regardless of which path wins the race.
        let assistant_id = self.shell.feed.start_assistant_streaming();
        self.turn_assistants
            .insert(session_id.clone(), assistant_id);

        if self
            .shell
            .sidebar
            .session_list
            .selected_session()
            .map(|session| {
                matches!(session.title.as_str(), "New Chat" | "Untitled chat")
            })
            .unwrap_or(false)
        {
            let title = session_title_from_prompt(&text);
            self.apply_session_rename(&session_id, &title, cx);
        }
        if let Some(session) = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter_mut()
            .find(|session| session.id == session_id)
        {
            session.message_count += 1;
            session.updated_at = Some(chrono::Utc::now());
        }

        self.running_turns.insert(session_id.clone());
        self.turn_started.insert(session_id.clone(), Instant::now());
        self.ensure_sidebar_process_poll(cx);
        self.sync_transport_state();
        cx.notify();

        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let workspace = self.workspace.clone();
        // A forked session carries the source transcript as a prompt prefix on
        // its first turn only; the bubble keeps the operator's own text.
        let prompt_text = match self.fork_context.remove(&session_id) {
            Some(seed) => format!("{seed}\n\n{text}"),
            None => text.clone(),
        };
        // A session owned by a non-HEX harness runs its turn on that adapter.
        if !self.harness.is_hex_session(&session_id) {
            let adapter = self.harness.adapter_for_session(&session_id);
            let session =
                hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
            let request = hex_harness::PromptRequest {
                text: prompt_text,
                attachments,
            };
            let rt = self.rt.clone();
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move { adapter.prompt(&session, request).await })
                    .await;
                this.update(cx, |view, cx| {
                    let result = match res {
                        Ok(Ok(())) => Ok(Ok(SessionPromptResponse {
                            session_id: session_id.clone(),
                            status: "completed".to_string(),
                            content: Vec::new(),
                            task_id: None,
                            response_chars: None,
                            turn_index: None,
                        })),
                        Ok(Err(err)) => Ok(Err(AcpError::InvalidResponse(err.detail()))),
                        Err(err) => Err(err),
                    };
                    view.finish_turn(&session_id, result, cx)
                })
                .ok();
            })
            .detach();
            return;
        }
        let params = self.prompt_params(&session_id, &prompt_text, attachments);
        cx.spawn(async move |this, cx| {
            // The snapshot must land before the prompt reaches the agent, or
            // the agent's first file writes race it and rollback is incomplete.
            Self::capture_turn_checkpoint(&session_id, &workspace, rt.clone()).await;
            let result = rt
                .spawn(async move { bridge.send_prompt_params(params).await })
                .await;
            this.update(cx, |view, cx| view.finish_turn(&session_id, result, cx))
                .ok();
        })
        .detach();
    }

    fn finish_turn(
        &mut self,
        session_id: &str,
        result: Result<Result<SessionPromptResponse, AcpError>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        self.running_turns.remove(session_id);
        self.close_clarification(
            session_id,
            "Turn ended before the clarification was answered.".to_string(),
        );
        self.notify_turn_finished(session_id);
        if let Some(duration_ms) = self
            .turn_started
            .remove(session_id)
            .map(|started| started.elapsed().as_millis() as u64)
        {
            let succeeded = matches!(&result, Ok(Ok(resp)) if resp.is_completed());
            let event = Self::telemetry_event(
                "client_health",
                std::collections::BTreeMap::from([
                    ("duration_ms".to_string(), serde_json::json!(duration_ms)),
                    ("count".to_string(), serde_json::json!(1)),
                    ("success".to_string(), serde_json::json!(succeeded)),
                ]),
            );
            self.record_telemetry(event, cx);
        }
        let is_active = self.shell.active_session_id.as_deref() == Some(session_id);
        if !is_active && self.session_is_tab_open(session_id) {
            self.unread_tabs.insert(session_id.to_string());
        }
        let feed: &mut MessageFeed = if is_active {
            &mut self.shell.feed
        } else {
            match Self::cached_session_mut_parts(&mut self.tab_sessions, &mut self.sessions, session_id) {
                Some(state) => &mut state.feed,
                None => {
                    self.sync_transport_state();
                    self.drain_prompt_queue(session_id, cx);
                    cx.notify();
                    return;
                }
            }
        };

        feed.finish_streaming();
        let turn_assistant = self.turn_assistants.get(session_id).cloned();
        match result {
            Ok(Ok(resp)) => {
                if resp.is_completed() {
                    let text = resp.text_content();
                    apply_authoritative_final(
                        feed,
                        turn_assistant.as_deref(),
                        &text,
                        &self.current_model,
                    );
                    if resp.turn_index.is_some() && resp.response_chars.is_some() {
                        let bridge = self.bridge.clone();
                        let rt = self.rt.clone();
                        let sid = session_id.to_string();
                        let assistant_id = turn_assistant.clone();
                        cx.spawn(async move |this, cx| {
                            let sid2 = sid.clone();
                            let res = rt
                                .spawn(
                                    async move { bridge.fetch_canonical_final(&sid2, &resp).await },
                                )
                                .await;
                            this.update(cx, |view, cx| {
                                view.reconcile_canonical_final(
                                    &sid,
                                    assistant_id.as_deref(),
                                    res,
                                    cx,
                                );
                            })
                            .ok();
                        })
                        .detach();
                    }
                } else if resp.status.eq_ignore_ascii_case("cancelled") {
                    feed.add_system_notice("Turn cancelled.");
                } else {
                    let detail = resp.text_content();
                    if detail.trim().is_empty() {
                        feed.add_system_notice(format!(
                            "Turn ended with status \"{}\".",
                            resp.status
                        ));
                    } else {
                        feed.add_system_notice(detail);
                    }
                }
            }
            Ok(Err(err)) => {
                feed.add_system_notice(format!("Prompt failed: {err}"));
            }
            Err(err) => {
                feed.add_system_notice(format!("Prompt task aborted: {err}"));
            }
        }
        // Drop the placeholder when the turn produced no content at all.
        if let Some(id) = turn_assistant.as_deref() {
            if let Some(pos) = feed.messages.iter().position(|m| {
                matches!(m.as_ref(), MessageItem::Assistant(a) if a.id == id && a.content.is_empty() && a.tool_calls.is_empty())
            }) {
                feed.remove_message_at(pos);
            }
        }
        self.sync_transport_state();
        self.drain_prompt_queue(session_id, cx);
        cx.notify();
    }

    /// Replace the turn's preview with the authoritative paged final (B31).
    fn reconcile_canonical_final(
        &mut self,
        session_id: &str,
        assistant_id: Option<&str>,
        res: Result<Result<String, AcpError>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        let text = match res {
            Ok(Ok(text)) => text,
            Ok(Err(err)) => {
                self.shell.feed.add_system_notice(format!(
                    "Could not fetch the full final answer: {err}. The preview may be incomplete."
                ));
                cx.notify();
                return;
            }
            Err(err) => {
                self.shell.feed.add_system_notice(format!(
                    "Final-answer task aborted: {err}. The preview may be incomplete."
                ));
                cx.notify();
                return;
            }
        };
        if text.is_empty() {
            return;
        }
        let is_active = self.shell.active_session_id.as_deref() == Some(session_id);
        let feed: &mut MessageFeed = if is_active {
            &mut self.shell.feed
        } else {
            match Self::cached_session_mut_parts(&mut self.tab_sessions, &mut self.sessions, session_id) {
                Some(state) => &mut state.feed,
                None => {
                    cx.notify();
                    return;
                }
            }
        };
        apply_authoritative_final(feed, assistant_id, &text, &self.current_model);
        cx.notify();
    }

    /// Create the first session of a chat on a non-HEX harness.
    fn create_harness_session_for_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        self.pending_home_prompt = Some(text);
        self.creating_session = true;
        self.home_connection_error = None;
        let generation = self.begin_session_navigation();
        let adapter = self.harness.active_adapter();
        let instance_id = adapter.instance().id.clone();
        let instance_name = adapter.instance().name.clone();
        let can_resume = adapter.capabilities().session_resume;
        let workspace = self.workspace.clone();
        let defaults = self
            .preferences
            .harness_defaults
            .get(instance_id.as_str())
            .cloned()
            .unwrap_or_default();
        let is_hex = adapter.kind() == hex_harness::HarnessKind::Hex;
        let model = if is_hex {
            self.model_id.clone()
        } else {
            defaults.model.clone()
        };
        let mode = if is_hex { None } else { defaults.mode.clone() };
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let cwd = workspace.to_string_lossy().to_string();
            let res = rt
                .spawn(async move {
                    if !adapter.is_connected() {
                        adapter.connect(&workspace).await?;
                    }
                    adapter
                        .new_session(hex_harness::NewSession {
                            workspace: (!cwd.is_empty()).then(|| cwd.clone()),
                            model,
                            mode,
                            title: None,
                        })
                        .await
                        .map(|session| (session, cwd))
                })
                .await;
            this.update(cx, |view, cx| {
                view.creating_session = false;
                if view.session_load_generation != generation {
                    view.pending_home_prompt = None;
                    return;
                }
                match res {
                    Ok(Ok((session, cwd))) => {
                        let native = session.native_session_id.clone();
                        view.harness
                            .record_session_on(&instance_id, &native, &native, can_resume);
                        let resp = SessionNewResponse {
                            session_id: native,
                            cwd,
                            model: String::new(),
                            mode: None,
                            provider: Some(instance_name),
                            tools_count: None,
                            skills_count: None,
                            cow_backend: None,
                            splash_text: None,
                        };
                        view.adopt_session(resp, true, cx);
                    }
                    Ok(Err(err)) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error =
                            Some(format!("Could not start the agent: {}", err.detail()));
                        cx.notify();
                    }
                    Err(err) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error =
                            Some(format!("Session task aborted: {err}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Switch the backend new sessions are created on and persist the choice.
    fn set_active_harness(&mut self, instance_id: &str, cx: &mut Context<Self>) {
        let id = hex_harness::HarnessInstanceId::new(instance_id);
        let Some(name) = self
            .harness
            .adapter_for_instance(&id)
            .map(|adapter| adapter.instance().name.clone())
        else {
            self.shell
                .feed
                .add_system_notice(format!("No installed agent matches `{instance_id}`."));
            cx.notify();
            return;
        };
        self.harness.set_active(&id);
        self.preferences.harness_instance = instance_id.to_string();
        if let Some(BrowserTab::NewTab { harness_id, .. }) =
            self.tabs.get_mut(self.active_tab_index)
        {
            *harness_id = instance_id.to_string();
        }
        self.sync_sidebar_agent_pill();
        if let Err(err) = self.save_desktop_preferences() {
            self.shell
                .feed
                .add_system_notice(format!("Could not save the agent choice: {err}"));
        }
        self.shell
            .feed
            .add_system_notice(format!("New sessions will use {name}."));
        self.shell.sidebar.provider_status.provider_name = name.clone();
        self.shell.composer.model_pill.set_model(name, "agent");
        self.apply_harness_gating(cx);
        self.start_backend(cx);
        cx.notify();
    }

    fn build_agent_picker_rows(&self) -> Vec<AgentPickerRow> {
        let active_id = self.harness.active_instance_id();
        let active_str = active_id.as_str();
        let discovery = self.harness.discovery();
        let mut rows: Vec<AgentPickerRow> = self
            .harness
            .picker_rows()
            .into_iter()
            .map(|(inst, caps)| {
                let id_str = inst.id.as_str().to_string();
                let install_hint = discovery
                    .iter()
                    .find(|candidate| candidate.id == id_str)
                    .map(|candidate| candidate.install_hint.clone())
                    .unwrap_or_default();
                AgentPickerRow {
                    id: id_str,
                    name: inst.name,
                    kind_label: inst.kind.display_name().to_string(),
                    available: true,
                    active: inst.id == active_id,
                    install_hint,
                    capabilities: Some(caps),
                }
            })
            .collect();
        // Put built-in HEX Agent at the top, followed by installed adapters.
        if let Some(hex_pos) = rows.iter().position(|row| row.id == "hex") {
            rows.swap(0, hex_pos);
        }
        for candidate in discovery {
            if !rows.iter().any(|row| row.id == candidate.id) {
                rows.push(AgentPickerRow::from_candidate(candidate, active_str, None));
            }
        }
        rows
    }

    fn open_agent_picker(&mut self, cx: &mut Context<Self>) {
        let modal = AgentPickerModal::new(self.build_agent_picker_rows());
        self.shell.open_agent_picker(modal);
        cx.notify();
    }

    fn execute_agent_picker_interaction(
        &mut self,
        interaction: AgentPickerInteraction,
        cx: &mut Context<Self>,
    ) {
        match interaction {
            AgentPickerInteraction::Select(id) => {
                if self.harness.contains(&id) {
                    self.shell.dismiss_modal();
                    self.set_active_harness(&id, cx);
                } else {
                    let info = self
                        .harness
                        .discovery()
                        .iter()
                        .find(|candidate| candidate.id == id)
                        .map(|candidate| (candidate.name.clone(), candidate.install_hint.clone()))
                        .or_else(|| {
                            if let ActiveModal::AgentPicker(modal) = &self.shell.active_modal {
                                modal
                                    .rows
                                    .iter()
                                    .find(|row| row.id == id)
                                    .map(|row| (row.name.clone(), row.install_hint.clone()))
                            } else {
                                None
                            }
                        });
                    if let ActiveModal::AgentPicker(modal) = &mut self.shell.active_modal {
                        if let Some(pos) = modal.rows.iter().position(|row| row.id == id) {
                            modal.selected_index = pos;
                        }
                        modal.status_banner = None;
                        modal.install_banner = info;
                    }
                    cx.notify();
                }
            }
            AgentPickerInteraction::Rescan => {
                let installed = self.harness.refresh_discovery();
                let rows = self.build_agent_picker_rows();
                if let ActiveModal::AgentPicker(modal) = &mut self.shell.active_modal {
                    let selected_id = modal.selected_id().map(str::to_string);
                    modal.rows = rows;
                    modal.selected_index = selected_id
                        .and_then(|id| modal.rows.iter().position(|row| row.id == id))
                        .or_else(|| modal.rows.iter().position(|row| row.active))
                        .unwrap_or(0);
                    modal.install_banner = None;
                    modal.status_banner = Some(format!(
                        "Rescanned agent backends: {installed} installed."
                    ));
                }
                cx.notify();
            }
            AgentPickerInteraction::OpenSettings => {
                self.shell.dismiss_modal();
                self.open_settings_modal(cx);
                if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                    modal.select_group(crate::ui::modals::SettingsNavGroup::Agent);
                    modal.select_section(crate::ui::modals::SettingsSection::Agents);
                }
                self.populate_agent_settings_rows();
                cx.notify();
            }
            AgentPickerInteraction::CopyInstallHint(hint) => {
                cx.write_to_clipboard(ClipboardItem::new_string(hint.clone()));
                if let ActiveModal::AgentPicker(modal) = &mut self.shell.active_modal {
                    modal.status_banner = Some(format!("Copied command: {hint}"));
                }
                cx.notify();
            }
            AgentPickerInteraction::Dismiss => {
                self.shell.dismiss_modal();
                cx.notify();
            }
        }
    }

    /// Hide HEX-only destinations for harnesses that cannot serve them. Views
    /// gate on capabilities, never on the harness name.
    fn apply_harness_gating(&mut self, cx: &mut Context<Self>) {
        let caps = self.harness.active_capabilities();
        if !caps.hex_workspaces() {
            self.show_teams = false;
            self.show_extensions = false;
            self.show_tasks = false;
            if matches!(
                self.shell.active_modal,
                ActiveModal::Extensions(_) | ActiveModal::Account(_)
            ) {
                self.shell.dismiss_modal();
            }
        }
        if !caps.modes {
            self.session_mode = SessionMode::Agent;
            self.last_project_mode = SessionMode::Agent;
        }
        if !caps.model_listing {
            self.model_catalog.clear();
        }
        cx.notify();
    }

    /// Offer every installed harness in the command palette. Selecting one
    /// switches the backend new sessions are created on.
    fn inject_harness_palette_items(&mut self) {
        let active = self.harness.active_instance_id();
        let rows: Vec<(String, String, String)> = self
            .harness
            .picker_rows()
            .into_iter()
            .map(|(instance, caps)| {
                let mut surfaces = vec!["streaming".to_string()];
                if caps.approvals {
                    surfaces.push("approvals".to_string());
                }
                if caps.session_resume {
                    surfaces.push("resume".to_string());
                }
                if caps.teams {
                    surfaces.push("teams".to_string());
                }
                if caps.vault {
                    surfaces.push("vault".to_string());
                }
                (
                    instance.id.as_str().to_string(),
                    instance.name,
                    format!(
                        "{} · {}",
                        instance.kind.display_name(),
                        surfaces.join(" · ")
                    ),
                )
            })
            .collect();
        if let ActiveModal::Palette(palette) = &mut self.shell.active_modal {
            for (id, name, subtitle) in rows {
                let title = if active.as_str() == id {
                    format!("{name} (active)")
                } else {
                    name
                };
                palette.items.push(
                    crate::ui::PaletteItem::new(
                        format!("harness_{id}"),
                        title,
                        crate::ui::modals::palette::PaletteCategory::Actions,
                        "settings",
                        PaletteAction::Custom(format!("harness:{id}")),
                    )
                    .with_subtitle(subtitle),
                );
            }
        }
    }

    fn cancel_turn(&mut self, cx: &mut Context<Self>) {
        if !self.active_turn_running() {
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        if !self.harness.is_hex_session(&session_id) {
            let adapter = self.harness.adapter_for_session(&session_id);
            let session =
                hex_harness::SessionRef::new(adapter.instance().id.clone(), session_id.clone());
            let rt = self.rt.clone();
            let cancel_session_id = session_id.clone();
            cx.spawn(async move |this, cx| {
                let res = rt.spawn(async move { adapter.cancel(&session).await }).await;
                this.update(cx, |view, cx| {
                    if matches!(res, Ok(Ok(()))) {
                        view.close_clarification(&cancel_session_id, "Turn cancelled.".to_string());
                    } else {
                        view.shell.feed.add_system_notice(
                            "Cancel request failed — the agent did not acknowledge it.",
                        );
                    }
                    view.sync_transport_state();
                    cx.notify();
                })
                .ok();
            })
            .detach();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let cancel_session_id = session_id.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.cancel_session(&cancel_session_id).await })
                .await;
            this.update(cx, |view, cx| {
                if matches!(res, Ok(Ok(()))) {
                    view.close_clarification(&session_id, "Turn cancelled.".to_string());
                } else {
                    view.shell.feed.add_system_notice(
                        "Cancel request failed — the runtime did not acknowledge it.",
                    );
                }
                view.sync_transport_state();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn regenerate(&mut self, assistant_id: &str, cx: &mut Context<Self>) {
        let messages = &self.shell.feed.messages;
        let Some(pos) = messages
            .iter()
            .position(|m| matches!(m.as_ref(), MessageItem::Assistant(a) if a.id == assistant_id))
        else {
            return;
        };
        let prompt = messages[..pos].iter().rev().find_map(|m| match m.as_ref() {
            MessageItem::User(u) => Some(u.content.clone()),
            _ => None,
        });
        match prompt {
            Some(text) => self.submit_text(text, cx),
            None => {
                self.shell
                    .feed
                    .add_system_notice("Nothing to regenerate — no preceding prompt.");
                cx.notify();
            }
        }
    }

    fn last_assistant_content(&self) -> Option<String> {
        self.shell.feed.iter_items().rev().find_map(|m| match m {
            MessageItem::Assistant(a) if !a.content.is_empty() => Some(a.content.clone()),
            _ => None,
        })
    }

    /// Current composer draft text.
    pub fn composer_text(&self) -> &str {
        &self.content
    }

    /// Whether the composer editor currently owns keyboard focus.
    pub fn is_composer_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    /// Whether the modal overlay currently owns keyboard focus.
    pub fn is_modal_focused(&self, window: &Window) -> bool {
        self.modal_focus_handle.is_focused(window)
    }

    /// Logical scroll offset of the active message feed list.
    pub fn feed_scroll_top(&self) -> (usize, Pixels) {
        let top = self.feed_list.logical_scroll_top();
        (top.item_ix, top.offset_in_item)
    }

    // ------------------------------------------------------------------
    // Approvals & palette
    // ------------------------------------------------------------------

    fn send_approval_result(&mut self, result: ToolApprovalResult, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let approval_id = result.request_id.clone();
        let choice = result.choice;
        let ttl = result.lease_seconds();
        let approval_session = match &self.shell.active_modal {
            ActiveModal::Approval(modal) if modal.request_id == approval_id => {
                modal.session_id.clone()
            }
            _ => None,
        };
        if let Some(session_id) = approval_session.as_deref() {
            if !self.harness.is_hex_session(session_id) {
                let adapter = self.harness.adapter_for_session(session_id);
                let request = hex_harness::ApprovalResponse {
                    approval_id: approval_id.clone(),
                    choice: match choice {
                        ToolApprovalChoice::Once => hex_harness::ApprovalChoice::Once,
                        ToolApprovalChoice::Session => hex_harness::ApprovalChoice::Always,
                        ToolApprovalChoice::Deny => hex_harness::ApprovalChoice::Deny,
                    },
                    option_id: None,
                    lease_ttl_seconds: ttl,
                };
                let id = approval_id.clone();
                let rt = self.rt.clone();
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { adapter.respond_approval(request).await })
                        .await;
                    this.update(cx, |view, cx| {
                        let mapped = match res {
                            Ok(Ok(())) => Ok(Ok(ApprovalDecisionResponse {
                                approval_id: id.clone(),
                                status: "applied".to_string(),
                                decision: "acp_permission".to_string(),
                                applied: Some(true),
                                outcome: Some(if choice == ToolApprovalChoice::Deny {
                                    "DENY".to_string()
                                } else {
                                    "APPROVE".to_string()
                                }),
                                lease_id: None,
                                lease_ttl_seconds: ttl,
                            })),
                            Ok(Err(err)) => Ok(Err(AcpError::InvalidResponse(err.detail()))),
                            Err(err) => Err(err),
                        };
                        view.apply_approval_outcome(&id, choice, mapped, cx);
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        if !bridge.is_connected() {
            self.apply_approval_outcome(
                &approval_id,
                choice,
                Ok(Err(AcpError::ConnectionClosed)),
                cx,
            );
            return;
        }
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let id = approval_id.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .send_approval_decision(&approval_id, choice, ttl)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.apply_approval_outcome(&id, choice, res, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Apply the server's typed approval outcome (B27).
    ///
    /// Nothing is announced before the runtime confirms it. An unapplied or
    /// failed decision leaves the modal open and retryable instead of claiming
    /// an approval that never happened.
    fn apply_approval_outcome(
        &mut self,
        approval_id: &str,
        choice: ToolApprovalChoice,
        res: Result<Result<ApprovalDecisionResponse, AcpError>, tokio::task::JoinError>,
        cx: &mut Context<Self>,
    ) {
        if let ActiveModal::Approval(modal) = &mut self.shell.active_modal {
            if modal.request_id == approval_id {
                modal.is_submitting = false;
            }
        }
        let approval_session = if let ActiveModal::Approval(modal) = &self.shell.active_modal {
            if modal.request_id == approval_id {
                modal.session_id.clone()
            } else {
                None
            }
        } else {
            None
        };
        match res {
            Ok(Ok(resp)) if resp.status == "applied" && resp.applied != Some(false) => {
                let outcome = resp.outcome.clone().unwrap_or_else(|| match choice {
                    ToolApprovalChoice::Deny => "DENY".to_string(),
                    _ => "APPROVE".to_string(),
                });
                let card_state = if outcome == "DENY" {
                    ApprovalCardState::Denied
                } else {
                    ApprovalCardState::Approved
                };
                self.mark_approval_card(&approval_id, approval_session.as_deref(), card_state);
                self.shell.dismiss_modal();
                let notice = if outcome == "DENY" {
                    "Approval denied; the runtime blocked the action.".to_string()
                } else if let (Some(lease_id), Some(ttl)) = (&resp.lease_id, resp.lease_ttl_seconds)
                {
                    format!("Approved for this session; lease {lease_id} expires in {ttl}s.")
                } else if choice == ToolApprovalChoice::Session {
                    "Approved for this session with the default scoped lease.".to_string()
                } else {
                    "Approved once; the runtime executed the action.".to_string()
                };
                self.shell.feed.add_system_notice(notice);
            }
            Ok(Ok(resp)) => {
                // B35: a late decision against an already expired/canceled/resolved
                // approval is ignored, not applied — say so precisely instead of
                // prompting a futile retry.
                self.shell
                    .feed
                    .add_system_notice(late_approval_notice(&resp.status, &resp.approval_id));
            }
            Ok(Err(err)) => {
                self.shell.feed.add_system_notice(format!(
                    "Approval decision failed: {err}. No decision confirmed; retry or deny."
                ));
            }
            Err(err) => {
                self.shell.feed.add_system_notice(format!(
                    "Approval task aborted: {err}. No decision confirmed; retry or deny."
                ));
            }
        }
        cx.notify();
    }

    /// Marks the in-feed approval card(s) with the runtime-confirmed outcome.
    fn mark_approval_card(
        &mut self,
        approval_id: &str,
        session_id: Option<&str>,
        state: ApprovalCardState,
    ) {
        let mut touched = false;
        if let Some(sid) = session_id {
            if self.shell.active_session_id.as_deref() == Some(sid) {
                touched |= self.shell.feed.update_approval_state(approval_id, state);
            } else if let Some(session) = self.cached_session_mut(sid) {
                touched |= session.feed.update_approval_state(approval_id, state);
            }
        }
        if !touched {
            self.shell.feed.update_approval_state(approval_id, state);
        }
    }

    fn execute_palette_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        match action {
            PaletteAction::NewChat => self.request_new_chat(cx),
            PaletteAction::AddProject => self.add_project_via_picker(cx),
            PaletteAction::OpenNotebooks => self.open_notebooks(cx),
            PaletteAction::SelectSession(id) => self.switch_session(id, cx),
            PaletteAction::SwitchModel => self.request_model_picker(cx),
            PaletteAction::SwitchMode(mode) => self.set_session_mode(mode, cx),
            PaletteAction::ToggleSidebar => self.toggle_sidebar_and_save(cx),
            PaletteAction::ClearHistory => {
                self.shell.feed.clear();
                cx.notify();
            }
            PaletteAction::OpenSettings => self.open_settings_modal(cx),
            PaletteAction::OpenExtensions => self.open_extensions(cx),
            PaletteAction::ReviewChanges => self.open_changes_modal(cx),
            PaletteAction::OpenCheckpoints => self.open_checkpoints_modal(cx),
            PaletteAction::OpenQuickAsk => self.open_quick_ask_modal(cx),
            PaletteAction::OpenProcesses => self.open_processes_modal(cx),
            PaletteAction::OpenSetting(key) => self.open_setting(key, cx),
            PaletteAction::ExportTranscript => self.export_transcript(cx),
            PaletteAction::Custom(label) => {
                if let Some(instance_id) = label.strip_prefix("harness:") {
                    self.set_active_harness(instance_id, cx);
                } else {
                    self.shell.feed.add_system_notice(format!(
                        "{label} is not available in the desktop yet."
                    ));
                    cx.notify();
                }
            }
        }
    }

    /// Writes the active conversation to `<workspace>/.hex/exports/` as
    /// Markdown, mirroring the on-screen feed (user bubbles, assistant prose
    /// with tool-call summaries, system notices).
    fn export_transcript(&mut self, cx: &mut Context<Self>) {
        if self.shell.feed.is_empty() {
            self.shell
                .feed
                .add_system_notice("Nothing to export yet — the transcript is empty.");
            cx.notify();
            return;
        }
        let mut md = String::from("# HEX session transcript\n\n");
        for item in self.shell.feed.iter_items() {
            match item {
                MessageItem::User(card) => {
                    md.push_str("## You\n\n");
                    md.push_str(card.content.trim());
                    md.push_str("\n\n");
                }
                MessageItem::Assistant(view) => {
                    md.push_str("## HEX");
                    if !view.model_name.is_empty() {
                        md.push_str(&format!(" ({})", view.model_name));
                    }
                    md.push_str("\n\n");
                    md.push_str(view.content.trim());
                    md.push_str("\n\n");
                    for call in &view.tool_calls {
                        let outcome = match call.status {
                            crate::ui::tool_card::ToolStatus::Running => "running",
                            crate::ui::tool_card::ToolStatus::Success => "ok",
                            crate::ui::tool_card::ToolStatus::Failed => "failed",
                        };
                        md.push_str(&format!("- Tool `{}` — {}\n", call.tool_name, outcome));
                    }
                    if !view.tool_calls.is_empty() {
                        md.push('\n');
                    }
                }
                MessageItem::SystemNotice(notice) => {
                    md.push_str(&format!("> {notice}\n\n"));
                }
                MessageItem::Approval(card) => {
                    md.push_str(&format!(
                        "> Approval `{}` — {}\n\n",
                        card.tool_name,
                        card.state.label()
                    ));
                }
                MessageItem::Clarify(card) => {
                    let outcome = match &card.outcome {
                        ClarifyOutcome::Answered(answer) => format!("answered: {answer}"),
                        ClarifyOutcome::Skipped => "skipped".to_string(),
                        ClarifyOutcome::Closed(reason) => format!("closed: {reason}"),
                    };
                    md.push_str(&format!(
                        "> Clarification — {} ({outcome})\n\n",
                        card.request.question
                    ));
                }
                MessageItem::PlanArtifact(card) => {
                    md.push_str(&format!("## Plan: {}\n\n", card.plan.title));
                    md.push_str(&format!("Path: `{}`\n\n", card.plan.path));
                    if let Some(markdown) = &card.plan.markdown {
                        md.push_str(markdown.trim());
                        md.push_str("\n\n");
                    }
                }
            }
        }
        let exports_dir = self.workspace.join(".hex").join("exports");
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let session = self
            .shell
            .active_session_id
            .clone()
            .unwrap_or_else(|| "session".to_string());
        let path = exports_dir.join(format!("{session}-{stamp}.md"));
        match std::fs::create_dir_all(&exports_dir).and_then(|_| std::fs::write(&path, md)) {
            Ok(()) => {
                self.shell
                    .feed
                    .add_system_notice(format!("Transcript exported to {}", path.display()));
            }
            Err(e) => {
                self.shell
                    .feed
                    .add_system_notice(format!("Export failed: {e}"));
            }
        }
        cx.notify();
    }

    /// B32: open the picker immediately from the cached catalog (instant),
    /// while refreshing in the background when connected.
    fn request_model_picker(&mut self, cx: &mut Context<Self>) {
        self.request_model_picker_with_stage(false, ModelPickerStage::Models, cx);
    }

    fn request_model_picker_effort(&mut self, cx: &mut Context<Self>) {
        if matches!(self.shell.active_modal, ActiveModal::ModelPicker(_)) {
            self.shell.dismiss_modal();
            cx.notify();
            return;
        }
        self.request_model_picker_with_stage(false, ModelPickerStage::Effort, cx);
    }

    fn request_model_picker_with_refresh(&mut self, force_refresh: bool, cx: &mut Context<Self>) {
        let stage = match &self.shell.active_modal {
            ActiveModal::ModelPicker(picker) => picker.stage,
            _ => ModelPickerStage::Models,
        };
        self.request_model_picker_with_stage(force_refresh, stage, cx);
    }

    fn request_model_picker_with_stage(
        &mut self,
        force_refresh: bool,
        stage: ModelPickerStage,
        cx: &mut Context<Self>,
    ) {
        // Non-HEX backends publish their own catalogs; HEX keeps its picker.
        let adapter = self.harness.active_adapter();
        if adapter.kind() != hex_harness::HarnessKind::Hex {
            self.request_adapter_model_picker(adapter, cx);
            return;
        }
        self.adapter_model_picker = None;
        let search_query = match &self.shell.active_modal {
            ActiveModal::ModelPicker(picker) => picker.search_query.clone(),
            _ => String::new(),
        };
        let session_id = self.shell.active_session_id.clone();
        let sid = session_id.clone().unwrap_or_else(|| "default".to_string());
        self.model_picker_generation = self.model_picker_generation.wrapping_add(1);
        let request_id = self.model_picker_generation;
        let favorites: HashSet<String> =
            self.preferences.favorite_models.iter().cloned().collect();
        let selected_model = self.model_id.clone().unwrap_or_default();
        let selected_provider = self.current_provider.clone();

        let mut picker = if !force_refresh && !self.model_catalog.is_empty() {
            let mut cached = ModelPickerModal::new(
                selected_model,
                selected_provider,
                self.model_catalog.clone(),
            )
            .with_preferences(
                favorites,
                self.reasoning_effort.clone(),
                self.custom_base_url.clone(),
            )
            .with_stage(stage);
            cached.request_id = request_id;
            cached.session_id = session_id.clone();
            cached.is_refreshing = self.bridge.is_connected();
            cached
        } else {
            ModelPickerModal::loading(
                selected_model,
                selected_provider,
                request_id,
                session_id.clone(),
            )
            .with_preferences(
                favorites,
                self.reasoning_effort.clone(),
                self.custom_base_url.clone(),
            )
            .with_stage(stage)
        };
        if !search_query.is_empty() {
            picker.set_search(search_query);
        }
        let opened_from_cache = picker.is_ready();
        self.shell.show_model_picker(picker);

        if !self.bridge.is_connected() {
            if !opened_from_cache {
                if let Some(picker) = self.model_picker_mut(request_id) {
                    picker.set_error(
                        "Not connected to the HEX runtime — cannot load the model catalog.",
                    );
                }
            } else if let Some(picker) = self.model_picker_mut(request_id) {
                picker.is_refreshing = false;
            }
            cx.notify();
            return;
        }

        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.list_models(&sid).await })
                .await;
            this.update(cx, |view, cx| {
                if view.model_picker_generation != request_id
                    || view.shell.active_session_id != session_id
                {
                    return;
                }
                match res {
                    Ok(Ok(catalog)) => {
                        let entries: Vec<ModelEntry> = catalog
                            .models
                            .iter()
                            .map(ModelEntry::from_catalog)
                            .collect();
                        let active_model = catalog.active_model.clone();
                        let active_provider = catalog.provider.clone();
                        let warning = catalog.error.clone();
                        let preserve_home_draft = session_id.is_none() && view.draft_model_manual;
                        let catalog_changed = view.model_catalog != entries;
                        if preserve_home_draft {
                            view.model_catalog = entries.clone();
                        } else {
                            view.apply_model_catalog(catalog, session_id.is_none());
                        }
                        let (selected_model, selected_provider) = if preserve_home_draft {
                            (
                                view.model_id.clone().unwrap_or_default(),
                                view.current_provider.clone(),
                            )
                        } else {
                            let selected_model = view
                                .model_id
                                .clone()
                                .filter(|model| !model.is_empty())
                                .unwrap_or(active_model);
                            let selected_provider = if view.current_provider.trim().is_empty() {
                                active_provider
                            } else {
                                view.current_provider.clone()
                            };
                            (selected_model, selected_provider)
                        };
                        if let Some(picker) = view.model_picker_mut(request_id) {
                            picker.is_refreshing = false;
                            if !picker.is_ready() || catalog_changed || picker.warning != warning {
                                picker.set_catalog(
                                    entries,
                                    selected_model,
                                    selected_provider,
                                    warning,
                                );
                            }
                        }
                    }
                    Ok(Err(err)) => {
                        if let Some(picker) = view.model_picker_mut(request_id) {
                            picker.is_refreshing = false;
                            if !picker.is_ready() {
                                picker.set_error(format!(
                                    "Could not load the model catalog: {err}"
                                ));
                            }
                        }
                    }
                    Err(err) => {
                        if let Some(picker) = view.model_picker_mut(request_id) {
                            picker.is_refreshing = false;
                            if !picker.is_ready() {
                                picker.set_error(format!("Model catalog task aborted: {err}"));
                            }
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn toggle_favorite_model(&mut self, model_id: &str, cx: &mut Context<Self>) {
        if let Some(pos) = self
            .preferences
            .favorite_models
            .iter()
            .position(|id| id == model_id)
        {
            self.preferences.favorite_models.remove(pos);
        } else {
            self.preferences.favorite_models.push(model_id.to_string());
        }
        let _ = self.save_desktop_preferences();
        if let ActiveModal::ModelPicker(picker) = &mut self.shell.active_modal {
            picker.toggle_favorite(model_id);
        }
        cx.notify();
    }

    fn set_reasoning_effort_local(&mut self, effort: &str) -> String {
        let normalized = match effort.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => "none".to_string(),
            "ultra" => "max".to_string(),
            other => other.to_string(),
        };
        self.reasoning_effort = normalized.clone();
        self.shell
            .composer
            .model_pill
            .set_reasoning_effort(normalized.clone());
        if let ActiveModal::ModelPicker(picker) = &mut self.shell.active_modal {
            picker.reasoning_effort = normalized.clone();
            picker.hovered_effort = None;
        }
        normalized
    }

    fn persist_reasoning_effort(&mut self, normalized: String, cx: &mut Context<Self>) {
        if self.bridge.is_connected() {
            let bridge = self.bridge.clone();
            let rt = self.rt.clone();
            let updates = serde_json::json!({
                "model": {
                    "reasoningEffort": normalized
                }
            });
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move { bridge.set_config(updates, None).await })
                    .await;
                if let Ok(Err(err)) = res {
                    let _ = this.update(cx, |view, cx| {
                        view.show_toast(format!("Reasoning effort update failed: {err}"), cx);
                    });
                }
            })
            .detach();
        }
    }

    fn apply_reasoning_effort_choice(
        &mut self,
        _model_id: String,
        _provider: String,
        effort: String,
        cx: &mut Context<Self>,
    ) {
        let normalized = self.set_reasoning_effort_local(&effort);
        self.persist_reasoning_effort(normalized, cx);
        cx.notify();
    }

    fn effort_t_at_x(&self, x: f32) -> Option<f32> {
        let bounds = self.effort_track_bounds.get()?;
        let width = f32::from(bounds.size.width);
        if width <= 1.0 {
            return None;
        }
        let n = REASONING_EFFORT_OPTIONS.len() as f32;
        let first_center = f32::from(bounds.left()) + width * (0.5 / n);
        let last_center = f32::from(bounds.right()) - width * (0.5 / n);
        let span = (last_center - first_center).max(1.0);
        Some(((x - first_center) / span).clamp(0.0, 1.0))
    }

    fn effort_index_from_t(t: f32) -> usize {
        let max_idx = (REASONING_EFFORT_OPTIONS.len() - 1) as f32;
        ((t.clamp(0.0, 1.0) * max_idx).round() as usize).min(REASONING_EFFORT_OPTIONS.len() - 1)
    }

    fn finish_effort_drag(&mut self, drop_x: Option<f32>, cx: &mut Context<Self>) {
        if !self.effort_drag_active {
            return;
        }
        self.effort_drag_active = false;
        let drop_t = drop_x
            .and_then(|x| self.effort_t_at_x(x))
            .or(self.effort_drag_t);
        self.effort_drag_t = None;
        if let Some(t) = drop_t {
            let idx = Self::effort_index_from_t(t);
            let next = REASONING_EFFORT_OPTIONS[idx].0;
            let normalized = self.set_reasoning_effort_local(next);
            self.persist_reasoning_effort(normalized, cx);
        }
        cx.notify();
    }

    fn model_picker_mut(&mut self, request_id: u64) -> Option<&mut ModelPickerModal> {
        if let ActiveModal::ModelPicker(picker) = &mut self.shell.active_modal {
            if picker.request_id == request_id {
                return Some(picker);
            }
        }
        self.shell
            .modal_queue
            .iter_mut()
            .find_map(|modal| match modal {
                ActiveModal::ModelPicker(picker) if picker.request_id == request_id => Some(picker),
                _ => None,
            })
    }

    // ------------------------------------------------------------------
    // Cloud account (cloud/* ACP surface)
    // ------------------------------------------------------------------

    /// Open the account modal over cached status, then refresh live status
    /// and, when signed in, the device roster.
    fn open_account_modal(&mut self, cx: &mut Context<Self>) {
        self.shell.active_modal =
            ActiveModal::Account(AccountModal::new(self.cloud_status.clone()));
        cx.notify();
        self.refresh_account_modal_data(cx);
    }

    /// Refresh the open account modal: live status plus devices when signed in.
    fn refresh_account_modal_data(&mut self, cx: &mut Context<Self>) {
        if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
            modal.busy = true;
            modal.error = None;
        } else {
            return;
        }
        let rt = self.rt.clone();
        let bridge_status = self.bridge.clone();
        let bridge_devices = self.bridge.clone();
        cx.spawn(async move |this, cx| {
            let status_res = rt
                .spawn(async move { bridge_status.cloud_auth_status().await })
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                    match status_res {
                        Ok(Ok(status)) => {
                            modal.status = Some(status.clone());
                            view.cloud_status = Some(status);
                            view.sync_tasks_signed_in(cx);
                        }
                        Ok(Err(err)) => modal.error = Some(format!("{err}")),
                        Err(err) => {
                            modal.error = Some(format!("Account status task aborted: {err}"))
                        }
                    }
                } else {
                    return;
                }
                cx.notify();
            })
            .ok();

            // Devices are only fetched when the fresh status says signed in.
            let signed_in = this
                .read_with(cx, |view, _| {
                    view.cloud_status
                        .as_ref()
                        .map(|s| s.logged_in)
                        .unwrap_or(false)
                })
                .ok()
                .unwrap_or(false);
            if !signed_in {
                this.update(cx, |view, cx| {
                    if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                        modal.busy = false;
                    }
                    cx.notify();
                })
                .ok();
                return;
            }
            let res = rt
                .spawn(async move { bridge_devices.cloud_devices_list(false).await })
                .await;
            this.update(cx, |view, cx| {
                if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(devices)) => modal.set_devices(devices),
                        Ok(Err(err)) => modal.error = Some(format!("{err}")),
                        Err(err) => modal.error = Some(format!("Device list task aborted: {err}")),
                    }
                    modal.busy = false;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Dispatch a modal-requested account action to the ACP backend.
    fn execute_account_action(&mut self, action: AccountAction, cx: &mut Context<Self>) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        match action {
            AccountAction::SubmitLogin { email, password } => {
                if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
                    modal.busy = true;
                    modal.error = None;
                }
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_auth_login(&email, &password).await })
                        .await;
                    this.update(cx, |view, cx| {
                        let mut refresh_modal = false;
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            match res {
                                Ok(Ok(status)) => {
                                    view.cloud_status = Some(status);
                                    modal.mode = crate::ui::modals::account::AccountMode::Devices;
                                    modal.busy = false;
                                    modal.error = None;
                                    modal.notice = Some("Signed in.".to_string());
                                    refresh_modal = true;
                                }
                                Ok(Err(err)) => {
                                    modal.busy = false;
                                    modal.error = Some(format!("{err}"));
                                }
                                Err(err) => {
                                    modal.busy = false;
                                    modal.error = Some(format!("Sign-in task aborted: {err}"));
                                }
                            }
                        }
                        view.sync_tasks_signed_in(cx);
                        view.refresh_cloud_status(cx);
                        if refresh_modal {
                            view.refresh_account_modal_data(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            AccountAction::SubmitRegister { email, password } => {
                if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
                    modal.busy = true;
                    modal.error = None;
                }
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_auth_register(&email, &password).await })
                        .await;
                    this.update(cx, |view, cx| {
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            match res {
                                Ok(Ok(_)) => {
                                    modal.mode = crate::ui::modals::account::AccountMode::Login;
                                    modal.notice =
                                        Some("Account created — sign in to continue.".to_string());
                                }
                                Ok(Err(err)) => modal.error = Some(format!("{err}")),
                                Err(err) => {
                                    modal.error = Some(format!("Registration task aborted: {err}"))
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            AccountAction::Logout => {
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_auth_logout().await })
                        .await;
                    this.update(cx, |view, cx| {
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            match res {
                                Ok(Ok(status)) => {
                                    view.cloud_status = Some(status);
                                    modal.mode = crate::ui::modals::account::AccountMode::Login;
                                    modal.set_devices(Vec::new());
                                    modal.notice = Some("Signed out.".to_string());
                                }
                                Ok(Err(err)) => modal.error = Some(format!("{err}")),
                                Err(err) => {
                                    modal.error = Some(format!("Sign-out task aborted: {err}"))
                                }
                            }
                        }
                        view.refresh_cloud_status(cx);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
            AccountAction::RevokeDevice(device_record_id) => {
                if let ActiveModal::Account(modal) = &mut self.shell.active_modal {
                    modal.busy = true;
                    modal.error = None;
                }
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move { bridge.cloud_devices_revoke(&device_record_id).await })
                        .await;
                    this.update(cx, |view, cx| {
                        let mut refresh_modal = false;
                        if let ActiveModal::Account(modal) = &mut view.shell.active_modal {
                            modal.busy = false;
                            match res {
                                Ok(Ok(result)) => {
                                    modal.notice =
                                        Some(format!("Revoked {}.", result.device_record_id));
                                    refresh_modal = true;
                                }
                                Ok(Err(err)) => modal.error = Some(format!("{err}")),
                                Err(err) => {
                                    modal.error = Some(format!("Revoke task aborted: {err}"))
                                }
                            }
                        }
                        view.refresh_cloud_status(cx);
                        if refresh_modal {
                            view.refresh_account_modal_data(cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    /// Open the model picker for a non-HEX backend, showing that adapter's own
    /// catalog. Selecting a model stores it as the backend's default, since
    /// these agents bind a model when a session (or turn) starts.
    fn request_adapter_model_picker(
        &mut self,
        adapter: std::sync::Arc<dyn hex_harness::HarnessAdapter>,
        cx: &mut Context<Self>,
    ) {
        let instance_id = adapter.instance().id.as_str().to_string();
        let instance_name = adapter.instance().name.clone();
        let selected = self
            .preferences
            .harness_defaults
            .get(&instance_id)
            .and_then(|defaults| defaults.model.clone())
            .unwrap_or_default();
        self.model_picker_generation = self.model_picker_generation.wrapping_add(1);
        let request_id = self.model_picker_generation;
        let session_id = self.shell.active_session_id.clone();
        let mut picker = ModelPickerModal::loading(
            selected,
            instance_name.clone(),
            request_id,
            session_id,
        );
        picker.is_refreshing = true;
        self.adapter_model_picker = Some(AdapterModelPicker {
            request_id,
            instance_id: instance_id.clone(),
        });
        self.shell.show_model_picker(picker);

        let rt = self.rt.clone();
        let workspace = self.workspace.clone();
        let model_name = instance_name.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    if !adapter.is_connected() {
                        adapter.connect(&workspace).await?;
                    }
                    adapter.list_models(None).await
                })
                .await;
            this.update(cx, |view, cx| {
                if view
                    .adapter_model_picker
                    .as_ref()
                    .map(|target| target.request_id)
                    != Some(request_id)
                {
                    return;
                }
                let Some(picker) = view.model_picker_mut(request_id) else {
                    cx.notify();
                    return;
                };
                match res {
                    Ok(Ok(models)) if models.is_empty() => {
                        picker.set_error(format!("{model_name} reported no models."));
                    }
                    Ok(Ok(models)) => {
                        let entries = models
                            .into_iter()
                            .map(|model| {
                                let provider = model
                                    .provider
                                    .clone()
                                    .unwrap_or_else(|| model_name.clone());
                                ModelEntry::new(model.id, model.name, provider, false)
                            })
                            .collect::<Vec<_>>();
                        let selected = picker.selected_model_id.clone();
                        picker.set_catalog(entries, selected, model_name.clone(), None);
                    }
                    Ok(Err(err)) => picker
                        .set_error(format!("{model_name} has no model catalog: {}", err.detail())),
                    Err(err) => picker.set_error(format!("Model catalog task aborted: {err}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Persist a model chosen from a backend's catalog as its default.
    fn apply_adapter_model_choice(
        &mut self,
        instance_id: &str,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .harness
            .adapter_for_instance(&hex_harness::HarnessInstanceId::new(instance_id))
            .map(|adapter| adapter.instance().name.clone())
            .unwrap_or_else(|| instance_id.to_string());
        self.preferences
            .harness_defaults
            .entry(instance_id.to_string())
            .or_default()
            .model = Some(model_id.clone());
        if self.harness.active_id().as_str() == instance_id {
            self.update_model_identity(model_id.clone(), name.clone());
        }
        if let Err(err) = self.save_desktop_preferences() {
            self.shell
                .feed
                .add_system_notice(format!("Could not save the model default: {err}"));
        }
        self.populate_agent_settings_rows();
        self.shell.feed.add_system_notice(format!(
            "{name}: `{model_id}` saved for new sessions."
        ));
        cx.notify();
    }

    /// Session switches apply only after backend confirmation; Home picks are draft state.
    fn apply_model_choice(
        &mut self,
        model_id: String,
        selected_provider: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self
            .adapter_model_picker
            .clone()
            .filter(|target| target.request_id == self.model_picker_generation)
        {
            self.apply_adapter_model_choice(&target.instance_id, model_id, cx);
            return;
        }
        let Some(sid) = self.shell.active_session_id.clone() else {
            self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
            self.draft_model_manual = true;
            let provider = self.provider_for_model(&model_id, selected_provider);
            self.update_model_identity(model_id, provider);
            self.home_connection_error = None;
            cx.notify();
            return;
        };
        if !self.bridge.is_connected() {
            self.shell
                .feed
                .add_system_notice("Not connected to the HEX runtime — cannot switch model.");
            cx.notify();
            return;
        }
        let generation = self.model_picker_generation;
        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let spawn_sid = sid.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.set_session_model(&spawn_sid, &model_id).await })
                .await;
            this.update(cx, |view, cx| {
                if view.model_picker_generation != generation
                    || view.shell.active_session_id.as_deref() != Some(sid.as_str())
                {
                    return;
                }
                match res {
                    Ok(Ok(resp)) if resp.is_error != Some(true) => {
                        if let Some(confirmed) = resp.model {
                            let provider = view.provider_for_model(
                                &confirmed,
                                resp.provider.clone().unwrap_or(selected_provider),
                            );
                            view.update_model_identity(confirmed, provider);
                        } else {
                            view.shell.feed.add_system_notice(format!(
                                "Model switch was not confirmed: {}",
                                resp.output
                            ));
                        }
                    }
                    Ok(Ok(resp)) => view
                        .shell
                        .feed
                        .add_system_notice(format!("Model switch failed: {}", resp.output)),
                    Ok(Err(err)) => view
                        .shell
                        .feed
                        .add_system_notice(format!("Model switch failed: {err}")),
                    Err(err) => view
                        .shell
                        .feed
                        .add_system_notice(format!("Model switch task aborted: {err}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn handle_modal_edit_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        self.abort_modal_ime();
        if matches!(
            &self.shell.active_modal,
            ActiveModal::ModelPicker(picker)
                if picker.search_query.is_empty() && matches!(key, "home" | "end")
        ) {
            return false;
        }
        if !self.modal_accepts_text_edit()
            || !matches!(
                key,
                "backspace"
                    | "delete"
                    | "left"
                    | "arrowleft"
                    | "right"
                    | "arrowright"
                    | "shift-left"
                    | "shift-arrowleft"
                    | "shift-right"
                    | "shift-arrowright"
                    | "home"
                    | "end"
                    | "shift-home"
                    | "shift-end"
            )
        {
            return false;
        }
        if matches!(key, "backspace" | "delete") {
            let credential_edit = matches!(
                &self.shell.active_modal,
                ActiveModal::Extensions(modal) if modal.editing_credential() || modal.editing_mcp_server()
            );
            if !credential_edit {
                self.record_modal_edit(TextEditKind::Delete);
            }
        }
        let selecting = key.starts_with("shift-");
        let plain_key = key.trim_start_matches("shift-");
        match &mut self.shell.active_modal {
            ActiveModal::Account(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Palette(palette) => match plain_key {
                "backspace" => palette.backspace(),
                "delete" => palette.delete(),
                "left" | "arrowleft" => palette.move_cursor(-1, selecting),
                "right" | "arrowright" => palette.move_cursor(1, selecting),
                "home" | "end" => palette.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::BranchPicker(picker) => match plain_key {
                "backspace" => picker.backspace(),
                "delete" => picker.delete(),
                "left" | "arrowleft" => picker.move_cursor(-1, selecting),
                "right" | "arrowright" => picker.move_cursor(1, selecting),
                "home" | "end" => picker.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::ModelPicker(picker) => match plain_key {
                "backspace" => picker.backspace_search(),
                "delete" => picker.delete_search(),
                "left" | "arrowleft" => picker.move_search_cursor(-1, selecting),
                "right" | "arrowright" => picker.move_search_cursor(1, selecting),
                "home" | "end" => {
                    picker.move_search_cursor_to_edge(plain_key == "end", selecting)
                }
                _ => {}
            },
            ActiveModal::SessionSearch(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::SessionAction(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Changes(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Extensions(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::QuickAsk(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => modal.move_cursor(-1, selecting),
                "right" | "arrowright" => modal.move_cursor(1, selecting),
                "home" | "end" => modal.move_cursor_to_edge(plain_key == "end", selecting),
                _ => {}
            },
            ActiveModal::Settings(modal) => match plain_key {
                "backspace" => modal.backspace(),
                "delete" => modal.delete(),
                "left" | "arrowleft" => {
                    modal.handle_key(if selecting { "shift-left" } else { "left" });
                }
                "right" | "arrowright" => {
                    modal.handle_key(if selecting { "shift-right" } else { "right" });
                }
                "home" | "end" => {
                    modal.handle_key(if selecting {
                        if plain_key == "end" {
                            "shift-end"
                        } else {
                            "shift-home"
                        }
                    } else {
                        plain_key
                    });
                }
                _ => {}
            },
            _ => {}
        }
        cx.notify();
        true
    }

    fn capture_keybind_keystroke(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let capturing = matches!(
            &self.shell.active_modal,
            ActiveModal::Settings(modal) if modal.capturing_keybind().is_some()
        );
        if !capturing {
            return false;
        }
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.capture_keystroke(&keystroke.unparse());
        }
        cx.notify();
        true
    }

    /// Route a key to the open modal. Returns true when the modal consumed it.
    fn handle_modal_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if !self.shell.active_modal.is_open() {
            return false;
        }
        self.abort_modal_ime();
        if matches!(key, "cmd-c" | "cmd-x" | "cmd-v" | "cmd-a") {
            match key {
                "cmd-c" => {
                    if let Some(text) = self.modal_selected_text().filter(|text| !text.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                "cmd-x" => {
                    if let Some(text) = self.modal_selected_text().filter(|text| !text.is_empty()) {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        self.handle_modal_edit_key("backspace", cx);
                    }
                }
                "cmd-v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.modal_insert_text(&text, cx);
                    }
                }
                "cmd-a" => self.modal_select_all(cx),
                _ => unreachable!(),
            }
            return true;
        }
        if matches!(key, "cmd-z" | "cmd-shift-z") {
            let busy = match &self.shell.active_modal {
                ActiveModal::Account(modal) => modal.busy,
                ActiveModal::SessionAction(modal) => modal.busy,
                ActiveModal::Extensions(modal) => {
                    modal.busy || modal.editing_credential() || modal.editing_mcp_server()
                }
                ActiveModal::Settings(modal) => modal.busy,
                _ => false,
            };
            if busy {
                return true;
            }
            let restored = if key == "cmd-z" {
                self.undo_modal()
            } else {
                self.redo_modal()
            };
            if restored {
                cx.notify();
            }
            return true;
        }
        if self.handle_modal_edit_key(key, cx) {
            return true;
        }
        if matches!(
            key,
            "up" | "arrowup"
                | "down"
                | "arrowdown"
                | "left"
                | "arrowleft"
                | "right"
                | "arrowright"
                | "home"
                | "end"
                | "enter"
                | "tab"
                | "shift-tab"
        ) {
            self.modal_undo_break = true;
        }

        if key == "enter"
            && matches!(
                &self.shell.active_modal,
                ActiveModal::ModelPicker(picker) if picker.error().is_some()
            )
        {
            self.request_model_picker(cx);
            return true;
        }

        // Live filtering needs `&mut self` (SessionListView::filter_sessions),
        // so resolve the results before the match takes a borrow on the modal.
        let search_results = match &self.shell.active_modal {
            ActiveModal::SessionSearch(modal) => {
                let state = modal.clone();
                Some(self.search_results(&state))
            }
            _ => None,
        };
        match &mut self.shell.active_modal {
            ActiveModal::Approval(modal) => {
                if modal.is_submitting {
                    return true;
                }
                let result = modal.handle_key(key);
                if let Some(result) = result {
                    modal.is_submitting = true;
                    self.send_approval_result(result, cx);
                    true
                } else if matches!(key, "y" | "a" | "n" | "l" | "1" | "2" | "3") {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::BranchPicker(picker) => {
                if key == "escape" {
                    if picker.create_mode {
                        picker.exit_create_mode();
                    } else {
                        self.shell.dismiss_modal();
                    }
                    cx.notify();
                    return true;
                }
                if let Some(action) = picker.handle_key(key) {
                    self.execute_branch_action(action, cx);
                    return true;
                }
                match key {
                    "up" | "down" | "arrowup" | "arrowdown" | "enter" => {
                        cx.notify();
                        true
                    }
                    "backspace" => {
                        let mut query = picker.query.clone();
                        query.pop();
                        picker.set_query(query);
                        cx.notify();
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::Changes(modal) => {
                let busy = modal.busy;
                let outcome = modal.handle_key(key);
                match outcome {
                    ChangesKey::Dismiss => {
                        if !busy {
                            self.shell.dismiss_modal();
                        }
                        cx.notify();
                        true
                    }
                    ChangesKey::Commit => {
                        self.commit_changes(cx);
                        true
                    }
                    ChangesKey::SelectionChanged => {
                        self.load_selected_change_diff(cx);
                        cx.notify();
                        true
                    }
                    ChangesKey::Ignored => false,
                }
            }
            ActiveModal::Checkpoints(modal) => {
                let busy = modal.busy;
                let outcome = modal.handle_key(key);
                match outcome {
                    CheckpointsKey::Dismiss => {
                        if !busy {
                            self.shell.dismiss_modal();
                        }
                        cx.notify();
                        true
                    }
                    CheckpointsKey::Capture => {
                        self.capture_checkpoint_now(cx);
                        true
                    }
                    CheckpointsKey::Activate => {
                        let commit = match &mut self.shell.active_modal {
                            ActiveModal::Checkpoints(modal) => modal.activate_restore(),
                            _ => None,
                        };
                        match commit {
                            Some(commit) => self.restore_checkpoint(commit, cx),
                            None => cx.notify(),
                        }
                        true
                    }
                    CheckpointsKey::SelectionChanged => {
                        cx.notify();
                        true
                    }
                    CheckpointsKey::Ignored => false,
                }
            }
            ActiveModal::Palette(palette) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if let Some(action) = palette.handle_key(key) {
                    self.shell.dismiss_modal();
                    self.execute_palette_action(action, cx);
                    return true;
                }
                match key {
                    // handle_key already moved the highlight; consume the key so
                    // it never reaches the editor underneath the modal.
                    "up" | "down" | "enter" => {
                        cx.notify();
                        true
                    }
                    "backspace" => {
                        let mut query = palette.query.clone();
                        query.pop();
                        palette.set_query(query);
                        cx.notify();
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::ModelPicker(picker) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if picker.stage == ModelPickerStage::Effort && picker.is_ready() {
                    if let Some(next_effort) = picker.step_effort(key) {
                        self.set_reasoning_effort_local(&next_effort);
                        self.persist_reasoning_effort(next_effort, cx);
                        cx.notify();
                        return true;
                    }
                    if matches!(key, "enter" | "up" | "arrowup" | " " | "space") {
                        picker.set_stage(ModelPickerStage::Models);
                        cx.notify();
                        return true;
                    }
                    return false;
                }
                if key == "backspace" {
                    let mut query = picker.search_query.clone();
                    query.pop();
                    picker.set_search(query);
                    cx.notify();
                    return true;
                }
                if let Some(model_id) = picker.handle_key(key) {
                    let provider = picker.selected_provider.clone();
                    self.shell.dismiss_modal();
                    self.apply_model_choice(model_id, provider, cx);
                    return true;
                }
                if matches!(
                    key,
                    "enter"
                        | "up"
                        | "arrowup"
                        | "down"
                        | "arrowdown"
                        | "left"
                        | "arrowleft"
                        | "right"
                        | "arrowright"
                        | "home"
                        | "end"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::Account(modal) => {
                if key == "escape" && !modal.busy && modal.cancel_confirmation() {
                    cx.notify();
                    return true;
                }
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if modal.busy {
                    return true;
                }
                if key == "backspace" {
                    modal.backspace();
                    cx.notify();
                    return true;
                }
                if let Some(action) = modal.handle_key(key) {
                    self.execute_account_action(action, cx);
                    return true;
                }
                // Consume navigation keys so they never reach the composer.
                if matches!(
                    key,
                    "tab" | "shift-tab" | "up" | "arrowup" | "down" | "arrowdown" | "enter"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::SessionAction(modal) => {
                if key == "escape"
                    && !modal.busy
                    && matches!(modal.mode, SessionActionMode::DeleteConfirm)
                {
                    modal.mode = SessionActionMode::Menu { selected: 4 };
                    cx.notify();
                    return true;
                }
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                if modal.busy {
                    return true;
                }
                if key == "backspace" {
                    modal.backspace();
                    cx.notify();
                    return true;
                }
                if let Some(outcome) = modal.handle_key(key) {
                    self.execute_session_action(outcome, cx);
                    return true;
                }
                if matches!(key, "up" | "arrowup" | "down" | "arrowdown" | "enter") {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::SessionSearch(modal) => {
                if key == "escape" {
                    self.shell.dismiss_modal();
                    cx.notify();
                    return true;
                }
                let results = search_results
                    .as_ref()
                    .expect("search results precomputed for SessionSearch");
                let count = results.len();
                match key {
                    "up" | "arrowup" => {
                        modal.move_selection(-1, count);
                        cx.notify();
                        true
                    }
                    "down" | "arrowdown" => {
                        modal.move_selection(1, count);
                        cx.notify();
                        true
                    }
                    "enter" => {
                        if let Some(session) =
                            results.get(modal.selected.min(count.saturating_sub(1)))
                        {
                            let id = session.id.clone();
                            self.shell.dismiss_modal();
                            self.switch_session(id, cx);
                        }
                        true
                    }
                    _ => false,
                }
            }
            ActiveModal::QuickAsk(modal) => {
                match modal.handle_key(key) {
                    QuickAskKey::Dismiss => {
                        self.dismiss_quick_ask(cx);
                        true
                    }
                    QuickAskKey::Ask => {
                        self.ask_quick_ask(cx);
                        true
                    }
                    QuickAskKey::OpenInChat => {
                        self.open_quick_ask_in_chat(cx);
                        true
                    }
                    QuickAskKey::Ignored => {
                        // Keep navigation out of the composer underneath.
                        if matches!(
                            key,
                            "up" | "arrowup" | "down" | "arrowdown" | "enter" | "backspace"
                        ) {
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    }
                }
            }
            ActiveModal::Processes(modal) => {
                let busy = modal.busy;
                match modal.handle_key(key) {
                    ProcessesKey::Dismiss => {
                        // A stop request keeps running in the background; the
                        // modal can close while it is in flight.
                        self.dismiss_processes_modal(cx);
                        true
                    }
                    ProcessesKey::Refresh => {
                        if !busy {
                            self.reload_processes(cx);
                            cx.notify();
                        }
                        true
                    }
                    ProcessesKey::Activate => {
                        let id = match &mut self.shell.active_modal {
                            ActiveModal::Processes(modal) => modal.activate_kill(),
                            _ => None,
                        };
                        match id {
                            Some(id) => self.kill_background_process(id, cx),
                            None => cx.notify(),
                        }
                        true
                    }
                    ProcessesKey::SelectionChanged => {
                        let selected = match &self.shell.active_modal {
                            ActiveModal::Processes(modal) => {
                                modal.selected_process().map(|entry| entry.id.clone())
                            }
                            _ => None,
                        };
                        if let Some(id) = selected {
                            self.load_process_output(id, cx);
                        } else {
                            cx.notify();
                        }
                        true
                    }
                    ProcessesKey::Ignored => false,
                }
            }
            ActiveModal::About => {
                if matches!(key, "escape" | "enter") {
                    self.shell.dismiss_modal();
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::AgentPicker(modal) => match key {
                "escape" => {
                    self.shell.dismiss_modal();
                    cx.notify();
                    true
                }
                "up" | "arrowup" => {
                    modal.move_selection(-1);
                    cx.notify();
                    true
                }
                "down" | "arrowdown" => {
                    modal.move_selection(1);
                    cx.notify();
                    true
                }
                "enter" => {
                    if let Some(id) = modal.selected_id().map(str::to_string) {
                        self.execute_agent_picker_interaction(
                            AgentPickerInteraction::Select(id),
                            cx,
                        );
                    }
                    true
                }
                _ => false,
            },
            ActiveModal::Settings(modal) => {
                if modal.busy {
                    return true;
                }
                if modal.capturing_keybind().is_some() {
                    modal.capture_keystroke(key);
                    cx.notify();
                    return true;
                }
                if key == "escape" {
                    if modal.open_dropdown.is_some() {
                        modal.open_dropdown = None;
                    } else if modal.searching {
                        modal.cancel_search();
                    } else if modal.editing {
                        modal.cancel_edit();
                    } else {
                        self.shell.dismiss_modal();
                    }
                    cx.notify();
                    return true;
                }
                match modal.handle_key(key) {
                    Some(SettingsAction::Save) => {
                        self.execute_settings_save(cx);
                        return true;
                    }
                    Some(SettingsAction::Activate(key)) => {
                        self.activate_settings_action(key, cx);
                        return true;
                    }
                    Some(SettingsAction::SaveProviderCredential(provider, credential)) => {
                        self.execute_provider_credential_save(provider, credential, cx);
                        return true;
                    }
                    Some(SettingsAction::SaveProviderEndpoint(provider, base_url)) => {
                        self.execute_provider_endpoint_save(provider, base_url, cx);
                        return true;
                    }
                    Some(SettingsAction::SaveToolPolicy(tool, mode)) => {
                        self.execute_tool_policy_save(tool, mode, cx);
                        return true;
                    }
                    Some(SettingsAction::ToggleSkill(skill, enable)) => {
                        self.execute_skill_toggle(skill, enable, cx);
                        return true;
                    }
                    Some(SettingsAction::DeleteProviderCredential(provider)) => {
                        self.execute_provider_credential_delete(provider, cx);
                        return true;
                    }
                    None => {}
                }
                // Consume navigation keys so they never reach the composer.
                if matches!(
                    key,
                    "up" | "arrowup"
                        | "down"
                        | "arrowdown"
                        | "left"
                        | "arrowleft"
                        | "right"
                        | "arrowright"
                        | "pageup"
                        | "pagedown"
                        | "enter"
                        | "tab"
                        | "shift-tab"
                        | "backspace"
                        | "home"
                        | "end"
                        | "delete"
                        | "/"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::Extensions(_) => {
                let interaction = match &mut self.shell.active_modal {
                    ActiveModal::Extensions(modal) => modal.handle_key(key),
                    _ => unreachable!("extensions modal"),
                };
                if let Some(interaction) = interaction {
                    self.execute_extension_interaction(interaction, cx);
                    return true;
                }
                if matches!(
                    key,
                    "up" | "arrowup"
                        | "down"
                        | "arrowdown"
                        | "left"
                        | "arrowleft"
                        | "right"
                        | "arrowright"
                        | "home"
                        | "end"
                        | "enter"
                        | "tab"
                        | "shift-tab"
                        | "backspace"
                        | "delete"
                        | "/"
                        | "escape"
                ) {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
            ActiveModal::None => false,
        }
    }

    // ------------------------------------------------------------------
    // Action handlers
    // ------------------------------------------------------------------

    fn on_close_window(&mut self, _: &CloseWindow, window: &mut Window, _: &mut Context<Self>) {
        self.fold_queues_into_drafts();
        self.flush_drafts();
        window.remove_window();
    }

    fn on_about(&mut self, _: &About, _: &mut Window, cx: &mut Context<Self>) {
        self.shell.open_about();
        cx.notify();
    }

    fn on_submit(&mut self, _: &shortcuts::SubmitPrompt, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_teams {
            self.run_team_action("start", cx);
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if let Some(task_id) = self.cloud_tasks.confirm_cancel.clone() {
                self.cancel_cloud_task(task_id, cx);
                return;
            }
            self.submit_cloud_task(cx);
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            self.handle_notebook_enter(cx);
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if let Some(interaction) = self.extensions_page.handle_key("enter") {
                self.execute_extension_interaction(interaction, cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.handle_modal_key("enter", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if let Some(index) = self.find.step(1) {
                self.feed_list.scroll_to_reveal_item(index);
            }
            cx.notify();
            return;
        }
        if self.mention_popover_open() && self.accept_mention(window, cx) {
            return;
        }
        self.submit_prompt(cx);
    }

    fn on_cycle_session_mode(
        &mut self,
        _: &CycleSessionMode,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_turn_running()
            || self.shell.active_modal.is_open()
            || self.find.is_open()
            || self.show_teams
            || self.show_notebooks
            || self.show_extensions
            || self.show_tasks
        {
            return;
        }
        if self.session_mode == SessionMode::Chat {
            return;
        }
        self.set_session_mode(self.session_mode.next(), cx);
    }

    fn on_new_chat(&mut self, _: &shortcuts::NewChat, _: &mut Window, cx: &mut Context<Self>) {
        self.request_new_chat(cx);
    }

    fn on_new_tab(&mut self, _: &shortcuts::NewTab, _: &mut Window, cx: &mut Context<Self>) {
        self.open_new_tab(cx);
    }

    fn on_next_tab(&mut self, _: &shortcuts::NextTab, _: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(1, cx);
    }

    fn on_prev_tab(&mut self, _: &shortcuts::PrevTab, _: &mut Window, cx: &mut Context<Self>) {
        self.cycle_tab(-1, cx);
    }

    fn on_close_tab(&mut self, _: &shortcuts::CloseTab, _: &mut Window, cx: &mut Context<Self>) {
        self.close_tab(self.active_tab_index, cx);
    }

    fn on_toggle_palette(
        &mut self,
        _: &shortcuts::ToggleCommandPalette,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.shell.active_modal, ActiveModal::Palette(_)) {
            self.shell.dismiss_modal();
        } else {
            self.shell.open_command_palette();
            self.inject_harness_palette_items();
        }
        cx.notify();
    }

    fn on_toggle_sidebar(
        &mut self,
        _: &shortcuts::ToggleSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_sidebar_and_save(cx);
    }

    fn on_toggle_right_sidebar(
        &mut self,
        _: &shortcuts::ToggleRightSidebar,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_right_sidebar_and_save(cx);
    }

    fn on_open_settings(
        &mut self,
        _: &shortcuts::OpenSettings,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings_modal(cx);
    }

    fn on_find_in_conversation(
        &mut self,
        _: &shortcuts::FindInConversation,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_home
            || self.show_teams
            || self.show_notebooks
            || self.show_extensions
            || self.shell.active_modal.is_open()
        {
            return;
        }
        self.find.open();
        self.refresh_find(cx);
    }

    fn refresh_find(&mut self, cx: &mut Context<Self>) {
        self.find.recompute(&self.shell.feed.messages);
        self.find_feed_revision = self.shell.feed.revision();
        if let Some(index) = self.find.current() {
            self.feed_list.scroll_to_reveal_item(index);
        }
        cx.notify();
    }

    fn handle_find_action(&mut self, action: FindAction, cx: &mut Context<Self>) {
        match action {
            FindAction::Close => self.find.reset(),
            FindAction::Next | FindAction::Previous => {
                let delta = if matches!(action, FindAction::Next) { 1 } else { -1 };
                if let Some(index) = self.find.step(delta) {
                    self.feed_list.scroll_to_reveal_item(index);
                }
            }
        }
        cx.notify();
    }

    /// Routes printable keys into the find query while the bar is open.
    /// Returns false for modifier chords so global shortcuts still dispatch.
    fn handle_find_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control {
            return false;
        }
        match keystroke.key.as_str() {
            "escape" => {
                self.find.reset();
                cx.notify();
                true
            }
            "up" | "arrowup" | "down" | "arrowdown" | "enter" => {
                let forward = keystroke.key == "enter" && !keystroke.modifiers.shift
                    || keystroke.key == "down"
                    || keystroke.key == "arrowdown";
                if let Some(index) = self.find.step(if forward { 1 } else { -1 }) {
                    self.feed_list.scroll_to_reveal_item(index);
                }
                cx.notify();
                true
            }
            "backspace" => {
                if self.find.pop_char() {
                    self.refresh_find(cx);
                }
                true
            }
            "delete" => true,
            _ => {
                let Some(text) = keystroke.key_char.as_deref() else {
                    return false;
                };
                let mut changed = false;
                for ch in text.chars() {
                    if self.find.push_char(ch) {
                        changed = true;
                    }
                }
                if changed {
                    self.refresh_find(cx);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Inserts the feed's current selection into the composer as a quote so the
    /// next prompt carries the referenced passage.
    fn on_quote_selection(
        &mut self,
        _: &shortcuts::QuoteSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open()
            || self.show_teams
            || self.show_notebooks
            || self.show_extensions
            || self.show_tasks
        {
            return;
        }
        // Drop registrations that no longer repaint so a stale block from an
        // old session or layout cannot be swept into the quote.
        if cx.has_global::<crate::ui::TextSelectionGlobal>() {
            cx.global_mut::<crate::ui::TextSelectionGlobal>()
                .prune_stale_blocks(std::time::Duration::from_secs(60));
        }
        let Some(selected) = cx
            .try_global::<crate::ui::TextSelectionGlobal>()
            .and_then(|global| global.selected_text())
            .filter(|text| !text.trim().is_empty())
        else {
            self.shell.feed.add_system_notice(
                "Nothing is selected — highlight text in the conversation, then quote it.",
            );
            cx.notify();
            return;
        };
        let quoted = selected
            .lines()
            .map(|line| {
                if line.trim().is_empty() {
                    ">".to_string()
                } else {
                    format!("> {line}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let insert_at = self.cursor_offset();
        let separator = if insert_at > 0 && !self.content[..insert_at].ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let insertion = format!("{separator}{quoted}\n\n");
        self.content.insert_str(insert_at, &insertion);
        let position = insert_at + insertion.len();
        self.selected_range = position..position;
        self.selection_reversed = false;
        self.composer_undo_break = true;
        self.sync_draft(true, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn on_review_changes(
        &mut self,
        _: &shortcuts::ReviewChanges,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            return;
        }
        self.open_changes_modal(cx);
    }

    fn on_open_checkpoints(
        &mut self,
        _: &shortcuts::OpenCheckpoints,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            return;
        }
        self.open_checkpoints_modal(cx);
    }

    fn on_cancel_or_dismiss(
        &mut self,
        _: &shortcuts::CancelOrDismiss,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.show_teams {
            self.close_teams(cx);
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if !self.cloud_tasks.dismiss_confirm() && !self.cloud_tasks.close_draft() {
                self.close_tasks(cx);
            } else {
                cx.notify();
            }
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            self.handle_notebook_escape(cx);
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            match self.extensions_page.handle_key("escape") {
                Some(ExtensionsInteraction::Close) => self.close_extensions(cx),
                Some(interaction) => self.execute_extension_interaction(interaction, cx),
                None => cx.notify(),
            }
            return;
        }
        if self.handle_modal_key("escape", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.pending_edit_resend.is_some() {
            self.pending_edit_resend = None;
            self.shell
                .feed
                .add_system_notice("Edit-and-resend cancelled.");
            cx.notify();
            return;
        }
        if self.find.is_open() {
            self.find.reset();
            cx.notify();
            return;
        }
        self.cancel_turn(cx);
    }

    fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("cmd-z", cx) || self.shell.active_modal.is_open() {
            return;
        }
        self.undo_composer(cx);
    }

    fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("cmd-shift-z", cx) || self.shell.active_modal.is_open() {
            return;
        }
        self.redo_composer(cx);
    }

    fn on_copy(&mut self, _: &shortcuts::Copy, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("cmd-c", cx) {
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if let Some(draft) = &self.cloud_tasks.draft {
                if !draft.payload_ref.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        draft.payload_ref.clone(),
                    ));
                }
            }
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            let selected = self.notebooks_workspace.selected_text();
            if !selected.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if let Some(selected) = self.extensions_page.selected_text() {
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                }
            }
            return;
        }
        if self.focus_handle.is_focused(window) && !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        } else {
            let selected = if cx.has_global::<crate::ui::TextSelectionGlobal>() {
                let global = cx.global_mut::<crate::ui::TextSelectionGlobal>();
                global.prune_stale_blocks(std::time::Duration::from_secs(60));
                global
                    .selected_text()
                    .filter(|text| !text.trim().is_empty())
            } else {
                None
            };
            if let Some(selected) = selected {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            } else if let Some(text) = self.last_assistant_content() {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        }
    }

    fn on_cut(&mut self, _: &shortcuts::Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("cmd-x", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_tasks {
            return;
        }
        if self.show_notebooks {
            let cut = self.notebooks_workspace.cut_selected_text();
            if !cut.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(cut));
                cx.notify();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if let Some(selected) = self.extensions_page.selected_text() {
                if !selected.is_empty() && self.extensions_page.accepts_text_edit() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                    self.extensions_page.backspace();
                    cx.notify();
                }
            }
            return;
        }
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn on_paste(&mut self, _: &shortcuts::Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("cmd-v", cx) {
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.cloud_tasks.insert_text(&text);
                cx.notify();
            }
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.notebooks_workspace.insert_text(&text);
                cx.notify();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if self.extensions_page.accepts_text_edit() {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.extensions_page.push_char(&text);
                    cx.notify();
                }
            }
            return;
        }
        if self.find.is_open() && !self.shell.active_modal.is_open() {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                for ch in text.chars() {
                    self.find.push_char(ch);
                }
                self.refresh_find(cx);
            }
            return;
        }
        if let Some(item) = cx.read_from_clipboard() {
            if let Some(text) = item.text() {
                self.replace_text_in_range(None, &text, window, cx);
                return;
            }
            let image = item.entries().iter().find_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some((image.bytes.clone(), image.format)),
                ClipboardEntry::String(_) => None,
            });
            if let Some((bytes, format)) = image {
                self.attach_pasted_image(bytes, format, window, cx);
            }
        }
    }

    fn on_select_all(&mut self, _: &shortcuts::SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("cmd-a", cx) {
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            self.notebooks_workspace.select_all_text();
            cx.notify();
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            self.extensions_page.select_all_text();
            cx.notify();
            return;
        }
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx);
    }

    fn on_insert_newline(
        &mut self,
        _: &InsertNewline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_modal_key("shift-enter", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            if self.notebooks_workspace.is_multiline_focus() {
                self.notebooks_workspace.insert_text("\n");
                cx.notify();
            }
            return;
        }
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn on_backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("backspace", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if self.find.pop_char() {
                self.refresh_find(cx);
            }
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.backspace();
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn on_delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("delete", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            // The find query has no cursor; delete-forward is a no-op.
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.delete();
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn on_left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("left", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            // The find query has no cursor; arrows would only move the
            // composer's off-screen caret.
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(-1, false);
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx);
        }
    }

    fn on_right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("right", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(1, false);
            cx.notify();
            return;
        }
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx);
        }
    }

    fn on_select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("shift-left", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(-1, true);
            cx.notify();
            return;
        }
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn on_select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("shift-right", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor(1, true);
            cx.notify();
            return;
        }
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn on_home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("home", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor_edge(false, false);
            cx.notify();
            return;
        }
        let (line, _) = self.line_col(self.cursor_offset());
        self.move_to(self.line_starts()[line], cx);
    }

    fn on_end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("end", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.show_notebooks {
            self.notebooks_workspace.move_cursor_edge(true, false);
            cx.notify();
            return;
        }
        let (line, _) = self.line_col(self.cursor_offset());
        let starts = self.line_starts();
        self.move_to(starts[line] + self.line_len(line), cx);
    }

    fn slash_selection(&self) -> usize {
        let count = matching_slash_commands(&self.content).len();
        if count == 0 {
            0
        } else {
            self.slash_selected % count
        }
    }

    fn move_slash_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = matching_slash_commands(&self.content).len();
        if count == 0 {
            return;
        }
        self.slash_selected =
            (self.slash_selection() as isize + delta).rem_euclid(count as isize) as usize;
        cx.notify();
    }

    fn accept_slash_completion(
        &mut self,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_editor_content(format!("{command} "), cx);
        self.sync_draft(false, cx);
        self.focus_handle.focus(window);
    }

    fn on_up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("up", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if let Some(index) = self.find.step(-1) {
                self.feed_list.scroll_to_reveal_item(index);
            }
            cx.notify();
            return;
        }
        if !matching_slash_commands(&self.content).is_empty() {
            self.move_slash_selection(-1, cx);
            return;
        }
        self.move_vertically(true, cx);
    }

    fn on_down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.handle_modal_key("down", cx) || self.shell.active_modal.is_open() {
            return;
        }
        if self.find.is_open() {
            if let Some(index) = self.find.step(1) {
                self.feed_list.scroll_to_reveal_item(index);
            }
            cx.notify();
            return;
        }
        if !matching_slash_commands(&self.content).is_empty() {
            self.move_slash_selection(1, cx);
            return;
        }
        self.move_vertically(false, cx);
    }

    fn on_select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Line, false, true, cx);
    }

    fn on_select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Line, true, true, cx);
    }

    fn on_word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Word, false, false, cx);
    }

    fn on_word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Word, true, false, cx);
    }

    fn on_select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Word, false, true, cx);
    }

    fn on_select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Word, true, true, cx);
    }

    fn on_document_start(&mut self, _: &DocumentStart, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Document, false, false, cx);
    }

    fn on_document_end(&mut self, _: &DocumentEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.apply_editor_motion(TextUnit::Document, true, false, cx);
    }

    fn on_select_document_start(
        &mut self,
        _: &SelectDocumentStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Document, false, true, cx);
    }

    fn on_select_document_end(
        &mut self,
        _: &SelectDocumentEnd,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_motion(TextUnit::Document, true, true, cx);
    }

    fn on_delete_word_left(
        &mut self,
        _: &DeleteWordLeft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_delete(TextUnit::Word, false, window, cx);
    }

    fn on_delete_word_right(
        &mut self,
        _: &DeleteWordRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_delete(TextUnit::Word, true, window, cx);
    }

    fn on_delete_line_start(
        &mut self,
        _: &DeleteLineStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_editor_delete(TextUnit::Line, false, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_open()
            && !self.show_home
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_extensions
            && !self.show_tasks
            && !self.shell.active_modal.is_open()
        {
            if self.handle_find_key(event, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if self.focus_handle.is_focused(window)
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_extensions
            && !self.show_tasks
            && !self.shell.active_modal.is_open()
            && self.mention_popover_open()
        {
            if self.handle_mention_key(event, window, cx) {
                cx.stop_propagation();
                return;
            }
        }
        if self.show_teams && !self.shell.active_modal.is_open() {
            let key = event.keystroke.key.as_str();
            let text = event.keystroke.key_char.clone();
            if key == "escape" {
                self.close_teams(cx);
            } else if key == "enter" {
                let action = self.team_workspace.enter_action();
                self.run_team_command(action, cx);
            } else if self.team_workspace.handle_key(key, text.as_deref()) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            let key = event.keystroke.key.as_str();
            let text = event.keystroke.key_char.clone();
            if key == "escape" {
                if !self.cloud_tasks.dismiss_confirm() && !self.cloud_tasks.close_draft() {
                    self.close_tasks(cx);
                } else {
                    cx.notify();
                }
            } else if key == "enter" {
                if let Some(task_id) = self.cloud_tasks.confirm_cancel.clone() {
                    self.cancel_cloud_task(task_id, cx);
                } else {
                    self.submit_cloud_task(cx);
                }
            } else if self.cloud_tasks.handle_key(key, text.as_deref()) {
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            let key = event.keystroke.key.as_str();
            let shift = event.keystroke.modifiers.shift;
            if key == "escape" {
                self.handle_notebook_escape(cx);
                cx.stop_propagation();
                return;
            }
            if !event.keystroke.modifiers.platform
                && !event.keystroke.modifiers.control
                && self.notebooks_workspace.handle_key(
                    key,
                    event.keystroke.key_char.as_deref(),
                    shift,
                )
            {
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            let keystroke = &event.keystroke;
            if keystroke.modifiers.platform || keystroke.modifiers.control {
                return;
            }
            let raw_key = if keystroke.key == "tab" && keystroke.modifiers.shift {
                "shift-tab"
            } else if matches!(keystroke.key.as_str(), "home" | "end") && keystroke.modifiers.shift
            {
                if keystroke.key == "home" {
                    "shift-home"
                } else {
                    "shift-end"
                }
            } else if keystroke.modifiers.shift
                && matches!(
                    keystroke.key.as_str(),
                    "left" | "arrowleft" | "right" | "arrowright"
                )
            {
                match keystroke.key.as_str() {
                    "left" => "shift-left",
                    "arrowleft" => "shift-arrowleft",
                    "right" => "shift-right",
                    _ => "shift-arrowright",
                }
            } else {
                keystroke.key.as_str()
            };
            let selecting = raw_key.starts_with("shift-");
            let plain_key = raw_key.trim_start_matches("shift-");
            if self.extensions_page.accepts_text_edit() {
                let handled = match plain_key {
                    "backspace" => {
                        self.extensions_page.backspace();
                        true
                    }
                    "delete" => {
                        self.extensions_page.delete();
                        true
                    }
                    "left" | "arrowleft" => {
                        self.extensions_page.move_cursor(-1, selecting);
                        true
                    }
                    "right" | "arrowright" => {
                        self.extensions_page.move_cursor(1, selecting);
                        true
                    }
                    "home" | "end" => {
                        self.extensions_page
                            .move_cursor_to_edge(plain_key == "end", selecting);
                        true
                    }
                    _ => false,
                };
                if handled {
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
            }
            if let Some(interaction) = self.extensions_page.handle_key(raw_key) {
                match interaction {
                    ExtensionsInteraction::Close => self.close_extensions(cx),
                    other => self.execute_extension_interaction(other, cx),
                }
                cx.stop_propagation();
                return;
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if !self.shell.active_modal.is_open() {
            return;
        }
        let keystroke = &event.keystroke;
        if keystroke.modifiers.platform || keystroke.modifiers.control {
            return;
        }
        let key = if keystroke.key == "tab" && keystroke.modifiers.shift {
            "shift-tab"
        } else if matches!(keystroke.key.as_str(), "home" | "end") && keystroke.modifiers.shift {
            if keystroke.key == "home" {
                "shift-home"
            } else {
                "shift-end"
            }
        } else {
            keystroke.key.as_str()
        };
        let is_edit_key = matches!(
            key,
            "backspace"
                | "delete"
                | "left"
                | "arrowleft"
                | "right"
                | "arrowright"
                | "home"
                | "end"
                | "up"
                | "arrowup"
                | "down"
                | "arrowdown"
                | "enter"
                | "tab"
                | "shift-tab"
                | "escape"
        );
        if !is_edit_key && self.modal_accepts_text_edit() {
            if let Some(text) = keystroke
                .key_char
                .clone()
                .or_else(|| (keystroke.key.chars().count() == 1).then(|| keystroke.key.clone()))
            {
                self.modal_insert_text(&text, cx);
                cx.stop_propagation();
                return;
            }
        }
        if self.handle_modal_key(key, cx) {
            cx.stop_propagation();
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            return;
        }
        if !self.focus_handle.is_focused(window) {
            self.trigger_composer_bloom();
        }
        self.focus_handle.focus(window);
        self.is_selecting = true;
        let index = self.index_for_mouse_position(event.position);
        if event.modifiers.shift {
            self.select_to(index, cx);
        } else {
            self.move_to(index, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.is_selecting = false;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    // ------------------------------------------------------------------
    // Editor state helpers (gpui examples/input.rs pattern)
    // ------------------------------------------------------------------

    fn set_editor_content(&mut self, text: String, cx: &mut Context<Self>) {
        self.composer_undo.clear();
        self.composer_redo.clear();
        self.composer_edit_group = None;
        self.composer_undo_break = false;
        self.slash_selected = 0;
        self.content = text;
        let len = self.content.len();
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    /// Mirrors the composer into the durable draft store. `allow_clear` is only
    /// true for real user edits so navigation resets cannot wipe another
    /// session's stored draft before the new session is selected.
    fn sync_draft(&mut self, allow_clear: bool, cx: &mut Context<Self>) {
        if !self.persist_preferences {
            return;
        }
        let Some(session_id) = self.shell.active_session_id.clone() else {
            return;
        };
        if !allow_clear && self.content.trim().is_empty() && self.attachments.is_empty() {
            return;
        }
        let oversize = self.content.len() > crate::drafts::persist_limit();
        if !self
            .drafts
            .set_with_attachments(&session_id, &self.content, &self.attachments)
        {
            if oversize && !self.draft_oversize_warned {
                self.draft_oversize_warned = true;
                self.shell.feed.add_system_notice(format!(
                    "This draft is larger than the {} that can be saved across restarts — it will be lost if the app closes. Copy it somewhere safe if you need it.",
                    crate::drafts::persist_limit_display()
                ));
                cx.notify();
            }
        } else {
            self.draft_oversize_warned = false;
        }
        // An oversize draft removes any previously persisted entry; the flush
        // must still run so that removal reaches disk.
        if self.drafts.is_dirty() && !self.draft_flush_pending {
            self.draft_flush_pending = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                this.update(cx, |view, _cx| {
                    view.draft_flush_pending = false;
                    if let Err(error) = view.drafts.flush() {
                        log::warn!("failed to persist drafts: {error}");
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn flush_drafts(&mut self) {
        if !self.persist_preferences {
            return;
        }
        if let Err(error) = self.drafts.flush() {
            log::warn!("failed to persist drafts: {error}");
        }
    }

    /// Folds queued prompts into their sessions' drafts ahead of a window
    /// close or quit. Queues live only in memory, so without this a held
    /// prompt dies with the window.
    fn fold_queues_into_drafts(&mut self) {
        if !self.persist_preferences {
            return;
        }
        let queues: Vec<(String, Vec<String>, Vec<String>)> = self
            .queued_prompts
            .iter()
            .map(|(session, queue)| {
                let mut texts = Vec::new();
                let mut attachments = Vec::new();
                for prompt in queue.iter() {
                    if !prompt.text.trim().is_empty() {
                        texts.push(prompt.text.clone());
                    }
                    for path in &prompt.attachments {
                        if !attachments.contains(path) {
                            attachments.push(path.clone());
                        }
                    }
                }
                (session.clone(), texts, attachments)
            })
            .collect();
        for (session, texts, queued_attachments) in queues {
            if texts.is_empty() && queued_attachments.is_empty() {
                continue;
            }
            let queued = texts.join("\n\n");
            let merged = match self.drafts.get(&session) {
                Some(existing) if !existing.trim().is_empty() && !queued.is_empty() => {
                    format!("{queued}\n\n{existing}")
                }
                Some(existing) if !existing.trim().is_empty() => existing.to_string(),
                _ => queued,
            };
            let mut merged_attachments = queued_attachments;
            for path in self.drafts.get_attachments(&session) {
                if !merged_attachments.contains(path) {
                    merged_attachments.push(path.clone());
                }
            }
            self.drafts
                .set_with_attachments(&session, &merged, &merged_attachments);
        }
    }

    /// Restores a persisted draft when the composer is blank for `session_id`.
    fn restore_draft(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if !self.content.trim().is_empty() || !self.attachments.is_empty() {
            return;
        }
        let text = self.drafts.get(session_id).unwrap_or("").to_string();
        let attachments = self.drafts.get_attachments(session_id).to_vec();
        if text.is_empty() && attachments.is_empty() {
            return;
        }
        self.attachments = attachments;
        self.set_editor_content(text, cx);
    }

    fn reset_editor(&mut self, cx: &mut Context<Self>) {
        self.set_editor_content(String::new(), cx);
        self.clear_attachment_motion(cx);
    }

    fn attachment_reveal(&self, cx: &Context<Self>, path: &str) -> motion::RevealMotion {
        motion::RevealMotion::for_identity(cx.entity().entity_id(), "attachment_reveal", path)
    }

    fn approval_spring(&self, cx: &Context<Self>, approval_id: &str) -> motion::SpringKey {
        motion::SpringKey::for_slot(
            cx.entity().entity_id(),
            "approval_state",
            motion::slot(approval_id),
        )
    }

    fn sync_approval_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut current = HashSet::new();
        for item in self.shell.feed.iter_items() {
            let MessageItem::Approval(card) = item else {
                continue;
            };
            current.insert(card.approval_id.clone());
            let key = self.approval_spring(cx, &card.approval_id);
            match self.approval_visuals.get(&card.approval_id).copied() {
                None => {
                    self.approval_visuals.insert(
                        card.approval_id.clone(),
                        ApprovalVisual {
                            from_state: card.state,
                            state: card.state,
                            from_color: card.state.color(&HermesTheme::get(cx)),
                        },
                    );
                    motion::MotionSystem::snap(window, cx, key, 1.0, motion::SNAPPY);
                }
                Some(visual) if visual.state != card.state => {
                    let progress = motion::MotionSystem::value(cx, key);
                    let theme = HermesTheme::get(cx);
                    let from_color = visual.color(theme, progress);
                    self.approval_visuals.insert(
                        card.approval_id.clone(),
                        ApprovalVisual {
                            from_state: visual.state,
                            state: card.state,
                            from_color,
                        },
                    );
                    motion::MotionSystem::snap(window, cx, key, 0.0, motion::SNAPPY);
                    motion::MotionSystem::set_opacity_target(window, cx, key, 1.0, motion::SNAPPY);
                }
                Some(_) => {}
            }
        }

        let stale: Vec<String> = self
            .approval_visuals
            .keys()
            .filter(|approval_id| !current.contains(*approval_id))
            .cloned()
            .collect();
        for approval_id in stale {
            let key = self.approval_spring(cx, &approval_id);
            motion::MotionSystem::remove(cx, key);
            self.approval_visuals.remove(&approval_id);
        }
    }

    fn prune_outgoing_attachments(&mut self, cx: &mut Context<Self>) {
        let settled: Vec<String> = self
            .outgoing_attachments
            .iter()
            .filter(|path| {
                let reveal = self.attachment_reveal(cx, path);
                motion::MotionSystem::is_settled(cx, reveal.spatial)
                    && motion::MotionSystem::is_settled(cx, reveal.opacity)
            })
            .cloned()
            .collect();
        for path in &settled {
            self.attachment_reveal(cx, path).remove(cx);
        }
        self.outgoing_attachments
            .retain(|path| !settled.contains(path));
    }

    fn clear_attachment_motion(&mut self, cx: &mut Context<Self>) {
        for path in self
            .attachments
            .iter()
            .chain(self.outgoing_attachments.iter())
        {
            self.attachment_reveal(cx, path).remove(cx);
        }
        self.attachments.clear();
        self.outgoing_attachments.clear();
    }

    fn composer_snapshot(&self) -> ComposerSnapshot {
        ComposerSnapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
            selection_reversed: self.selection_reversed,
            marked_range: self.marked_range.clone(),
        }
    }

    fn record_composer_edit(&mut self, range: &Range<usize>, new_text: &str) {
        let kind = if new_text.is_empty() {
            TextEditKind::Delete
        } else if range.is_empty() {
            TextEditKind::Insert
        } else {
            TextEditKind::Replace
        };
        let continues = !self.composer_undo_break
            && new_text.chars().count() <= 1
            && self.composer_edit_group.is_some_and(|(previous, at)| {
                previous == kind && at.elapsed() < Duration::from_millis(750)
            });
        if !continues {
            self.composer_undo.push(self.composer_snapshot());
            if self.composer_undo.len() > MAX_UNDO_HISTORY {
                self.composer_undo.remove(0);
            }
        }
        self.composer_redo.clear();
        self.composer_edit_group = Some((kind, Instant::now()));
        self.composer_undo_break =
            !continues && (kind == TextEditKind::Replace || new_text.chars().count() > 1);
    }

    fn restore_composer_snapshot(&mut self, snapshot: ComposerSnapshot, cx: &mut Context<Self>) {
        self.content = snapshot.content;
        self.selected_range = snapshot.selected_range;
        self.selection_reversed = snapshot.selection_reversed;
        self.marked_range = snapshot.marked_range;
        self.sync_draft(true, cx);
        cx.notify();
    }

    fn undo_composer(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.composer_undo.pop() {
            self.composer_redo.push(self.composer_snapshot());
            self.composer_edit_group = None;
            self.composer_undo_break = true;
            self.restore_composer_snapshot(previous, cx);
        }
    }

    fn redo_composer(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.composer_redo.pop() {
            self.composer_undo.push(self.composer_snapshot());
            if self.composer_undo.len() > MAX_UNDO_HISTORY {
                self.composer_undo.remove(0);
            }
            self.composer_edit_group = None;
            self.composer_undo_break = true;
            self.restore_composer_snapshot(next, cx);
        }
    }

    fn modal_accepts_text_edit(&self) -> bool {
        match &self.shell.active_modal {
            ActiveModal::ModelPicker(picker) => picker.stage == ModelPickerStage::Models,
            ActiveModal::Palette(_) | ActiveModal::BranchPicker(_) | ActiveModal::SessionSearch(_) => {
                true
            }
            ActiveModal::Changes(_) => true,
            ActiveModal::Account(modal) => modal.accepts_text_edit(),
            ActiveModal::SessionAction(modal) => modal.accepts_text_edit(),
            ActiveModal::Extensions(modal) => modal.accepts_text_edit(),
            ActiveModal::Settings(modal) => modal.accepts_text_edit(),
            ActiveModal::QuickAsk(modal) => modal.accepts_text_edit(),
            _ => false,
        }
    }

    fn modal_selected_text(&self) -> Option<String> {
        match &self.shell.active_modal {
            ActiveModal::Palette(modal) => Some(modal.selected_text()),
            ActiveModal::BranchPicker(modal) => Some(modal.selected_text()),
            ActiveModal::ModelPicker(modal) => Some(modal.selected_search_text()),
            ActiveModal::SessionSearch(modal) => Some(modal.selected_text()),
            ActiveModal::Changes(modal) => Some(modal.selected_text()),
            ActiveModal::Account(modal) => modal.selected_text(),
            ActiveModal::SessionAction(modal) => modal.selected_text(),
            ActiveModal::Extensions(modal) => modal.selected_text(),
            ActiveModal::Settings(modal) => modal.selected_text(),
            ActiveModal::QuickAsk(modal) => Some(modal.selected_text()),
            _ => None,
        }
    }

    fn modal_range_to_utf16(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let (value, _, _) = self.modal_text_state()?;
        let convert = |offset: usize| value[..offset].chars().map(char::len_utf16).sum();
        Some(convert(range.start)..convert(range.end))
    }

    fn modal_range_from_utf16(&self, range: &Range<usize>) -> Option<Range<usize>> {
        let (value, _, _) = self.modal_text_state()?;
        let convert = |offset: usize| {
            let mut utf8_offset = 0;
            let mut utf16_offset = 0;
            for ch in value.chars() {
                if utf16_offset >= offset {
                    break;
                }
                utf16_offset += ch.len_utf16();
                utf8_offset += ch.len_utf8();
            }
            utf8_offset
        };
        Some(convert(range.start)..convert(range.end))
    }

    fn modal_text_state(&self) -> Option<(Zeroizing<String>, usize, usize)> {
        match &self.shell.active_modal {
            ActiveModal::Palette(modal) => Some((modal.query.clone().into(), modal.cursor, modal.anchor)),
            ActiveModal::BranchPicker(modal) => {
                Some((modal.query.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::ModelPicker(modal) => Some((
                modal.search_query.clone().into(),
                modal.search_cursor,
                modal.search_anchor,
            )),
            ActiveModal::SessionSearch(modal) => Some((modal.query.clone().into(), modal.cursor, modal.anchor)),
            ActiveModal::Changes(modal) => {
                Some((modal.message.clone().into(), modal.cursor, modal.anchor))
            }
            ActiveModal::Account(modal) => {
                if modal.focus_password() {
                    Some((modal.password.clone().into(), modal.password_cursor, modal.password_anchor))
                } else {
                    Some((modal.email.clone().into(), modal.email_cursor, modal.email_anchor))
                }
            }
            ActiveModal::SessionAction(modal) => Some((
                modal.draft.clone().into(),
                modal.draft_cursor,
                modal.draft_anchor,
            )),
            ActiveModal::Extensions(modal) => modal.text_selection(),
            ActiveModal::Settings(modal) => modal
                .text_selection()
                .map(|(value, cursor, anchor)| (value.into(), cursor, anchor)),
            ActiveModal::QuickAsk(modal) => {
                Some((modal.input.clone().into(), modal.cursor, modal.anchor))
            }
            _ => None,
        }
    }

    fn modal_replace_range(&mut self, range: Range<usize>, text: &str) -> bool {
        let Some((value, _, _)) = self.modal_text_state() else {
            return false;
        };
        let start = crate::ui::modals::text_input::boundary(&value, range.start);
        let end = crate::ui::modals::text_input::boundary(&value, range.end);
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::BranchPicker(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::ModelPicker(modal) => {
                modal.move_search_cursor_to(start, false);
                modal.move_search_cursor_to(end, true);
                modal.push_search_char(text);
            }
            ActiveModal::SessionSearch(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::Changes(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::Account(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::SessionAction(modal) => {
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            ActiveModal::Extensions(modal) => {
                modal.replace_text_range(start..end, text);
            }
            ActiveModal::Settings(modal) => {
                modal.replace_text_range(start..end, text);
            }
            ActiveModal::QuickAsk(modal) => {
                if !modal.accepts_text_edit() {
                    return false;
                }
                modal.move_cursor_to(start, false);
                modal.move_cursor_to(end, true);
                modal.push_char(text);
            }
            _ => return false,
        }
        true
    }

    fn modal_select_range(&mut self, range: Range<usize>) {
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::ModelPicker(modal) => {
                modal.move_search_cursor_to(range.start, false);
                modal.move_search_cursor_to(range.end, true);
            }
            ActiveModal::SessionSearch(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::Changes(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::Account(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::SessionAction(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            ActiveModal::Extensions(modal) => modal.select_text_range(range),
            ActiveModal::Settings(modal) => modal.select_text_range(range),
            ActiveModal::QuickAsk(modal) => {
                modal.move_cursor_to(range.start, false);
                modal.move_cursor_to(range.end, true);
            }
            _ => {}
        }
    }

    fn modal_move_cursor_to(&mut self, offset: usize, selecting: bool) {
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::ModelPicker(modal) => modal.move_search_cursor_to(offset, selecting),
            ActiveModal::SessionSearch(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Changes(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Account(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::SessionAction(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Extensions(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::Settings(modal) => modal.move_cursor_to(offset, selecting),
            ActiveModal::QuickAsk(modal) => modal.move_cursor_to(offset, selecting),
            _ => {}
        }
    }

    fn apply_editor_motion(
        &mut self,
        unit: TextUnit,
        forward: bool,
        selecting: bool,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            self.abort_modal_ime();
            let Some((value, cursor, _)) = self.modal_text_state() else {
                return;
            };
            let target = move_target(&value, cursor, unit, forward);
            self.modal_move_cursor_to(target, selecting);
            self.modal_undo_break = true;
            cx.notify();
            return;
        }
        let target = move_target(&self.content, self.cursor_offset(), unit, forward);
        if selecting {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
    }

    fn apply_editor_delete(
        &mut self,
        unit: TextUnit,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            self.abort_modal_ime();
            let Some((value, cursor, anchor)) = self.modal_text_state() else {
                return;
            };
            let range = delete_target(&value, cursor, anchor, unit, forward);
            self.record_modal_edit(TextEditKind::Delete);
            self.modal_replace_range(range, "");
            cx.notify();
            return;
        }
        let anchor = if self.selection_reversed {
            self.selected_range.end
        } else {
            self.selected_range.start
        };
        let range = delete_target(&self.content, self.cursor_offset(), anchor, unit, forward);
        self.replace_text_in_range(Some(range), "", window, cx);
    }

    fn abort_modal_ime(&mut self) {
        if let Some(snapshot) = self.modal_ime_snapshot.take() {
            self.shell.active_modal = snapshot;
        }
        self.modal_marked_range = None;
    }

    fn modal_insert_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.abort_modal_ime();
        if !self.modal_accepts_text_edit() {
            return;
        }
        let replacing = self.modal_selected_text().is_some_and(|text| !text.is_empty());
        let kind = if replacing {
            TextEditKind::Replace
        } else if text.chars().count() > 1 {
            TextEditKind::Replace
        } else {
            TextEditKind::Insert
        };
        self.record_modal_edit(kind);
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => modal.push_char(text),
            ActiveModal::BranchPicker(modal) => modal.push_char(text),
            ActiveModal::ModelPicker(modal) => modal.push_search_char(text),
            ActiveModal::SessionSearch(modal) => modal.push_char(text),
            ActiveModal::Changes(modal) => modal.push_char(text),
            ActiveModal::Account(modal) => modal.push_char(text),
            ActiveModal::SessionAction(modal) => modal.push_char(text),
            ActiveModal::Extensions(modal) => modal.push_char(text),
            ActiveModal::Settings(modal) => modal.push_char(text),
            ActiveModal::QuickAsk(modal) => modal.push_char(text),
            _ => {}
        }
        cx.notify();
    }

    fn modal_select_all(&mut self, cx: &mut Context<Self>) {
        self.abort_modal_ime();
        self.modal_undo_break = true;
        match &mut self.shell.active_modal {
            ActiveModal::Palette(modal) => modal.select_all_text(),
            ActiveModal::BranchPicker(modal) => modal.select_all_text(),
            ActiveModal::ModelPicker(modal) => modal.select_all_search(),
            ActiveModal::SessionSearch(modal) => modal.select_all_text(),
            ActiveModal::Changes(modal) => modal.select_all_text(),
            ActiveModal::Account(modal) => modal.select_all_text(),
            ActiveModal::SessionAction(modal) => modal.select_all_text(),
            ActiveModal::Extensions(modal) => modal.select_all_text(),
            ActiveModal::Settings(modal) => modal.select_all_text(),
            ActiveModal::QuickAsk(modal) => modal.select_all_text(),
            _ => return,
        }
        cx.notify();
    }

    fn clear_modal_history(&mut self) {
        self.modal_undo.clear();
        self.modal_redo.clear();
        self.modal_edit_group = None;
        self.modal_undo_break = true;
        self.modal_marked_range = None;
        self.modal_ime_snapshot = None;
    }

    fn record_modal_edit(&mut self, kind: TextEditKind) {
        if matches!(
            &self.shell.active_modal,
            ActiveModal::Settings(modal) if modal.is_editing_provider()
        ) || matches!(
            &self.shell.active_modal,
            ActiveModal::Extensions(modal) if modal.editing_credential() || modal.editing_mcp_server()
        ) {
            return;
        }
        if self.modal_undo.last().is_some_and(|previous| {
            std::mem::discriminant(previous) != std::mem::discriminant(&self.shell.active_modal)
        }) {
            self.clear_modal_history();
        }
        let continues = !self.modal_undo_break
            && self.modal_edit_group.is_some_and(|(previous, at)| {
                previous == kind && at.elapsed() < Duration::from_millis(750)
            });
        if !continues {
            self.modal_undo.push(self.shell.active_modal.clone());
            if self.modal_undo.len() > MAX_UNDO_HISTORY {
                self.modal_undo.remove(0);
            }
        }
        self.modal_redo.clear();
        self.modal_edit_group = Some((kind, Instant::now()));
        self.modal_undo_break = false;
    }

    fn undo_modal(&mut self) -> bool {
        if self.modal_undo.last().is_some_and(|previous| {
            std::mem::discriminant(previous) != std::mem::discriminant(&self.shell.active_modal)
        }) {
            self.clear_modal_history();
            return false;
        }
        let Some(previous) = self.modal_undo.pop() else {
            return false;
        };
        self.modal_redo.push(self.shell.active_modal.clone());
        self.modal_edit_group = None;
        self.modal_undo_break = true;
        self.shell.active_modal = previous;
        true
    }

    fn redo_modal(&mut self) -> bool {
        if self.modal_redo.last().is_some_and(|next| {
            std::mem::discriminant(next) != std::mem::discriminant(&self.shell.active_modal)
        }) {
            self.clear_modal_history();
            return false;
        }
        let Some(next) = self.modal_redo.pop() else {
            return false;
        };
        self.modal_undo.push(self.shell.active_modal.clone());
        if self.modal_undo.len() > MAX_UNDO_HISTORY {
            self.modal_undo.remove(0);
        }
        self.modal_edit_group = None;
        self.modal_undo_break = true;
        self.shell.active_modal = next;
        true
    }

    /// Opens the native file picker and stages the picked files as prompt
    /// attachments (deduped; the runtime enforces its own count/size budget).
    fn open_file_picker(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A synchronous modal nests the macOS run loop while GPUI holds AppCell.
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Attach files")
            .set_parent(window)
            .pick_files();
        cx.spawn_in(window, async move |this, cx| {
            if let Some(paths) = dialog.await {
                let _ = cx.update(|window, cx| {
                    let _ = this.update(cx, |view, cx| {
                        for path in paths {
                            view.stage_attachment(
                                path.path().to_string_lossy().to_string(),
                                window,
                                cx,
                            );
                        }
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    fn stage_attachment(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.attachments.contains(&path) {
            return;
        }
        self.outgoing_attachments
            .retain(|outgoing| outgoing != &path);
        self.attachments.push(path.clone());
        self.attachment_reveal(cx, &path).enter(window, cx);
        cx.notify();
    }

    /// Saves a pasted clipboard image beside the app config and stages it as an
    /// attachment, since the runtime reads attachment paths rather than bitmap
    /// payloads.
    fn attach_pasted_image(
        &mut self,
        bytes: Vec<u8>,
        format: gpui::ImageFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extension = match format {
            gpui::ImageFormat::Png => "png",
            gpui::ImageFormat::Jpeg => "jpg",
            gpui::ImageFormat::Webp => "webp",
            gpui::ImageFormat::Gif => "gif",
            gpui::ImageFormat::Svg => "svg",
            gpui::ImageFormat::Bmp => "bmp",
            gpui::ImageFormat::Tiff => "tiff",
        };
        let dir = crate::preferences::default_config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("attachments");
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.shell.feed.add_system_notice(format!(
                "Could not create the pasted-image folder: {error}"
            ));
            cx.notify();
            return;
        }
        let stamp = chrono::Utc::now().timestamp_millis();
        let mut path = dir.join(format!("pasted-{stamp}.{extension}"));
        let mut bump = 1;
        while path.exists() {
            bump += 1;
            path = dir.join(format!("pasted-{stamp}-{bump}.{extension}"));
        }
        if let Err(error) = std::fs::write(&path, bytes) {
            self.shell.feed.add_system_notice(format!(
                "Could not save the pasted image: {error}"
            ));
            cx.notify();
            return;
        }
        Self::prune_stale_pasted_images(&dir, 30);
        self.stage_attachment(path.to_string_lossy().to_string(), window, cx);
    }

    /// Removes pasted-image spool files older than the retention window so
    /// the attachments folder does not grow without bound. Best-effort: any
    /// failure just leaves the file for the next paste.
    fn prune_stale_pasted_images(dir: &std::path::Path, keep_days: u64) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let cutoff = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|age| age.saturating_sub(std::time::Duration::from_secs(keep_days * 24 * 3600)))
            .unwrap_or_default();
        for entry in entries.flatten() {
            if !entry.file_name().to_string_lossy().starts_with("pasted-") {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                continue;
            }
            if meta
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|age| age < cutoff)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn remove_attachment(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self
            .attachments
            .iter()
            .position(|attached| attached == path)
        else {
            return;
        };
        self.attachments.remove(index);
        if let Ok(relative) = std::path::Path::new(path).strip_prefix(&self.workspace) {
            let rel = relative.to_string_lossy().replace('\\', "/");
            if !rel.is_empty() {
                let with_space = format!("@{rel} ");
                let bare = format!("@{rel}");
                let next = if self.content.contains(&with_space) {
                    self.content.replacen(&with_space, "", 1)
                } else if self.content.contains(&bare) {
                    self.content.replacen(&bare, "", 1)
                } else {
                    self.content.clone()
                };
                if next != self.content {
                    self.content = next;
                    let len = self.content.len();
                    let start = self.selected_range.start.min(len);
                    let end = self.selected_range.end.min(len);
                    self.selected_range = start..end;
                    self.marked_range = None;
                    self.composer_undo_break = true;
                }
            }
        }
        if !self
            .outgoing_attachments
            .iter()
            .any(|outgoing| outgoing == path)
        {
            self.outgoing_attachments.push(path.to_string());
        }
        self.attachment_reveal(cx, path).exit(window, cx);
        self.sync_draft(true, cx);
        cx.notify();
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.composer_undo_break = true;
        self.selected_range = offset..offset;
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.composer_undo_break = true;
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify();
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    fn line_starts(&self) -> Vec<usize> {
        let mut starts = vec![0];
        for (i, byte) in self.content.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(i + 1);
            }
        }
        starts
    }

    fn line_len(&self, line: usize) -> usize {
        let starts = self.line_starts();
        let start = starts[line];
        let end = starts
            .get(line + 1)
            .map(|s| s - 1)
            .unwrap_or(self.content.len());
        end - start
    }

    fn line_col(&self, offset: usize) -> (usize, usize) {
        let starts = self.line_starts();
        let line = starts.partition_point(|&s| s <= offset).saturating_sub(1);
        (line, offset - starts[line])
    }

    fn wrapped_index_for_local(&self, local: Point<Pixels>, lines: &[WrappedLine]) -> usize {
        if lines.is_empty() {
            return self.content.len();
        }
        let target_y = local.y + self.last_scroll_y;
        if target_y < px(0.0) {
            return 0;
        }
        let starts = self.line_starts();
        let line_height = self.last_line_height;
        let mut para_y = px(0.0);
        for (i, w) in lines.iter().enumerate() {
            let para_h = line_height * (w.wrap_boundaries.len() + 1) as f32;
            if target_y < para_y + para_h || i + 1 == lines.len() {
                let rel_y = (target_y - para_y).clamp(px(0.0), (para_h - px(0.5)).max(px(0.0)));
                let col = match w.closest_index_for_position(point(local.x.max(px(0.0)), rel_y), line_height) {
                    Ok(idx) | Err(idx) => idx,
                };
                return (starts.get(i).copied().unwrap_or(0) + col).min(self.content.len());
            }
            para_y += para_h;
        }
        self.content.len()
    }

    fn move_vertically(&mut self, up: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor_offset();
        let (line, col) = self.line_col(cursor);
        if let Some(lines) = self.last_layout.as_ref() {
            if let Some(w) = lines.get(line) {
                let line_height = self.last_line_height;
                let para_top: Pixels = lines[..line]
                    .iter()
                    .map(|p| line_height * (p.wrap_boundaries.len() + 1) as f32)
                    .fold(px(0.0), |a, b| a + b);
                let total_h: Pixels = lines
                    .iter()
                    .map(|p| line_height * (p.wrap_boundaries.len() + 1) as f32)
                    .fold(px(0.0), |a, b| a + b);
                let pos = w
                    .position_for_index(col.min(w.len()), line_height)
                    .unwrap_or(point(px(0.0), px(0.0)));
                let target_abs_y = para_top + pos.y + line_height * 0.5
                    + if up { -line_height } else { line_height };
                if target_abs_y < px(0.0) || target_abs_y >= total_h {
                    return;
                }
                let local = point(pos.x, target_abs_y - self.last_scroll_y);
                let mut offset = self.wrapped_index_for_local(local, lines);
                while offset > 0 && !self.content.is_char_boundary(offset) {
                    offset -= 1;
                }
                self.move_to(offset, cx);
                return;
            }
        }
        let starts = self.line_starts();
        let target = if up {
            line.saturating_sub(1)
        } else {
            (line + 1).min(starts.len() - 1)
        };
        if target == line {
            return;
        }
        let mut offset = starts[target] + col.min(self.line_len(target));
        while offset > 0 && !self.content.is_char_boundary(offset) {
            offset -= 1;
        }
        self.move_to(offset, cx);
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(lines)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return self.content.len();
        };
        let Some(local) = bounds.localize(&position) else {
            return self.content.len();
        };
        self.wrapped_index_for_local(local, lines)
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    fn toggle_reasoning(
        &mut self,
        assistant_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, assistant)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id) {
            if let Some(reasoning) = &mut assistant.reasoning {
                reasoning.toggle();
                motion::RevealMotion::for_identity(
                    cx.entity().entity_id(),
                    "reasoning_reveal",
                    &format!("reasoning_{assistant_id}"),
                )
                .set(window, cx, reasoning.is_expanded);
                self.feed_pending_splice_row = Some(row_idx);
                self.shell.feed.mark_changed();
                cx.notify();
            }
        }
    }

    fn toggle_tool_input(
        &mut self,
        assistant_id: &str,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, tool)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id)
            .and_then(|(row_idx, assistant)| {
                assistant
                    .tool_calls
                    .iter_mut()
                    .find(|tool| tool.call_id == call_id)
                    .map(|tool| (row_idx, tool))
            })
        {
            tool.toggle_input();
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "tool_reveal",
                &format!("{call_id}:input"),
            )
            .set(window, cx, tool.input_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    fn toggle_tool_output(
        &mut self,
        assistant_id: &str,
        call_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, tool)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id)
            .and_then(|(row_idx, assistant)| {
                assistant
                    .tool_calls
                    .iter_mut()
                    .find(|tool| tool.call_id == call_id)
                    .map(|tool| (row_idx, tool))
            })
        {
            tool.toggle_output();
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "tool_reveal",
                &format!("{call_id}:output"),
            )
            .set(window, cx, tool.output_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    fn toggle_work_group(&mut self, assistant_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((row_idx, assistant)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id) {
            assistant.toggle_work_group();
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "work_reveal",
                &format!("work_{assistant_id}"),
            )
            .set(window, cx, assistant.work_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    fn toggle_work_step(
        &mut self,
        assistant_id: &str,
        step_index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row_idx, assistant)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id) {
            let expanded = assistant.toggle_work_step(step_index);
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "work_step_reveal",
                &format!("{assistant_id}:{step_index}"),
            )
            .set(window, cx, expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    /// Expands or collapses the Changes card on an assistant message (P4).
    fn toggle_changes(&mut self, assistant_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((row_idx, assistant)) = find_assistant_row_mut(&mut self.shell.feed, assistant_id) {
            assistant.changes_expanded = !assistant.changes_expanded;
            motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "changes_reveal",
                &format!("changes_{assistant_id}"),
            )
            .set(window, cx, assistant.changes_expanded);
            self.feed_pending_splice_row = Some(row_idx);
            self.shell.feed.mark_changed();
            cx.notify();
        }
    }

    /// The gauge total for the action bar ("24.5k tokens"), or `None` while
    /// the gauge has not reported anything (the count is then hidden).
    fn action_token_count(&self) -> Option<String> {
        let gauge = &self.shell.composer.token_gauge;
        if gauge.current_tokens == 0 {
            None
        } else {
            Some(format!(
                "{} tokens",
                format_token_number(gauge.current_tokens)
            ))
        }
    }

    /// Per-assistant handlers for the session feed: Copy, Retry, Changes,
    /// and the reasoning/tool disclosures. Built per render because they
    /// capture message state and the weak entity handle.
    fn show_toast(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_generation = self.toast_generation.wrapping_add(1);
        let gen = self.toast_generation;
        self.toast_message = Some(message.into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1800))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.toast_generation == gen {
                    view.toast_message = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn action_bar_handlers_for(weak: WeakEntity<Self>, assistant_id: &str) -> ActionBarHandlers {
        let weak_copy = weak.clone();
        let weak_copy_payload = weak.clone();
        let weak_retry = weak.clone();
        let weak_changes = weak.clone();
        let weak_work_group = weak.clone();
        let weak_work_step = weak.clone();
        let weak_reasoning = weak.clone();
        let weak_tool_input = weak.clone();
        let weak_edit = weak.clone();
        let weak_tool_output = weak;
        let copy_id = assistant_id.to_string();
        let retry_id = assistant_id.to_string();
        let changes_id = assistant_id.to_string();
        let work_group_id = assistant_id.to_string();
        let work_step_id = assistant_id.to_string();
        let reasoning_id = assistant_id.to_string();
        let tool_input_id = assistant_id.to_string();
        let tool_output_id = assistant_id.to_string();
        let edit_id = assistant_id.to_string();
        ActionBarHandlers {
            copy: Some(Rc::new(move |_, _, cx| {
                let _ = weak_copy.update(cx, |this, cx| {
                    let content = this.shell.feed.iter_items().rev().find_map(|m| match m {
                        MessageItem::Assistant(a) if a.id == copy_id => Some(a.content.clone()),
                        _ => None,
                    });
                    if let Some(content) = content {
                        cx.write_to_clipboard(ClipboardItem::new_string(content));
                        this.show_toast("Copied response to clipboard", cx);
                    }
                });
            })),
            copy_payload: Some(Rc::new(move |text: &str, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                let _ = weak_copy_payload.update(cx, |this, cx| {
                    this.show_toast("Copied to clipboard", cx);
                });
            })),
            retry: Some(Rc::new(move |_, _, cx| {
                weak_retry
                    .update(cx, |this, cx| this.regenerate(&retry_id, cx))
                    .ok();
            })),
            changes: Some(Rc::new(move |_, window, cx| {
                weak_changes
                    .update(cx, |this, cx| this.toggle_changes(&changes_id, window, cx))
                    .ok();
            })),
            work_group: Some(Rc::new(move |_, window, cx| {
                weak_work_group
                    .update(cx, |this, cx| this.toggle_work_group(&work_group_id, window, cx))
                    .ok();
            })),
            work_step: Some(Rc::new(move |step_index, _, window, cx| {
                weak_work_step
                    .update(cx, |this, cx| {
                        this.toggle_work_step(&work_step_id, step_index, window, cx)
                    })
                    .ok();
            })),
            reasoning: Some(Rc::new(move |_, window, cx| {
                weak_reasoning
                    .update(cx, |this, cx| {
                        this.toggle_reasoning(&reasoning_id, window, cx)
                    })
                    .ok();
            })),
            tool_input: Some(Rc::new(move |call_id, _, window, cx| {
                weak_tool_input
                    .update(cx, |this, cx| {
                        this.toggle_tool_input(&tool_input_id, call_id, window, cx)
                    })
                    .ok();
            })),
            tool_output: Some(Rc::new(move |call_id, _, window, cx| {
                weak_tool_output
                    .update(cx, |this, cx| {
                        this.toggle_tool_output(&tool_output_id, call_id, window, cx)
                    })
                    .ok();
            })),
            edit_prompt: Some(Rc::new(move |_, _, cx| {
                weak_edit
                    .update(cx, |this, cx| this.begin_edit_resend(&edit_id, cx))
                    .ok();
            })),
        }
    }

    fn render_composer(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
        variant: ComposerVariant,
    ) -> Div {
        self.prune_outgoing_attachments(cx);

        if self.mention_query().is_some() {
            self.ensure_mention_files(cx);
        } else if self.mention_scope.is_some() {
            self.mention_scope = None;
        }

        let running = self.active_turn_running();
        let clarification = self.planning.clarification.clone();
        let clarifying = clarification.is_some();
        let can_send = if let Some(state) = &clarification {
            !self.content.trim().is_empty() && state.request.allow_freeform && !state.submitting
        } else {
            (!self.content.trim().is_empty() || !self.attachments.is_empty()) && !running
        };
        let send_btn = SendButton::new(running && !clarifying, can_send);
        let session = variant == ComposerVariant::Session;
        let mode = self.session_mode;
        let placeholder = if let Some(state) = &clarification {
            if state.request.allow_freeform {
                "Type your answer...".to_string()
            } else {
                "Choose a clarification option above".to_string()
            }
        } else if mode == SessionMode::Plan {
            "Describe what to plan...".to_string()
        } else if session {
            SESSION_PLACEHOLDER.to_string()
        } else {
            self.shell.composer.placeholder.clone()
        };

        let mut chips_row = div().w_full().flex().flex_wrap().gap(px(6.0)).pb(px(8.0));
        // A path can land in both lists while an exit animation is still
        // running (fork/edit-restore re-assigns `attachments`); render it once
        // and keep the duplicate element id out of the same row.
        let mut staged_paths = std::collections::HashSet::new();
        for path in self
            .attachments
            .iter()
            .chain(self.outgoing_attachments.iter())
        {
            let path = path.clone();
            if !staged_paths.insert(path.clone()) {
                continue;
            }
            let outgoing = self.outgoing_attachments.contains(&path);
            let reveal = self.attachment_reveal(cx, &path);
            if !outgoing {
                reveal.ensure(window, cx, 1.0);
            }
            let values = reveal.values(cx);
            let selector = SharedString::from(format!(
                "attach_chip_{}",
                motion::slot(&format!("attachment_reveal:{path}"))
            ));
            let name: String = path
                .rsplit(['/', '\\'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&path)
                .to_string();
            let mut chip = div()
                .id(selector.clone())
                .debug_selector(move || selector.to_string())
                .flex()
                .items_center()
                .gap(px(4.0))
                .max_w(px(220.0))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_chip)
                .border_1()
                .border_color(theme.mockup_border)
                .opacity(values.opacity.clamp(0.0, 1.0));
            if !outgoing {
                chip = chip
                    .cursor_pointer()
                    .hover(|style| style.bg(theme.mockup_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.remove_attachment(&path, window, cx);
                    }));
            }
            chips_row = chips_row.child(
                chip.child(
                    div()
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_muted)
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(name),
                )
                .child(
                    div()
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .flex_none()
                        .child("✕"),
                ),
            );
        }
        let chips_visible =
            !self.attachments.is_empty() || !self.outgoing_attachments.is_empty();
        let row_reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "attachment_row_reveal",
            "composer",
        );
        if chips_visible {
            row_reveal.enter(window, cx);
        } else if motion::MotionSystem::has(&*cx, row_reveal.spatial) {
            row_reveal.exit(window, cx);
        }
        let row_values = row_reveal.values(cx);
        let attachment_chips = (chips_visible || row_values.is_visible())
            .then(|| row_reveal.collapsible(chips_row, row_values));

        let queued_strip = self
            .shell
            .active_session_id
            .as_ref()
            .and_then(|id| self.queued_prompts.get(id))
            .filter(|queue| !queue.is_empty())
            .map(|queue| {
                let entries: Vec<(u64, String)> = queue
                    .iter()
                    .map(|entry| {
                        let first_line = entry.text.lines().next().unwrap_or_default().trim();
                        let mut preview: String = first_line.chars().take(72).collect();
                        if first_line.chars().count() > 72 {
                            preview.push('…');
                        }
                        if preview.is_empty() && !entry.attachments.is_empty() {
                            preview = format!("{} attachment(s)", entry.attachments.len());
                        }
                        (entry.id, preview)
                    })
                    .collect();
                let count = entries.len();
                let mut strip = div()
                    .debug_selector(|| "prompt_queue_strip".to_string())
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .pb(px(6.0))
                    .child(
                        div()
                            .text_size(px(MockupTypeScale::HINT_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child(if count == 1 {
                                "1 prompt queued".to_string()
                            } else {
                                format!("{count} prompts queued")
                            }),
                    );
                for (id, preview) in entries {
                    let row_id = SharedString::from(format!("queued_row_{id}"));
                    let steer_id = SharedString::from(format!("queued_steer_{id}"));
                    let remove_id = SharedString::from(format!("queued_remove_{id}"));
                    strip = strip.child(
                        div()
                            .id(row_id)
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .py(px(1.0))
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(MockupTypeScale::HINT_SIZE))
                                    .text_color(theme.mockup_text_dim)
                                    .child("↳"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(MockupTypeScale::HINT_SIZE))
                                    .text_color(theme.mockup_text_muted)
                                    .child(preview),
                            )
                            .child(
                                div()
                                    .id(steer_id.clone())
                                    .debug_selector(move || steer_id.to_string())
                                    .tooltip(text_tooltip(
                                        "Send next — stops the current turn to run this",
                                    ))
                                    .cursor_pointer()
                                    .p(px(4.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .hover(|style| style.bg(theme.mockup_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.steer_queued_prompt(id, cx);
                                    }))
                                    .child(
                                        crate::ui::icon_svg("arrow-up", 11.0)
                                            .text_color(theme.mockup_text_dim),
                                    ),
                            )
                            .child(
                                div()
                                    .id(remove_id.clone())
                                    .debug_selector(move || remove_id.to_string())
                                    .tooltip(text_tooltip("Remove from queue"))
                                    .cursor_pointer()
                                    .p(px(4.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .hover(|style| style.bg(theme.mockup_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_queued_prompt(id, cx);
                                    }))
                                    .child(
                                        crate::ui::icon_svg("x", 10.0)
                                            .text_color(theme.mockup_text_dim),
                                    ),
                            ),
                    );
                }
                strip
            });

        // Input row: 16/20 text, the focus target and editor action surface.
        let input_row = div()
            .w_full()
            .text_size(px(16.0))
            .line_height(px(20.0))
            .text_color(theme.mockup_text)
            .key_context("Composer")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::on_insert_newline))
            .on_action(cx.listener(Self::on_backspace))
            .on_action(cx.listener(Self::on_delete))
            .on_action(cx.listener(Self::on_left))
            .on_action(cx.listener(Self::on_right))
            .on_action(cx.listener(Self::on_select_left))
            .on_action(cx.listener(Self::on_select_right))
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
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(ComposerElement {
                view: cx.entity(),
                placeholder,
            });

        let owner = cx.entity().entity_id();
        let attach = motion::ControlMotion::for_identity(owner, "composer_control", "attach");
        let mode_motion = motion::ControlMotion::for_identity(owner, "composer_control", "mode");
        let model = motion::ControlMotion::for_identity(owner, "composer_control", "model");
        let send = motion::ControlMotion::for_identity(owner, "composer_control", "send");
        let attach_values = attach.values(cx);
        let mode_values = mode_motion.values(cx);
        let model_values = model.values(cx);
        let send_values = send.values(cx);
        let send_background: Hsla = if running {
            theme.rose_fg().into()
        } else {
            rgb(0x2a2a2a).into()
        };

        // Toolbar (mockup gap 8): attach, model pill, spacer, send. Attach
        // returned in DX4 with a real file picker; Auto/mic stay out — they
        // still do nothing honest.
        let toolbar = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                motion::hover_feedback(
                    motion::press_feedback(
                        div()
                            .id("composer_attach")
                            .debug_selector(|| "composer_attach".into())
                            .tooltip(text_tooltip("Attach files")),
                        attach,
                        cx,
                    ),
                    attach,
                )
                .on_click(cx.listener(Self::open_file_picker))
                .child(mockup_icon_button_motion(
                    theme,
                    "attach",
                    16.0,
                    theme.mockup_text_muted,
                    None,
                    attach_values,
                )),
            )
            .when(!session || mode != SessionMode::Chat, |toolbar| {
                toolbar.child(
                    motion::hover_feedback(
                        motion::press_feedback(
                            div()
                                .id("composer_mode")
                                .debug_selector(|| "composer_mode".into())
                                .tooltip(text_tooltip("Session mode — click or Tab to cycle")),
                            mode_motion,
                            cx,
                        ),
                        mode_motion,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.active_turn_running() {
                            if this.session_mode == SessionMode::Chat {
                                this.set_session_mode(this.last_project_mode, cx);
                            } else {
                                this.set_session_mode(this.session_mode.next(), cx);
                            }
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .rounded(px(8.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .overflow_hidden()
                            .bg(mode_values.color(
                                gpui::rgba(0x00000000).into(),
                                theme.mockup_hover.into(),
                            ))
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(if mode == SessionMode::Chat {
                                theme.mockup_text_dim
                            } else {
                                theme.mockup_text
                            })
                            .child(if mode == SessionMode::Chat {
                                div()
                                    .whitespace_nowrap()
                                    .child(self.last_project_mode.label())
                            } else {
                                self.render_mode_label(theme, cx)
                            }),
                    ),
                )
            })
            .when(!session || mode == SessionMode::Chat, |toolbar| {
                let chat_active = mode == SessionMode::Chat;
                let chat_motion =
                    motion::ControlMotion::for_identity(owner, "composer_control", "chat");
                let chat_values = chat_motion.values(cx);
                toolbar.child(
                    motion::hover_feedback(
                        motion::press_feedback(
                            div()
                                .id("composer_chat_toggle")
                                .debug_selector(|| "composer_chat_toggle".into())
                                .tooltip(text_tooltip(if chat_active {
                                    "General chat (no project) — click to switch back to project mode"
                                } else {
                                    "Switch to projectless Chat mode"
                                })),
                            chat_motion,
                            cx,
                        ),
                        chat_motion,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.active_turn_running() && this.show_home {
                            this.toggle_chat_mode(cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .rounded(px(8.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .bg(if chat_active {
                                theme.mockup_seg_active.into()
                            } else {
                                chat_values.color(
                                    gpui::rgba(0x00000000).into(),
                                    theme.mockup_hover.into(),
                                )
                            })
                            .text_size(px(12.5))
                            .line_height(px(17.0))
                            .text_color(if chat_active {
                                theme.mockup_text
                            } else {
                                theme.mockup_text_dim
                            })
                            .child("Chat"),
                    ),
                )
            })
            .child(div().flex_1())
            .child({
                let pill_bounds = Rc::clone(&self.model_pill_bounds);
                let picker_open = matches!(&self.shell.active_modal, ActiveModal::ModelPicker(_));
                div()
                    .min_w_0()
                    .max_w(px(360.0))
                    .on_children_prepainted(move |children, _window, _cx| {
                        if let Some(&bounds) = children.first() {
                            pill_bounds.set(Some(bounds));
                        }
                    })
                    .child(
                        motion::hover_feedback(
                            motion::press_feedback(
                                div()
                                    .id("model_pill_button")
                                    .debug_selector(|| "model_pill_button".into())
                                    .tooltip(text_tooltip("Reasoning effort & model"))
                                    .min_w_0()
                                    .max_w(px(360.0)),
                                model,
                                cx,
                            ),
                            model,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_model_picker_effort(cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .min_w_0()
                                .max_w(px(360.0))
                                .rounded(px(8.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .border_1()
                                .border_color(if picker_open {
                                    theme.mockup_accent_border
                                } else {
                                    gpui::rgba(0x00000000).into()
                                })
                                .text_size(px(13.5))
                                .line_height(px(18.0))
                                .text_color(theme.mockup_text)
                                .bg(if picker_open {
                                    theme.mockup_pill.into()
                                } else {
                                    model_values
                                        .color(gpui::rgba(0x00000000).into(), theme.mockup_hover.into())
                                })
                                .child(render_model_brand_icon(
                                    &self.shell.composer.model_pill.provider_name,
                                    &self.shell.composer.model_pill.model_name,
                                    theme,
                                    14.0,
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .child(
                                            self.shell.composer.model_pill.clean_display_label(),
                                        ),
                                )
                                .when_some(
                                    self.shell.composer.model_pill.formatted_effort(),
                                    |row, effort| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .text_size(px(12.5))
                                                .text_color(if picker_open {
                                                    theme.accent_blue()
                                                } else {
                                                    theme.mockup_text_dim
                                                })
                                                .child(effort),
                                        )
                                    },
                                )
                                .child(mockup_pill_chevron()),
                        ),
                    )
            })
            .child(
                motion::hover_feedback(
                    motion::press_feedback(
                        div()
                            .id("composer_send")
                            .debug_selector(|| "composer_send".into()),
                        send,
                        cx,
                    ),
                    send,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.planning.clarification.is_some() {
                        this.submit_prompt(cx);
                    } else if this.active_turn_running() {
                        this.cancel_turn(cx);
                    } else {
                        this.submit_prompt(cx);
                    }
                }))
                .child(send_btn.render_with_background(
                    send_values.color(send_background, theme.mockup_pill_hover.into()),
                )),
            );

        let mut input_area = div().w_full().flex().flex_col();
        if let Some(chips) = attachment_chips {
            input_area = input_area.child(chips);
        }
        input_area = input_area.child(input_row);

        let mut column = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space(COMPOSER_COLUMN_GAP));
        if let Some(strip) = queued_strip {
            column = column.child(strip);
        }
        let column = column.child(input_area).child(toolbar);

        let accent = self.current_mode_glow_accent(theme, cx);
        let glow = glow_card_with_bloom(
            column,
            theme,
            motion::MotionSystem::is_reduced(cx),
            accent,
            self.composer_bloom_gen,
        );

        let slash_matches = matching_slash_commands(&self.content);
        let slash_popover = (!slash_matches.is_empty() && !running && !clarifying).then(|| {
            let selected = self.slash_selection();
            let mut popover = div()
                .id("composer_slash_commands_popover")
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .mb(px(8.0))
                .w(px(380.0))
                .max_w_full()
                .max_h(px(220.0))
                .overflow_y_scroll()
                .p_1()
                .rounded(px(crate::theme::RadiusTokens::PANEL))
                .bg(theme.mockup_surface_raised)
                .border_1()
                .border_color(theme.mockup_accent_border)
                .shadow(vec![BoxShadow {
                    color: gpui::rgba(0x00000066).into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                }])
                .debug_selector(|| "composer_slash_commands".into());
            for (index, command) in slash_matches.into_iter().enumerate() {
                let is_selected = index == selected;
                popover = popover.child(
                    div()
                        .id(SharedString::from(format!("slash_{}", command.name)))
                        .debug_selector(move || format!("slash_{}", command.name))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(8.0))
                        .bg(if is_selected {
                            theme.mockup_accent_chip_bg
                        } else {
                            gpui::rgba(0x00000000)
                        })
                        .hover(|this| this.bg(theme.mockup_hover))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.accept_slash_completion(command.name, window, cx);
                        }))
                        .child(
                            div()
                                .font_family(theme.font_mono()[0].clone())
                                .text_size(px(13.0))
                                .text_color(if is_selected {
                                    theme.accent_blue()
                                } else {
                                    theme.mockup_text
                                })
                                .child(command.name),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.mockup_text_dim)
                                .child(command.summary),
                        ),
                );
            }
            popover
        });

        let mention_entries = self.mention_entries();
        let mention_open = self.mention_query().is_some()
            && !running
            && !clarifying
            && (self.mention_scope.is_some() || !mention_entries.is_empty());
        let mention_reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "mention_popover_reveal",
            "composer",
        );
        if mention_open {
            mention_reveal.enter(window, cx);
        } else if motion::MotionSystem::has(&*cx, mention_reveal.spatial) {
            mention_reveal.remove(cx);
        }
        let mention_popover = mention_open.then(|| {
            let selected = if mention_entries.is_empty() {
                0
            } else {
                self.mention_selected.min(mention_entries.len() - 1)
            };
            let reveal_values = mention_reveal.values(cx);
            let mut popover = div()
                .id("composer_mention_files_popover")
                .absolute()
                .left_0()
                .bottom(relative(1.0))
                .mb(px(8.0 + motion::REVEAL_RISE * (1.0 - reveal_values.spatial.clamp(0.0, 1.0))))
                .opacity(reveal_values.opacity.clamp(0.0, 1.0))
                .w(px(480.0))
                .max_w_full()
                .max_h(px(320.0))
                .overflow_y_scroll()
                .track_scroll(&self.mention_scroll)
                .p_1()
                .rounded(px(crate::theme::RadiusTokens::PANEL))
                .bg(theme.mockup_surface_raised)
                .border_1()
                .border_color(theme.mockup_border_strong)
                .shadow(vec![BoxShadow {
                    color: gpui::rgba(0x00000066).into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                }])
                .debug_selector(|| "composer_mention_files".into());

            let mut popover_children = 0usize;
            if let Some(scope) = self.mention_scope {
                let scope_label = match scope {
                    MentionScope::Files => "Files",
                    MentionScope::Directories => "Directories",
                    MentionScope::Conversations => "Conversation",
                };
                popover = popover.child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .border_b_1()
                        .border_color(theme.mockup_border)
                        .child(
                            div()
                                .id("mention_scope_back")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .text_size(px(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .hover(|s| s.bg(theme.mockup_hover).text_color(theme.mockup_text))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mention_scope = None;
                                    this.mention_selected = 0;
                                    cx.notify();
                                }))
                                .child("‹ Browse"),
                        )
                        .child(
                            div()
                                .text_size(px(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child("/"),
                        )
                        .child(
                            div()
                                .text_size(px(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_bright)
                                .child(scope_label),
                        ),
                );
                popover_children += 1;
            }

            if mention_entries.is_empty() {
                popover = popover.child(
                    div()
                        .w_full()
                        .px(px(12.0))
                        .py(px(14.0))
                        .text_size(px(12.5))
                        .text_color(theme.mockup_text_dim)
                        .child("No matching items"),
                );
            } else {
                let mut last_section: Option<&'static str> = None;
                let mut mention_child_indices = Vec::new();
                for (index, entry) in mention_entries.into_iter().enumerate() {
                    if self.mention_scope.is_none() && last_section != Some(entry.section) {
                        last_section = Some(entry.section);
                        popover = popover.child(
                            div()
                                .w_full()
                                .px(px(10.0))
                                .pt(px(6.0))
                                .pb(px(3.0))
                                .text_size(px(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child(entry.section),
                        );
                        popover_children += 1;
                    }
                    let is_selected = index == selected;
                    mention_child_indices.push(popover_children);
                    let row_id = SharedString::from(format!("mention_{index}"));
                    popover = popover.child(
                        div()
                            .id(row_id)
                            .debug_selector(move || format!("mention_row_{index}"))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(crate::theme::RadiusTokens::ROW))
                            .bg(if is_selected {
                                theme.mockup_row_hover
                            } else {
                                gpui::rgba(0x00000000)
                            })
                            .hover(|this| this.bg(theme.mockup_hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.mention_selected = index;
                                this.accept_mention(window, cx);
                            }))
                            .child(if let Some((logo_id, logo_category)) = &entry.logo {
                                crate::ui::modals::extensions::render_logo_badge(
                                    theme,
                                    None,
                                    None,
                                    logo_id,
                                    logo_category,
                                    16.0,
                                    false,
                                )
                            } else {
                                div()
                                    .size(px(16.0))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        crate::ui::icon_svg(entry.icon, 14.0)
                                            .text_color(theme.mockup_text_dim),
                                    )
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(13.0))
                                    .text_color(theme.mockup_text_bright)
                                    .child(entry.label),
                            )
                            .when(!entry.detail.is_empty(), |row| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.0))
                                        .text_color(theme.mockup_text_dim)
                                        .child(entry.detail),
                                )
                            }),
                    );
                }
                self.mention_child_indices = mention_child_indices;
            }
            popover
        });

        // The context bar only appears once the runtime has reported real
        // usage for this session; before the first turn it would show a
        // fabricated "0% full".
        let clarification_card = clarification.as_ref().map(|state| {
            let weak = cx.entity().downgrade();
            let choose_weak = weak.clone();
            let skip_weak = weak;
            let handlers = ClarificationHandlers {
                choose: Some(Rc::new(move |option, _, _, cx| {
                    choose_weak
                        .update(cx, |this, cx| {
                            this.submit_clarification_choice(option.to_string(), cx)
                        })
                        .ok();
                })),
                skip: Some(Rc::new(move |_, _, cx| {
                    skip_weak
                        .update(cx, |this, cx| this.skip_clarification(cx))
                        .ok();
                })),
            };
            state.render(theme, &handlers)
        });
        let mut composer_card = div().relative().w_full().child(glow);
        if let Some(popover) = slash_popover {
            composer_card = composer_card.child(popover);
        }
        if let Some(popover) = mention_popover {
            composer_card = composer_card.child(popover);
        }
        let composer = if session {
            div()
                .w_full()
                .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH + 2.0 * crate::ui::feed::FEED_GUTTER))
                .min_w_0()
                .flex_none()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(20.0))
                .pb(px(26.0))
                .px(px(crate::ui::feed::FEED_GUTTER))
                .gap(px(10.0))
                .when(self.shell.composer.token_gauge.current_tokens > 0, |c| {
                    c.child(context_bar(
                        self.shell.composer.token_gauge.fraction(),
                        self.shell.composer.token_gauge.threshold(),
                        theme,
                    ))
                })
                .when_some(
                    {
                        let weak = cx.entity().downgrade();
                        let on_toggle: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
                            Rc::new(move |_, _, cx| {
                                weak.update(cx, |this, cx| {
                                    this.todos_expanded = !this.todos_expanded;
                                    cx.notify();
                                })
                                .ok();
                            });
                        let reveal = motion::RevealMotion::for_identity(
                            cx.entity().entity_id(),
                            "todo_stack_reveal",
                            "composer_todos",
                        );
                        render_todo_stack_collapsible(
                            &self.planning.todos,
                            self.todos_expanded,
                            theme,
                            Some(on_toggle),
                            Some((reveal, cx)),
                        )
                    },
                    |c, stack| c.child(stack),
                )
                .when_some(clarification_card, |c, card| c.child(card))
                .child(composer_card)
        } else {
            composer_card
        };
        composer
    }

    fn render_main_pane(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let workspace_bounds = Rc::clone(&self.home_workspace_bounds);
        let pane = self.render_main_pane_inner(theme, window, cx, true);
        let mut frame = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    workspace_bounds.set(Some(bounds));
                }
            })
            .child(pane);
        if self.find.is_open() {
            let weak = cx.entity().downgrade();
            let on_find_action: FindHandler = Rc::new(move |action, _, _, cx| {
                weak.update(cx, |this, cx| this.handle_find_action(action, cx))
                    .ok();
            });
            frame = frame.child(self.find.render_bar(theme, on_find_action));
        }
        if let Some(minimap) = self.render_turn_minimap(theme, window, cx) {
            frame = frame.child(minimap);
        }
        frame
    }

    fn collect_turn_minimap(&self) -> Vec<(usize, String, String)> {
        let messages = &self.shell.feed.messages;
        let mut turns = Vec::new();
        for (ix, item) in messages.iter().enumerate() {
            let MessageItem::User(user) = item.as_ref() else {
                continue;
            };
            let user_preview = truncate_minimap_text(&user.content, 200);
            let mut assistant_preview = String::new();
            for next in messages.iter().skip(ix + 1) {
                match next.as_ref() {
                    MessageItem::User(_) => break,
                    MessageItem::Assistant(asst) if !asst.content.trim().is_empty() => {
                        assistant_preview = truncate_minimap_text(&asst.content, 300);
                        break;
                    }
                    _ => {}
                }
            }
            turns.push((ix, user_preview, assistant_preview));
        }
        turns
    }

    fn render_turn_minimap(
        &self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let turns = self.collect_turn_minimap();
        if turns.is_empty() {
            return None;
        }
        let reduced = motion::MotionSystem::is_reduced(cx);
        let hovered = self.hovered_turn_ix.filter(|&ix| ix < turns.len());
        let preview_reveal = motion::RevealMotion::for_identity(
            cx.entity().entity_id(),
            "turn_preview_reveal",
            "minimap",
        );
        if hovered.is_some() {
            preview_reveal.enter(window, cx);
        } else if motion::MotionSystem::has(&*cx, preview_reveal.spatial) {
            preview_reveal.exit(window, cx);
        }
        let preview_values = preview_reveal.values(cx);

        let turn_count = turns.len();
        let rail_bounds_capture = Rc::clone(&self.turn_rail_bounds);
        let rail_bounds_move = Rc::clone(&self.turn_rail_bounds);
        let mut rail = div()
            .id("turn_minimap_rail")
            .debug_selector(|| "turn_minimap_rail".to_string())
            .flex()
            .flex_col()
            .items_end()
            .py(px(6.0))
            .px(px(4.0))
            .cursor_pointer()
            .on_hover(cx.listener(|this, is_hovered: &bool, _window, cx| {
                if !*is_hovered && this.hovered_turn_ix.is_some() {
                    this.hovered_turn_ix = None;
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _window, cx| {
                if let Some(bounds) = rail_bounds_move.get() {
                    let top_pad = 6.0_f32;
                    let h: f32 = f32::from(bounds.size.height) - top_pad * 2.0;
                    if h > 0.0 && turn_count > 0 {
                        let rel_y: f32 = f32::from(event.position.y - bounds.origin.y) - top_pad;
                        let t = (rel_y / h).clamp(0.0, 0.9999);
                        let ix = ((t * turn_count as f32) as usize).min(turn_count - 1);
                        if this.hovered_turn_ix != Some(ix) {
                            this.hovered_turn_ix = Some(ix);
                            this.last_hovered_turn_ix = Some(ix);
                            cx.notify();
                        }
                    }
                }
            }));

        for (i, (feed_index, _, _)) in turns.iter().enumerate() {
            let dist = hovered.map(|h| i.abs_diff(h));
            let target_w = match dist {
                Some(0) => 18.0_f32,
                Some(1) => 13.0_f32,
                Some(2) => 9.0_f32,
                _ => 6.0_f32,
            };
            let key = motion::SpringKey {
                owner: cx.entity_id(),
                name: "turn_tick",
                slot: i as u64,
            };
            if reduced || !motion::MotionSystem::has(&*cx, key) {
                motion::MotionSystem::snap(window, cx, key, target_w, motion::SNAPPY);
            } else {
                motion::MotionSystem::set_target(window, cx, key, target_w, motion::SNAPPY);
            }
            let tick_w = motion::MotionSystem::value_or(cx, key, target_w).clamp(4.0, 20.0);
            let is_active = dist == Some(0);
            let is_near = matches!(dist, Some(1 | 2));
            let feed_index = *feed_index;
            let row_id = SharedString::from(format!("turn_tick_{i}"));

            rail = rail.child(
                div()
                    .id(row_id)
                    .debug_selector(move || format!("turn_tick_{i}"))
                    .h(px(11.0))
                    .w(px(22.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .on_click(cx.listener(move |this, _, _window, cx| {
                        this.feed_list.scroll_to_reveal_item(feed_index);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .h(px(2.0))
                            .w(px(tick_w))
                            .rounded_full()
                            .bg(if is_active {
                                theme.mockup_text_bright
                            } else if is_near {
                                theme.mockup_text_muted
                            } else {
                                theme.mockup_text_dim
                            }),
                    ),
            );
        }

        let rail_zone = div()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    rail_bounds_capture.set(Some(bounds));
                }
            })
            .child(rail);

        let mut container = div()
            .debug_selector(|| "turn_minimap_container".to_string())
            .absolute()
            .right(px(8.0))
            .top(px(64.0))
            .bottom(px(140.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(10.0));

        if preview_values.is_visible() {
            if let Some(preview_ix) = hovered.or(self.last_hovered_turn_ix) {
                if let Some((_, user_preview, assistant_preview)) = turns.get(preview_ix) {
                    let slide = if reduced {
                        0.0
                    } else {
                        (1.0 - preview_values.spatial.clamp(0.0, 1.0)) * 8.0
                    };
                    let mut card = div()
                        .debug_selector(|| "turn_minimap_preview".to_string())
                        .w(px(300.0))
                        .max_h(px(320.0))
                        .overflow_hidden()
                        .p(px(14.0))
                        .mr(px(slide))
                        .opacity(preview_values.opacity.clamp(0.0, 1.0))
                        .rounded(px(crate::theme::RadiusTokens::PANEL))
                        .bg(theme.mockup_surface_raised)
                        .border_1()
                        .border_color(theme.mockup_border_strong)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .child(user_preview.clone()),
                        );
                    if !assistant_preview.is_empty() {
                        card = card.child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(theme.mockup_text_dim)
                                .child(assistant_preview.clone()),
                        );
                    }
                    container = container.child(card);
                }
            }
        }

        Some(container.child(rail_zone))
    }

    fn render_main_pane_inner(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
        include_composer: bool,
    ) -> Div {
        // Structural changes remeasure the list. While a turn appends, streams, or finishes
        // within the same session, splice only the affected tail range so prior row heights stay cached.
        let item_count = self.shell.feed.len();
        let feed_revision = self.shell.feed.revision();
        let streaming_row = self.shell.feed.streaming_row_index();
        // The find bar stores feed row indices; live mutations (streamed
        // deltas, placeholder removal) would otherwise leave it pointing at
        // rows that no longer hold the match.
        if self.find.is_open() && self.find_feed_revision != feed_revision {
            self.find.recompute_preserving_active(&self.shell.feed.messages);
            self.find_feed_revision = feed_revision;
        }
        let same_session = self.feed_synced_session_id == self.shell.active_session_id;
        if !same_session {
            self.feed_list.reset(item_count);
            self.feed_synced_session_id = self.shell.active_session_id.clone();
            self.feed_synced_count = item_count;
            self.feed_synced_revision = feed_revision;
            self.feed_pending_splice_row = None;
        } else if item_count != self.feed_synced_count {
            self.feed_pending_splice_row = None;
            let saved_top = self.feed_list.logical_scroll_top();
            if self.feed_synced_count > 0
                && item_count > self.feed_synced_count
                && feed_revision > self.feed_synced_revision
            {
                let start = self
                    .feed_synced_streaming_row
                    .unwrap_or(self.feed_synced_count)
                    .min(self.feed_synced_count);
                self.feed_list
                    .splice(start..self.feed_synced_count, item_count - start);
                if saved_top.item_ix < item_count {
                    self.feed_list.scroll_to(saved_top);
                }
            } else {
                self.feed_list.reset(item_count);
            }
            self.feed_synced_count = item_count;
            self.feed_synced_revision = feed_revision;
        } else if feed_revision != self.feed_synced_revision {
            let edited_row = self.feed_pending_splice_row.take();
            if let Some(index) = edited_row.filter(|&ix| ix < item_count) {
                let saved_top = self.feed_list.logical_scroll_top();
                self.feed_list.splice(index..index + 1, 1);
                if saved_top.item_ix < item_count {
                    self.feed_list.scroll_to(saved_top);
                }
            } else if let Some(index) = streaming_row.or(self.feed_synced_streaming_row) {
                if index < item_count {
                    let saved_top = self.feed_list.logical_scroll_top();
                    self.feed_list.splice(index..index + 1, 1);
                    if saved_top.item_ix < item_count {
                        self.feed_list.scroll_to(saved_top);
                    }
                } else {
                    self.feed_list.reset(item_count);
                }
            } else {
                self.feed_list.reset(item_count);
            }
            self.feed_synced_revision = feed_revision;
        }
        self.feed_synced_streaming_row = streaming_row;
        let view_entity = cx.entity().clone();
        let weak = view_entity.downgrade();
        let item_at: Rc<dyn Fn(usize, &App) -> Option<Rc<MessageItem>>> =
            Rc::new(move |ix, cx| view_entity.read(cx).shell.feed.messages.get(ix).cloned());
        let handler_weak = weak.clone();
        let plan_weak = weak;
        let handler_cache = self.action_bar_handlers.clone();
        let handlers_for: Rc<dyn Fn(&str, &App) -> ActionBarHandlers> = Rc::new(move |id, _| {
            let mut cache = handler_cache.borrow_mut();
            if let Some(existing) = cache.get(id) {
                return existing.clone();
            }
            // Message ids are unique per turn, so the memo is bounded rather
            // than tracked against feed lifetime.
            if cache.len() >= ACTION_BAR_HANDLER_CACHE_CAP {
                cache.clear();
            }
            let handlers = ChatView::action_bar_handlers_for(handler_weak.clone(), id);
            cache.insert(id.to_string(), handlers.clone());
            handlers
        });
        let plan_handler: PlanActionHandler = Rc::new(move |path, action, _, window, cx| {
            plan_weak
                .update(cx, |this, cx| {
                    this.handle_plan_action(path, action, window, cx)
                })
                .ok();
        });
        let starter_weak = cx.entity().downgrade();
        let add_proj_weak = starter_weak.clone();
        self.shell.feed.empty_context = crate::ui::EmptyStateContext {
            has_project: self.shell.sidebar.has_active_project,
            project_name: self.shell.sidebar.workspace_name.clone(),
            git_branch: self.shell.sidebar.git_branch.clone(),
            diff_stats: self.git_diff_stats,
        };
        let empty_actions = crate::ui::EmptyStateActions {
            on_starter_prompt: Some(Rc::new(move |prompt, _, window, cx| {
                starter_weak
                    .update(cx, |this, cx| {
                        this.set_editor_content(prompt, cx);
                        this.sync_draft(false, cx);
                        this.focus_handle.focus(window);
                        cx.notify();
                    })
                    .ok();
            })),
            on_add_project: Some(Rc::new(move |_, _, cx| {
                add_proj_weak
                    .update(cx, |this, cx| this.add_project_via_picker(cx))
                    .ok();
            })),
        };
        let motion_owner = cx.entity().entity_id();
        let feed = self.shell.feed.render_scrolled_lazy_with_empty(
            theme,
            &self.feed_list,
            item_at,
            handlers_for,
            self.action_token_count(),
            cx,
            motion_owner,
            &self.approval_visuals,
            Some(plan_handler),
            &empty_actions,
        );
        let incoming_values = self
            .session_incoming_motion
            .map(|motion| motion.values(&*cx))
            .unwrap_or(motion::RevealValues {
                spatial: 1.0,
                opacity: 1.0,
                measured_height: None,
            });
        let mut layer = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden();
        layer = layer.child(
            incoming_values.apply(feed.debug_selector(|| "session_feed_incoming".to_string())),
        );
        if let Some(outgoing) = self.outgoing_session_feed.as_mut() {
            let outgoing_values = self
                .session_outgoing_motion
                .expect("outgoing feed has a motion layer")
                .values(&*cx);
            let outgoing_feed = outgoing.render_scrolled(
                theme,
                &self.outgoing_feed_list,
                HashMap::new(),
                None,
                cx,
                motion_owner,
                &HashMap::new(),
                None,
            );
            let rise = motion::REVEAL_RISE * (1.0 - outgoing_values.spatial);
            layer = layer.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(rise))
                    .bottom_0()
                    .opacity(outgoing_values.opacity.clamp(0.0, 1.0))
                    .child(
                        outgoing_feed.debug_selector(|| "session_feed_outgoing".to_string()),
                    ),
            );
        }
        if self
            .feed_scrolled_up
            .load(std::sync::atomic::Ordering::Relaxed)
            && !self.shell.feed.is_empty()
        {
            layer = layer.child(
                div()
                    .absolute()
                    .bottom(px(10.0))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("feed_jump_to_latest")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded_full()
                            .bg(theme.mockup_surface_raised)
                            .border_1()
                            .border_color(theme.mockup_border_strong)
                            .shadow_md()
                            .text_size(px(12.0))
                            .text_color(theme.mockup_text)
                            .hover(|s| s.bg(theme.mockup_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_jump_to_latest(window, cx);
                            }))
                            .child(crate::ui::icon_svg("chevron-down", 12.0).text_color(theme.accent_blue))
                            .child("Jump to latest"),
                    ),
            );
        }
        let feed = layer;

        div()
            .debug_selector(|| "session_main_pane".to_string())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.mockup_canvas)
            .children(self.render_team_session_header(theme, cx))
            .children(self.render_update_banner(theme, cx))
            .child(feed)
            .child({
                let session_bounds = Rc::clone(&self.session_composer_bounds);
                let placeholder_h: f32 = self
                    .transition_session_height
                    .get()
                    .or_else(|| {
                        self.session_composer_bounds
                            .get()
                            .map(|b| b.size.height.into())
                    })
                    .or_else(|| {
                        self.home_composer_bounds
                            .get()
                            .map(|b| f32::from(b.size.height) + 46.0)
                    })
                    .unwrap_or(162.0);
                if include_composer {
                    div()
                        .w_full()
                        .flex_none()
                        .flex()
                        .justify_center()
                        .on_children_prepainted(move |children, _window, _cx| {
                            if let Some(&bounds) = children.first() {
                                session_bounds.set(Some(bounds));
                            }
                        })
                        .child(self.render_composer(theme, window, cx, ComposerVariant::Session))
                } else {
                    div()
                        .w_full()
                        .flex_none()
                        .h(px(placeholder_h))
                }
            })
    }

    fn render_home_transition_stage(
        &mut self,
        dir: HomeTransitionDir,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let reduced = motion::MotionSystem::is_reduced(cx);
        let glide_p = motion::MotionSystem::value_or(
            &*cx,
            Self::home_glide_key(cx),
            if dir == HomeTransitionDir::ToChat { 1.0 } else { 0.0 },
        )
        .clamp(0.0, 1.0);
        let chrome_p =
            motion::MotionSystem::value_or(&*cx, Self::home_chrome_key(cx), 1.0).clamp(0.0, 1.0);

        let ws_origin_y: f32 = self
            .home_workspace_bounds
            .get()
            .map(|b| b.origin.y.into())
            .unwrap_or(0.0);
        let ws_h: f32 = self
            .home_workspace_bounds
            .get()
            .map(|b| b.size.height.into())
            .unwrap_or(720.0);
        let home_glow_h: f32 = self
            .home_composer_bounds
            .get()
            .map(|b| b.size.height.into())
            .unwrap_or(116.0);
        let session_comp_h: f32 = if dir == HomeTransitionDir::ToChat {
            self.transition_session_height
                .get()
                .unwrap_or(home_glow_h + 46.0)
        } else {
            self.session_composer_bounds
                .get()
                .map(|b| b.size.height.into())
                .unwrap_or(home_glow_h + 46.0)
        };
        let home_y: f32 = self
            .home_composer_bounds
            .get()
            .map(|b| f32::from(b.origin.y) - ws_origin_y)
            .unwrap_or(((ws_h - home_glow_h) * 0.44).max(0.0));
        let dock_y: f32 = if dir == HomeTransitionDir::ToChat {
            (ws_h - session_comp_h).max(0.0)
        } else {
            self.session_composer_bounds
                .get()
                .map(|b| f32::from(b.origin.y) - ws_origin_y)
                .unwrap_or((ws_h - session_comp_h).max(0.0))
        };

        let (start_y, end_y) = if dir == HomeTransitionDir::ToChat {
            // Session variant includes `pt(20.0)` above the composer card, so start 20px higher
            // at `glide_p = 0.0` to align the card top with `home_y`.
            (home_y - 20.0, dock_y)
        } else {
            // Home variant renders the card directly without `pt(20.0)`, so start at
            // `dock_y + 20.0` when leaving Session.
            (home_y, dock_y + 20.0)
        };
        let composer_y = if reduced {
            if dir == HomeTransitionDir::ToChat {
                end_y
            } else {
                start_y
            }
        } else {
            start_y + (end_y - start_y) * glide_p
        };

        let (
            home_logo_opacity,
            home_logo_offset_y,
            home_continue_opacity,
            home_continue_offset_y,
            dock_opacity,
            feed_opacity,
            feed_offset_y,
        ) = match dir {
            HomeTransitionDir::ToChat => {
                let feed_t = if reduced {
                    chrome_p
                } else {
                    ((glide_p - 0.35) / 0.65).clamp(0.0, 1.0)
                };
                (
                    1.0 - chrome_p,
                    if reduced { 0.0 } else { -14.0 * chrome_p },
                    1.0 - chrome_p,
                    if reduced { 0.0 } else { 10.0 * chrome_p },
                    (1.0 - chrome_p * 1.4).clamp(0.0, 1.0),
                    feed_t,
                    if reduced { 0.0 } else { (1.0 - feed_t) * 14.0 },
                )
            }
            HomeTransitionDir::ToHome => {
                let home_t = if reduced {
                    chrome_p
                } else {
                    ((1.0 - glide_p - 0.35) / 0.65).clamp(0.0, 1.0)
                };
                (
                    home_t,
                    if reduced { 0.0 } else { (1.0 - home_t) * 8.0 },
                    home_t,
                    if reduced { 0.0 } else { (1.0 - home_t) * 6.0 },
                    home_t,
                    (1.0 - chrome_p).clamp(0.0, 1.0),
                    0.0,
                )
            }
        };

        let home_layer = self
            .render_home_inner(
                theme,
                window,
                cx,
                false,
                home_logo_opacity,
                home_logo_offset_y,
                home_continue_opacity,
                home_continue_offset_y,
                dock_opacity,
            )
            .bg(gpui::transparent_black());
        let feed_layer = self
            .render_main_pane_inner(theme, window, cx, false)
            .bg(gpui::transparent_black());

        let variant = if dir == HomeTransitionDir::ToChat {
            ComposerVariant::Session
        } else {
            ComposerVariant::Home
        };
        let shared_composer = self.render_composer(theme, window, cx, variant);
        let shared_composer_slot = if variant == ComposerVariant::Home {
            div()
                .w_full()
                .max_w(px(
                    crate::ui::feed::FEED_COLUMN_WIDTH + 2.0 * crate::ui::feed::FEED_GUTTER,
                ))
                .min_w_0()
                .px(px(crate::ui::feed::FEED_GUTTER))
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                        .min_w_0()
                        .child(shared_composer),
                )
        } else {
            let transition_h = Rc::clone(&self.transition_session_height);
            div()
                .w_full()
                .flex()
                .justify_center()
                .on_children_prepainted(move |children, _window, _cx| {
                    if let Some(&bounds) = children.first() {
                        transition_h.set(Some(bounds.size.height.into()));
                    }
                })
                .child(shared_composer)
        };

        let mut stage = div()
            .debug_selector(|| "home_transition_stage".to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(theme.mockup_canvas);

        if home_logo_opacity > 0.01 || home_continue_opacity > 0.01 {
            stage = stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(home_layer),
            );
        }
        if feed_opacity > 0.01 {
            stage = stage.child(
                div()
                    .absolute()
                    .inset_0()
                    .pt(px(feed_offset_y))
                    .opacity(feed_opacity)
                    .flex()
                    .flex_col()
                    .child(feed_layer),
            );
        }
        stage.child(
            div()
                .absolute()
                .top(px(composer_y))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(shared_composer_slot),
        )
    }

    fn render_nav_cluster(
        &self,
        theme: &HermesTheme,
        toggle_id: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let can_back = self.can_go_back();
        let can_forward = self.can_go_forward();
        let sidebar_toggle = div()
            .id(toggle_id)
            .debug_selector(move || toggle_id.to_string())
            .cursor_pointer()
            .tooltip(text_tooltip("Toggle sidebar (\u{2318}B)"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toggle_sidebar_and_save(cx);
            }))
            .child(mockup_icon_button(
                theme,
                "sidebar",
                crate::ui::shell::HEADER_ICON,
                theme.mockup_text_muted,
                None,
            ));

        let mut back_btn = div()
            .id("nav_back")
            .debug_selector(|| "nav_back".to_string())
            .tooltip(text_tooltip("Back"))
            .child(mockup_icon_button(
                theme,
                "arrow-left",
                crate::ui::shell::HEADER_ICON,
                if can_back {
                    theme.mockup_text_muted
                } else {
                    theme.mockup_text_dim
                },
                None,
            ));
        if can_back {
            back_btn = back_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.navigate_back(cx)));
        } else {
            back_btn = back_btn.opacity(0.4);
        }

        let mut forward_btn = div()
            .id("nav_forward")
            .debug_selector(|| "nav_forward".to_string())
            .tooltip(text_tooltip("Forward"))
            .child(mockup_icon_button(
                theme,
                "arrow-right",
                crate::ui::shell::HEADER_ICON,
                if can_forward {
                    theme.mockup_text_muted
                } else {
                    theme.mockup_text_dim
                },
                None,
            ));
        if can_forward {
            forward_btn = forward_btn
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.navigate_forward(cx)));
        } else {
            forward_btn = forward_btn.opacity(0.4);
        }

        div()
            .h_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(sidebar_toggle)
            .child(back_btn)
            .child(forward_btn)
    }

    fn render_sidebar_titlebar_cap(
        &self,
        theme: &HermesTheme,
        visible_sidebar: f32,
        sidebar_alpha: f32,
    ) -> Div {
        div()
            .debug_selector(|| "titlebar_sidebar_cap".to_string())
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(px(visible_sidebar))
            .opacity(sidebar_alpha)
            .bg(theme.mockup_sidebar)
            .border_r_1()
            .border_color(theme.mockup_border)
    }

    fn render_window_titlebar(
        &self,
        theme: &HermesTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let sidebar_width = self.effective_sidebar_width(window);
        let (sidebar_width_key, sidebar_opacity) = self.sidebar_motion_keys(cx);
        let sidebar_progress = motion::MotionSystem::value(cx, sidebar_width_key).clamp(0.0, 1.0);
        let sidebar_alpha = motion::MotionSystem::value(cx, sidebar_opacity).clamp(0.0, 1.0);
        let show_sidebar_cap =
            !self.shell.sidebar_collapsed || sidebar_progress > 0.0 || sidebar_alpha > 0.0;
        let visible_sidebar = sidebar_width * sidebar_progress;

        if self.show_home {
            let search_button = div()
                .id("home_search_button")
                .debug_selector(|| "home_search_button".to_string())
                .tooltip(text_tooltip("Command palette (\u{2318}K)"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.on_toggle_palette(&shortcuts::ToggleCommandPalette, window, cx);
                }))
                .child(mockup_icon_button(
                    theme,
                    "search",
                    home::TOP_BAR_ICON_SIZE,
                    theme.mockup_text_muted,
                    None,
                ));
            let bell_button = div()
                .id("home_bell_button")
                .debug_selector(|| "home_bell_button".to_string())
                .tooltip(text_tooltip("Pending approvals & notifications"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_first_pending_approval(cx);
                }))
                .child(mockup_icon_button(
                    theme,
                    "bell",
                    home::TOP_BAR_ICON_SIZE,
                    theme.mockup_text_muted,
                    None,
                ));
            let settings_button = div()
                .id("home_settings_button")
                .debug_selector(|| "home_settings_button".to_string())
                .tooltip(text_tooltip("Settings (\u{2318},)"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.on_open_settings(&shortcuts::OpenSettings, window, cx);
                }))
                .child(mockup_icon_button(
                    theme,
                    "settings",
                    home::TOP_BAR_ICON_SIZE,
                    theme.mockup_text_muted,
                    None,
                ));
            let bell_dot = if self.shell.sidebar.pending_approvals > 0 {
                let dot = div()
                    .absolute()
                    .top(px(6.0))
                    .right(px(7.0))
                    .size(px(home::CONTINUE_DOT_SIZE))
                    .rounded_full()
                    .bg(theme.accent_blue);
                if motion::MotionSystem::is_reduced(cx) {
                    dot.into_any_element()
                } else {
                    dot.with_animation(
                        "home_bell_pl",
                        Animation::new(motion::PULSE_PERIOD).repeat(),
                        |el, phase| {
                            let elapsed = std::time::Duration::from_secs_f32(
                                phase * motion::PULSE_PERIOD.as_secs_f32(),
                            );
                            el.opacity(motion::pulse_opacity(elapsed))
                        },
                    )
                    .into_any_element()
                }
            } else {
                div().into_any_element()
            };

            return div()
                .debug_selector(|| "home_top_bar".to_string())
                .relative()
                .w_full()
                .h(px(home::TOP_BAR_HEIGHT))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pr(px(home::TOP_BAR_PADDING_X))
                .when(show_sidebar_cap, |bar| {
                    bar.child(self.render_sidebar_titlebar_cap(
                        theme,
                        visible_sidebar,
                        sidebar_alpha,
                    ))
                })
                .child(
                    div()
                        .h_full()
                        .flex_none()
                        .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                            left.min_w(px(visible_sidebar))
                        })
                        .flex()
                        .flex_row()
                        .items_center()
                        .child(
                            platform::titlebar_drag_region("home_traffic_gutter")
                                .w(px(crate::ui::shell::TRAFFIC_LIGHT_GUTTER))
                                .flex_none(),
                        )
                        .child(self.render_nav_cluster(theme, "home_sidebar_toggle", cx))
                        .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                            left.child(
                                platform::titlebar_drag_region("home_sidebar_cap_drag")
                                    .flex_1()
                                    .min_w_0(),
                            )
                        }),
                )
                .child(self.render_tab_strip(theme, "home_top_bar_drag", cx))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(search_button)
                        .child(div().relative().child(bell_button).child(bell_dot))
                        .child(settings_button),
                );
        }

        div()
            .debug_selector(|| "session_header".to_string())
            .relative()
            .w_full()
            .h(px(crate::ui::shell::HEADER_HEIGHT))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .when(show_sidebar_cap, |bar| {
                bar.child(self.render_sidebar_titlebar_cap(theme, visible_sidebar, sidebar_alpha))
            })
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                        left.min_w(px(visible_sidebar))
                    })
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        platform::titlebar_drag_region("header_traffic_gutter")
                            .w(px(crate::ui::shell::TRAFFIC_LIGHT_GUTTER))
                            .flex_none(),
                    )
                    .child(self.render_nav_cluster(theme, "header_toggle", cx))
                    .when(show_sidebar_cap && visible_sidebar > 0.0, |left| {
                        left.child(
                            platform::titlebar_drag_region("header_sidebar_cap_drag")
                                .flex_1()
                                .min_w_0(),
                        )
                    }),
            )
            .child(
                platform::titlebar_drag_region("header_left_drag_gutter")
                    .w(px(12.0))
                    .flex_none(),
            )
            .child(self.render_tab_strip(theme, "header_drag_region", cx))
            .child(
                div()
                    .w(px(crate::ui::shell::HEADER_ACTIONS_WIDTH))
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .pr(px(crate::ui::shell::HEADER_PADDING_X))
                    .child({
                        let bell_count = self.notification_count();
                        div()
                            .id("header_bell")
                            .debug_selector(|| "header_bell".to_string())
                            .relative()
                            .cursor_pointer()
                            .tooltip(text_tooltip("Pending approvals & notifications"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.pending_approval_count() > 0 {
                                    this.open_first_pending_approval(cx);
                                } else {
                                    this.open_account_modal(cx);
                                }
                            }))
                            .child(mockup_icon_button(
                                theme,
                                "bell",
                                crate::ui::shell::HEADER_ICON,
                                theme.mockup_text_muted,
                                None,
                            ))
                            .when(bell_count > 0, |c| {
                                c.child(
                                    div()
                                        .absolute()
                                        .top(px(-3.0))
                                        .right(px(-3.0))
                                        .min_w(px(14.0))
                                        .h(px(14.0))
                                        .px(px(3.0))
                                        .rounded_full()
                                        .bg(theme.accent_blue)
                                        .text_color(theme.mockup_body)
                                        .text_size(px(9.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(SharedString::from(bell_count.to_string())),
                                )
                            })
                    })
                    .child(
                        div()
                            .id("header_more")
                            .debug_selector(|| "header_more".to_string())
                            .cursor_pointer()
                            .tooltip(text_tooltip("Settings (\u{2318},)"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.on_open_settings(&shortcuts::OpenSettings, window, cx);
                            }))
                            .child(mockup_icon_button(
                                theme,
                                "settings",
                                crate::ui::shell::HEADER_ICON,
                                theme.mockup_text_muted,
                                None,
                            )),
                    )
                    .child(
                        div()
                            .id("header_right_sidebar_toggle")
                            .debug_selector(|| "header_right_sidebar_toggle".to_string())
                            .cursor_pointer()
                            .tooltip(text_tooltip(if self.is_right_sidebar_visible() {
                                "Hide context sidebar (\u{21e7}\u{2318}B)"
                            } else {
                                "Show context sidebar (\u{21e7}\u{2318}B)"
                            }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_right_sidebar_and_save(cx);
                            }))
                            .child(mockup_icon_button(
                                theme,
                                "sidebar-right",
                                crate::ui::shell::HEADER_ICON,
                                if self.is_right_sidebar_visible() {
                                    theme.mockup_text
                                } else {
                                    theme.mockup_text_muted
                                },
                                None,
                            )),
                    ),
            )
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
                                    response.extensions.iter().any(|extension| &extension.id == id)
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
                            view.extensions_target_mut().apply_skills(skills_resp.skills);
                        }
                        if let Ok(tools) = tools_res {
                            view.extensions_target_mut().apply_tools(tools);
                        }
                    }
                    Err(error) => {
                        if view.has_extensions_surface() {
                            view.extensions_target_mut().set_error(format!(
                                "Extension inventory task aborted: {error}"
                            ));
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
                    Err(error) => modal.set_error(format!("Extension detail task aborted: {error}")),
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
            ExtensionsInteraction::ApplyTheme { extension_id, theme_id } => {
                let selected = self.extension_presentation.themes.iter().find(|theme| {
                    theme.extension_id == extension_id && theme.id == theme_id
                }).cloned();
                if let Some(selected) = selected {
                    self.applied_extension_theme =
                        Some((selected.extension_id, selected.id));
                    cx.set_global(self.configured_extension_theme());
                }
                if let ActiveModal::Extensions(modal) = &mut self.shell.active_modal {
                    if self.applied_extension_theme.as_ref() ==
                        Some(&(extension_id, theme_id))
                    {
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
            ExtensionsInteraction::ConfirmUninstall(extension_id) => self.uninstall_extension(extension_id, cx),
            ExtensionsInteraction::SaveCredential { extension_id, key, credential } => {
                self.save_extension_credential(extension_id, key, credential, cx)
            }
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
            ExtensionsInteraction::BeginCredential { .. } | ExtensionsInteraction::CancelCredential => {}
            ExtensionsInteraction::SubmitCredential => unreachable!("credential submission must produce a save"),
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
            (modal.query.clone(), append.then(|| modal.next_cursor.clone()).flatten())
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let params = hex_protocol::models::ExtensionSearchParams {
                query,
                cursor,
                limit: 30,
            };
            let result = rt.spawn(async move { bridge.extensions_search(params).await }).await;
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
            }).ok();
        }).detach();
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
                let Some(entry) = modal.marketplace.iter().find(|entry| entry.id == extension_id).cloned() else {
                    modal.set_error("The marketplace entry changed. Search again.");
                    return;
                };
                if !entry.installable || modal.extensions.iter().any(|extension| extension.id == extension_id) {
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
            let result = rt.spawn(async move { bridge.extensions_updates_check().await }).await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(response)) => modal.apply_updates(response.updates, response.revision),
                    Ok(Err(error)) => modal.set_error(format!("Update check failed: {}", extension_error("check updates", &error))),
                    Err(error) => modal.set_error(format!("Update check task aborted: {error}")),
                }
                cx.notify();
            }).ok();
        }).detach();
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
            let result = rt.spawn(async move {
                bridge.extensions_update(&requested_id, (!revision.is_empty()).then_some(revision.as_str())).await
            }).await;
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
                        modal.set_status("Extension updated and disabled. Review and reapprove it.");
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!("Extension update failed: {}", extension_error("update", &error))),
                    Err(error) => modal.set_error(format!("Extension update task aborted: {error}")),
                }
                cx.notify();
            }).ok();
        }).detach();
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
            let result = rt.spawn(async move {
                bridge.extensions_lock_write((!revision.is_empty()).then_some(revision.as_str())).await
            }).await;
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
                        modal.set_status(format!("Locked {} extension(s) to {}.", response.extension_count, response.path));
                    }
                    Ok(Err(error)) => modal.set_error(format!("Project lock failed: {}", extension_error("lock", &error))),
                    Err(error) => modal.set_error(format!("Project lock task aborted: {error}")),
                }
                cx.notify();
            }).ok();
        }).detach();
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
                        modal.set_status("Extension installed. Review and approve it before enabling.");
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!("Extension install failed: {}", extension_error("install", &error))),
                    Err(error) => modal.set_error(format!("Extension install task aborted: {error}")),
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
            let result = rt.spawn(async move { bridge.extensions_set_enabled(params).await }).await;
            this.update(cx, |view, cx| {
                if view.extensions_generation != generation || view.extensions_request != request {
                    return;
                }
                let Some(modal) = view.active_extensions_mut() else {
                    return;
                };
                match result {
                    Ok(Ok(_)) => {
                        modal.set_status(if enabled { "Extension enabled." } else { "Extension disabled." });
                        view.refresh_extensions(cx);
                    }
                    Ok(Err(error)) => modal.set_error(format!("Extension state change failed: {}", extension_error("change extension state", &error))),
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
            let result = rt.spawn(async move {
                bridge.extensions_uninstall(&extension_id, expected_revision.as_deref()).await
            }).await;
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
                    Ok(Err(error)) => modal.set_error(format!("Extension uninstall failed: {}", extension_error("uninstall", &error))),
                    Err(error) => modal.set_error(format!("Extension uninstall task aborted: {error}")),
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
            let result = rt.spawn(async move { bridge.extensions_credential_set(params).await }).await;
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
                    Ok(Err(error)) => modal.set_error(format!("Credential save failed: {}", extension_error("save credential", &error))),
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
            let result = rt.spawn(async move { bridge.extensions_credential_delete(params).await }).await;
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
                    Ok(Err(error)) => modal.set_error(format!("Credential delete failed: {}", extension_error("delete credential", &error))),
                    Err(error) => modal.set_error(format!("Credential delete task aborted: {error}")),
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
        modal.set_model_catalog(self.model_catalog.clone());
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
                        Ok(Ok(SettingsToolsResult::Policy(policy))) => modal.set_tool_policy(policy),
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
            let res = rt.spawn(async move { bridge.storage_breakdown().await }).await;
            this.update(cx, |view, cx| {
                if view.settings_generation != generation {
                    return;
                }
                if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                    match res {
                        Ok(Ok(breakdown)) => modal.set_storage_breakdown(breakdown),
                        Ok(Err(err)) => modal.fail_maintenance(format!("Storage scan failed: {err}")),
                        Err(err) => modal.fail_maintenance(format!("Storage scan task aborted: {err}")),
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
            ("desktop.action.agent.claude-acp", "claude-acp"),
            ("desktop.action.agent.gemini", "gemini"),
            ("desktop.action.agent.kiro", "kiro"),
            ("desktop.action.agent.opencode", "opencode"),
            ("desktop.action.agent.uvx-agent", "uvx-agent"),
            ("desktop.action.agent.codex", "codex"),
        ];
        let active = self.harness.active_id().as_str().to_string();
        let rows: Vec<(&'static str, &'static str)> = AGENT_ROWS
            .iter()
            .map(|(key, instance_id)| {
                let badge = if active == *instance_id {
                    "Active"
                } else if self.harness.contains(instance_id) {
                    "Use"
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
                modal.status = Some(format!(
                    "Rescanned agent backends: {installed} installed."
                ));
            }
            cx.notify();
            return;
        }
        if self.harness.contains(instance_id) {
            self.set_active_harness(instance_id, cx);
            self.shell.dismiss_modal();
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
            modal.status = Some(format!("Not installed — {hint}"));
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
            "desktop.action.models" | "desktop.action.sessions" | "desktop.action.cloud" | "desktop.action.extensions"
        ) {
            return;
        }
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            if modal.dirty_count() > 0 {
                modal.error = Some(
                    "Save your changes before opening another settings view.".to_string(),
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
                        Ok(Err(error)) => modal
                            .fail_tool_policy(format!("Tool policy save failed: {error}")),
                        Err(error) => modal.fail_tool_policy(format!(
                            "Tool policy task aborted: {error}"
                        )),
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
                        Ok(Err(err)) => {
                            modal.set_skills_error(format!("/skills failed: {err}"))
                        }
                        Err(err) => modal.set_skills_error(format!(
                            "Skill inventory task aborted: {err}"
                        )),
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
        modal.status = Some("Scanning .hex/data and workspace build caches…".to_string());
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
            modal.status = Some(if armed {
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
                        Ok(Err(err)) => modal.fail_maintenance(format!("Retention sweep failed: {err}")),
                        Err(err) => modal.fail_maintenance(format!("Retention task aborted: {err}")),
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
            modal.status = Some(if armed {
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
            let res = rt.spawn(async move { bridge.clean_artifacts(params).await }).await;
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
                        Ok(Err(err)) => modal.fail_maintenance(format!("Build cache clean failed: {err}")),
                        Err(err) => modal.fail_maintenance(format!("Build cache clean task aborted: {err}")),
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
                modal.status = Some("Desktop preferences saved on this device.".to_string());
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
        if !updates.as_object().is_some_and(|m| !m.is_empty()) {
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
                                modal.status = Some(format!(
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
                                        "save again to apply them to the latest config."
                                    )
                                    .to_string()
                                } else {
                                    concat!(
                                        "Runtime settings changed elsewhere. Close and reopen Settings ",
                                        "to load the latest values before saving again."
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

    /// Search results matching the modal query, from the same
    /// `filter_sessions` the sidebar renders. The sidebar's own query stays
    /// empty — the modal owns the search text while it is open.
    fn search_results(
        &mut self,
        modal: &SessionSearchModal,
    ) -> Vec<crate::ui::session_list::SessionItem> {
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
        self.running_turns.remove(session_id);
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
        if let Some(tab_idx) = self
            .tabs
            .iter()
            .position(|tab| matches!(tab, BrowserTab::Session { session_id: id } if id == session_id))
        {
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
        self.spawn_session_flag(session_id, pinned, cx, "Pin", "pin_session");
    }

    fn apply_session_archive(&mut self, session_id: &str, archived: bool, cx: &mut Context<Self>) {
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
        let start_y = (-f32::from(self.feed_list.scroll_px_offset_for_scrollbar().y)).clamp(0.0, max_y);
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
            if motion::MotionSystem::is_reduced(cx) {
                motion::MotionSystem::snap(window, cx, key, 1.0, motion::SMOOTH);
                self.glow_from_color = None;
            } else {
                motion::MotionSystem::snap(window, cx, key, 0.0, motion::SMOOTH);
                motion::MotionSystem::set_target(window, cx, key, 1.0, motion::SMOOTH);
            }
        } else if motion::MotionSystem::has(&*cx, key) && motion::MotionSystem::is_settled(&*cx, key) {
            motion::MotionSystem::remove(cx, key);
            self.glow_from_color = None;
            self.glow_mode_from = self.glow_mode_to;
        }
    }

    fn current_mode_glow_accent(&self, theme: &HermesTheme, cx: &Context<Self>) -> Rgba {
        let key = self.mode_glow_key(cx);
        if !motion::MotionSystem::has(&*cx, key) {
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
        let preset = motion::SNAPPY.with_duration(0.26);
        if self.session_mode != self.mode_text_to {
            self.mode_text_from = self.mode_text_to;
            self.mode_text_to = self.session_mode;
            motion::MotionSystem::snap(window, cx, key, 0.0, preset);
            motion::MotionSystem::set_opacity_target(window, cx, key, 1.0, preset);
        } else if motion::MotionSystem::has(&*cx, key) && motion::MotionSystem::is_settled(&*cx, key)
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
        if !motion::MotionSystem::has(&*cx, key) {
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
                                .text_size(px(12.0))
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
            .text_size(px(MockupTypeScale::HINT_SIZE))
            .text_color(fg)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(message)),
            )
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
                    .tooltip(text_tooltip(
                        "Hide this notice until a new version ships",
                    ))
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
        if self.shell.sidebar.running_sessions != self.running_turns {
            self.shell
                .sidebar
                .set_running_sessions(self.running_turns.clone());
        }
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

    fn sync_sidebar_motion(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (width, opacity) = self.sidebar_motion_keys(cx);
        let target = f32::from(!self.shell.sidebar_collapsed);
        if !motion::MotionSystem::has(&*cx, width) {
            motion::MotionSystem::snap(window, cx, width, target, motion::SMOOTH);
            motion::MotionSystem::snap(window, cx, opacity, target, motion::SMOOTH);
        } else {
            motion::MotionSystem::set_target(window, cx, width, target, motion::SMOOTH);
            motion::MotionSystem::set_opacity_target(window, cx, opacity, target, motion::SMOOTH);
        }
    }

    fn sync_sidebar_folder_motion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.entity().entity_id();
        let mut targets: Vec<(String, f32)> = Vec::new();
        if !self.shell.sidebar.projects.is_empty() {
            for project in &self.shell.sidebar.projects {
                let target = f32::from(
                    !self
                        .shell
                        .sidebar
                        .collapsed_projects
                        .contains(&project.path),
                );
                targets.push((project.path.clone(), target));
            }
        } else if self.shell.sidebar.has_active_project {
            targets.push((
                "__active__".to_string(),
                f32::from(!self.shell.sidebar.projects_collapsed),
            ));
        }

        self.shell.sidebar.folder_open_progress.clear();
        for (key, target) in targets {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            key.hash(&mut hasher);
            let spring = motion::SpringKey::for_slot(owner, "sidebar_folder", hasher.finish());
            if !motion::MotionSystem::has(&*cx, spring) {
                motion::MotionSystem::snap(window, cx, spring, target, motion::SNAPPY);
            } else {
                motion::MotionSystem::set_target(window, cx, spring, target, motion::SNAPPY);
            }
            let progress = motion::MotionSystem::value(cx, spring).clamp(0.0, 1.0);
            self.shell.sidebar.folder_open_progress.insert(key, progress);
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

    fn right_sidebar_motion_keys(&self, cx: &Context<Self>) -> (motion::SpringKey, motion::SpringKey) {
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
        self.right_sidebar_data.context = self
            .context_usage
            .as_ref()
            .filter(|(usage_session, _)| sid.as_deref() == Some(usage_session.as_str()))
            .map(|(_, info)| info.clone());
        self.right_sidebar_cache_key = Some(key);
    }

    fn sync_right_sidebar_motion(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (width, opacity) = self.right_sidebar_motion_keys(cx);
        let visible = !self.show_home
            && !self.show_extensions
            && !self.show_teams
            && !self.show_notebooks
            && !self.show_tasks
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
            && !self.show_home
            && (self.is_right_sidebar_visible()
                || right_progress > 0.0
                || right_alpha > 0.0);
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
            on_open_path: Some(Rc::new(move |raw_path, _window, _cx| {
                let p = std::path::Path::new(raw_path);
                let resolved = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    ws.join(p)
                };
                if resolved.exists() {
                    let _ = crate::platform::open_path(&resolved);
                }
            })),
            on_toggle_section: Some(Rc::new(move |section, _window, cx| {
                weak_section
                    .update(cx, |this, cx| {
                        this.right_sidebar.toggle_section_expanded(section);
                        cx.notify();
                    })
                    .ok();
            })),
            on_select_subagent: Some(Rc::new(move |_id, _window, _cx| {
                // Reserved for future jump-to-delegate-card action.
            })),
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
        }
    }
}

fn parse_git_numstat_totals(stdout: &[u8]) -> (usize, usize) {
    let mut additions = 0usize;
    let mut deletions = 0usize;
    for line in String::from_utf8_lossy(stdout).lines() {
        let mut parts = line.split('\t');
        let Some(add_str) = parts.next() else { continue };
        let Some(del_str) = parts.next() else { continue };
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
        command: entry.command.split_whitespace().collect::<Vec<_>>().join(" "),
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

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_nav_history();
        self.update_window_activation(window.is_window_active());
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
        let theme = HermesTheme::get(cx).clone();

        let on_new_chat: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.request_new_chat(cx)));
        let on_needs_you: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_first_pending_approval(cx)));
        let on_select_session: Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> = {
            let weak = cx.entity().downgrade();
            Rc::new(move |id, _event, _window, cx| {
                weak.update(cx, |this, cx| this.switch_session(id, cx)).ok();
            })
        };
        let on_notebooks: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_notebooks(cx)));
        let on_teams: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_teams(cx)));
        let on_extensions: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_extensions(cx)));
        let on_tasks: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_tasks(cx)));
        let on_search: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_session_search(cx)));
        let on_settings: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, window, cx| {
                this.on_open_settings(&shortcuts::OpenSettings, window, cx);
            }));
        let on_toggle_project: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| {
                this.shell.sidebar.projects_collapsed = !this.shell.sidebar.projects_collapsed;
                cx.notify();
            }));
        let on_toggle_project_group: Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> = {
            let weak = cx.entity().downgrade();
            Rc::new(move |key, _event, _window, cx| {
                weak.update(cx, |this, cx| {
                    if !this.shell.sidebar.collapsed_projects.remove(&key) {
                        this.shell.sidebar.collapsed_projects.insert(key);
                    }
                    cx.notify();
                })
                .ok();
            })
        };
        let on_toggle_projects_list: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| {
                this.shell.sidebar.projects_list_expanded =
                    !this.shell.sidebar.projects_list_expanded;
                cx.notify();
            }));
        let on_toggle_project_chats: Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> = {
            let weak = cx.entity().downgrade();
            Rc::new(move |key, _event, _window, cx| {
                weak.update(cx, |this, cx| {
                    if !this.shell.sidebar.expanded_project_chats.remove(&key) {
                        this.shell.sidebar.expanded_project_chats.insert(key);
                    }
                    cx.notify();
                })
                .ok();
            })
        };
        let on_add_project: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| {
                this.add_project_via_picker(cx);
            }));
        let on_select_project: Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> = {
            let weak = cx.entity().downgrade();
            Rc::new(move |path, _event, _window, cx| {
                weak.update(cx, |this, cx| this.switch_project(path, cx)).ok();
            })
        };
        let on_remove_project: Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> = {
            let weak = cx.entity().downgrade();
            Rc::new(move |path, _event, _window, cx| {
                weak.update(cx, |this, cx| this.remove_project(path, cx)).ok();
            })
        };
        let on_session_actions: Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)> = {
            let weak = cx.entity().downgrade();
            Rc::new(move |id, _event, _window, cx| {
                weak.update(cx, |this, cx| this.open_session_actions(id, cx))
                    .ok();
            })
        };
        let on_open_agent_picker: Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> =
            Rc::new(cx.listener(|this, _, _, cx| this.open_agent_picker(cx)));
        let sidebar_handlers = SidebarHandlers {
            on_open_agent_picker: Some(on_open_agent_picker),
            on_new_chat: Some(on_new_chat),
            on_select_session: Some(on_select_session),
            on_needs_you: Some(on_needs_you),
            on_notebooks: Some(on_notebooks),
            on_teams: Some(on_teams),
            on_extensions: Some(on_extensions),
            on_tasks: Some(on_tasks),
            on_search: Some(on_search),
            on_settings: Some(on_settings),
            on_toggle_project: Some(on_toggle_project),
            on_toggle_project_group: Some(on_toggle_project_group),
            on_toggle_projects_list: Some(on_toggle_projects_list),
            on_toggle_project_chats: Some(on_toggle_project_chats),
            on_add_project: Some(on_add_project),
            on_select_project: Some(on_select_project),
            on_remove_project: Some(on_remove_project),
            on_account: Some(Rc::new(cx.listener(|this, _, _, cx| {
                this.open_account_modal(cx);
            }))),
            on_session_actions: Some(on_session_actions),
        };

        let mut root = div()
            .relative()
            .size_full()
            .font_family(theme.font_sans()[0].clone())
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(theme.mockup_canvas)
            .key_context("ChatView")
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_cycle_session_mode))
            .on_action(cx.listener(Self::on_new_chat))
            .on_action(cx.listener(Self::on_new_tab))
            .on_action(cx.listener(Self::on_next_tab))
            .on_action(cx.listener(Self::on_prev_tab))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_open_quick_ask))
            .on_action(cx.listener(Self::on_new_window))
            .on_action(cx.listener(Self::on_close_window))
            .on_action(cx.listener(Self::on_about))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_redo))
            .on_action(cx.listener(Self::on_toggle_palette))
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_toggle_right_sidebar))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_find_in_conversation))
            .on_action(cx.listener(Self::on_quote_selection))
            .on_action(cx.listener(Self::on_review_changes))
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
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let mut added = 0usize;
                for path in paths.paths() {
                    if path.is_file() {
                        this.stage_attachment(
                            path.to_string_lossy().to_string(),
                            window,
                            cx,
                        );
                        added += 1;
                    }
                }
                if added > 0 {
                    this.show_toast(
                        format!(
                            "Attached {added} file{}",
                            if added == 1 { "" } else { "s" }
                        ),
                        cx,
                    );
                }
            }));

        root = root.child(self.render_window_titlebar(&theme, window, cx));

        let mut workspace_row = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .overflow_hidden();

        let sidebar_width = self.effective_sidebar_width(window);
        let (sidebar_width_key, sidebar_opacity) = self.sidebar_motion_keys(cx);
        let sidebar_progress = motion::MotionSystem::value(cx, sidebar_width_key)
            .clamp(0.0, 1.0);
        let sidebar_alpha = motion::MotionSystem::value(cx, sidebar_opacity).clamp(0.0, 1.0);
        let visible_sidebar = sidebar_width * sidebar_progress;
        if !self.shell.sidebar_collapsed || sidebar_progress > 0.0 || sidebar_alpha > 0.0 {
            workspace_row = workspace_row.child(
                div()
                    .debug_selector(|| "animated_sidebar".to_string())
                    .w(px(sidebar_width * sidebar_progress))
                    .h_full()
                    .flex_none()
                    .overflow_hidden()
                    .opacity(sidebar_alpha)
                    .child(self.shell.sidebar.render_with_width(
                        &theme,
                        &sidebar_handlers,
                        sidebar_width,
                        motion::MotionSystem::is_reduced(cx),
                    )),
            );
        }

        // Opening a modal moves focus into it; closing returns focus to the
        // composer. Background activity never steals focus.
        let modal_open = self.shell.active_modal.is_open();
        if modal_open != self.last_modal_open {
            self.clear_modal_history();
        }
        if modal_open {
            if !self.last_modal_open {
                self.modal_focus_handle.focus(window);
            }
        } else if self.last_modal_open || !self.focus_handle.is_focused(window) {
            self.focus_handle.focus(window);
        }
        self.last_modal_open = modal_open;

        if self.show_extensions {
            workspace_row = workspace_row.child(self.render_extensions(&theme, window, cx));
        } else if self.show_tasks {
            workspace_row = workspace_row.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .h_full()
                    .track_focus(&self.focus_handle)
                    .child(self.render_tasks(&theme, cx)),
            );
        } else if self.show_teams {
            workspace_row = workspace_row.child(self.render_teams(&theme, cx));
        } else if self.show_notebooks {
            workspace_row = workspace_row.child(self.render_notebooks(&theme, window, cx));
        } else if let Some(dir) = self.home_transition_dir {
            workspace_row =
                workspace_row.child(self.render_home_transition_stage(dir, &theme, window, cx));
        } else if self.show_home {
            workspace_row = workspace_row.child(self.render_home(&theme, window, cx));
        } else {
            workspace_row = workspace_row.child(self.render_main_pane(&theme, window, cx));
        }

        let (right_rail, right_resize_handle) = self.render_right_sidebar_slot(&theme, window, cx);
        if let Some(rail) = right_rail {
            workspace_row = workspace_row.child(rail);
        }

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
        if let Some(toast) = self.toast_message.clone() {
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(20.0))
                    .right(px(20.0))
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .bg(theme.mockup_surface)
                    .border_1()
                    .border_color(theme.mockup_border_strong)
                    .shadow_md()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.5))
                    .text_color(theme.mockup_text)
                    .child(crate::ui::icon_svg("check", 13.0).text_color(theme.sage_fg()))
                    .child(toast),
            );
        }

        root.into_any_element()
    }
}

impl ChatView {
    fn render_team_session_header(
        &self,
        theme: &HermesTheme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let weak = cx.entity().downgrade();
        let on_open: TeamActionHandler = Rc::new(
            move |action: TeamAction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak
                    .update(cx, |this, cx| this.run_team_command(action, cx))
                    .ok();
            },
        );
        self.team_workspace.render_session_header(theme, on_open)
    }

    fn render_teams(&self, theme: &HermesTheme, cx: &mut Context<Self>) -> Div {
        let weak = cx.entity().downgrade();
        let on_action: TeamActionHandler = Rc::new(
            move |action: TeamAction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak
                    .update(cx, |this, cx| this.run_team_command(action, cx))
                    .ok();
            },
        );
        let weak = cx.entity().downgrade();
        let on_field: TeamFieldHandler = Rc::new(
            move |field: SetupField, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak
                    .update(cx, |this, cx| {
                        this.team_workspace.focus_field(field);
                        cx.notify();
                    })
                    .ok();
            },
        );
        self.team_workspace.render(theme, on_action, on_field)
    }

    fn render_extensions(&self, theme: &HermesTheme, window: &Window, cx: &mut Context<Self>) -> Div {
        let viewport_width = f32::from(window.viewport_size().width)
            - if self.shell.sidebar_collapsed {
                0.0
            } else {
                self.effective_sidebar_width(window)
            };
        let weak = cx.entity().downgrade();
        let on_action: ExtensionsHandler = Rc::new(
            move |action: ExtensionsInteraction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| this.execute_extension_interaction(action, cx))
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
            if modal.revision.is_empty() && !modal.busy && modal.error.is_none() && self.bridge.is_connected() {
                self.refresh_extensions(cx);
            }
        }
        let motion = ModalMotion {
            owner: cx.entity().entity_id(),
            cx: &**cx,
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
            return state.render(theme, &refs, now, on_open, motion);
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
                picker.render(theme, motion, on_action)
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
                palette.render(theme, motion, on_action)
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
                let on_toggle_favorite =
                    std::rc::Rc::new(move |model_id: String, _event: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        fav_view
                            .update(cx, |this, cx| {
                                this.toggle_favorite_model(&model_id, cx);
                            })
                            .ok();
                    });
                let on_switch_stage: ModelStageSwitchHandler = std::rc::Rc::new(
                    move |stage: ModelPickerStage, _event: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        effort_menu_view
                            .update(cx, |this, cx| {
                                if let ActiveModal::ModelPicker(current) = &mut this.shell.active_modal {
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
                                if let ActiveModal::ModelPicker(current) = &mut this.shell.active_modal {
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
                modal.render(theme, on_action)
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
                modal.render(theme, motion, on_action)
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
                modal.render(theme, motion, viewport_width, on_action)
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
                                        deferred_action = current.set_tool_policy_direct(&name, mode);
                                    }
                                    SettingsInteraction::ToggleSkill(name, desired) => {
                                        deferred_action = current.toggle_skill_direct(&name, desired);
                                    }
                                    SettingsInteraction::FocusSearch => {
                                        current.focus_search();
                                    }
                                    SettingsInteraction::RevealSetting(key) => {
                                        current.reveal_setting(&key);
                                    }
                                    SettingsInteraction::Discard => {
                                        current.discard();
                                    }
                                    SettingsInteraction::Save => {
                                        current.selected = current.fields.len();
                                        this.execute_settings_save(cx);
                                    }
                                    SettingsInteraction::Close => {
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
                                }
                            }
                            if let Some(action) = deferred_action {
                                match action {
                                    SettingsAction::SaveToolPolicy(tool, mode) => {
                                        this.execute_tool_policy_save(tool, mode, cx);
                                    }
                                    SettingsAction::ToggleSkill(skill, enable) => {
                                        this.execute_skill_toggle(skill, enable, cx);
                                    }
                                    _ => {}
                                }
                            }
                            cx.notify();
                        })
                        .ok();
                    });
                modal.render(theme, motion, on_action)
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
                modal.render(theme, motion, on_action)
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
                modal.render(theme, motion, on_action)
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
                modal.render(theme, motion, on_action)
            }
            ActiveModal::About => {
                let ws = (!self.workspace.as_os_str().is_empty())
                    .then(|| self.workspace.to_string_lossy().to_string());
                render_about_with_context(theme, ws.as_deref(), self.server_version.as_deref())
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
                div().child(modal.render(theme, motion, &on_action))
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
        if let Some(active) = self.rendered_modal.clone() {
            modals.push(active);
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
                let on_dismiss = std::rc::Rc::new(
                    move |_: &ClickEvent, _window: &mut Window, cx: &mut App| {
                        dismiss_view
                            .update(cx, |this, cx| {
                                if matches!(this.shell.active_modal, ActiveModal::ModelPicker(_)) {
                                    this.shell.dismiss_modal();
                                    cx.notify();
                                }
                            })
                            .ok();
                    },
                );
                stack = stack.child(render_popover_container(
                    content,
                    card_progress,
                    scrim_progress,
                    bottom_offset,
                    right_offset,
                    instance,
                    Some(on_dismiss),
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
                    ) as std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>)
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
        let mut overlay = div()
            .absolute()
            .inset_0()
            .key_context("Modal");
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

impl EntityInputHandler for ChatView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if self.shell.active_modal.is_open() {
            let (value, _, _) = self.modal_text_state()?;
            let range = self.modal_range_from_utf16(&range_utf16)?;
            actual_range.replace(self.modal_range_to_utf16(&range)?);
            return value.get(range).map(str::to_string);
        }
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self.shell.active_modal.is_open() {
            let (value, cursor, anchor) = self.modal_text_state()?;
            let range = crate::ui::modals::text_input::selected_range(&value, cursor, anchor);
            let range = self.modal_range_to_utf16(&range)?;
            return Some(UTF16Selection {
                range,
                reversed: cursor < anchor,
            });
        }
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        if self.shell.active_modal.is_open() {
            return self
                .modal_marked_range
                .as_ref()
                .and_then(|range| self.modal_range_to_utf16(range));
        }
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        if self.shell.active_modal.is_open() {
            self.abort_modal_ime();
        }
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            let Some((value, cursor, anchor)) = self.modal_text_state() else {
                return;
            };
            let range = self
                .modal_marked_range
                .clone()
                .or_else(|| {
                    range_utf16
                        .as_ref()
                        .and_then(|range| self.modal_range_from_utf16(range))
                })
                .unwrap_or_else(|| {
                    crate::ui::modals::text_input::selected_range(&value, cursor, anchor)
                });
            let composing = self.modal_ime_snapshot.is_some();
            if !composing && value.get(range.clone()) != Some(new_text) {
                self.record_modal_edit(if range.is_empty() {
                    TextEditKind::Insert
                } else {
                    TextEditKind::Replace
                });
            }
            self.modal_replace_range(range, new_text);
            self.modal_marked_range = None;
            self.modal_ime_snapshot = None;
            cx.notify();
            return;
        }
        if self.show_notebooks && !self.shell.active_modal.is_open() {
            if !new_text.is_empty() {
                self.notebooks_workspace.insert_text(new_text);
                cx.notify();
            }
            return;
        }
        if self.show_extensions && !self.shell.active_modal.is_open() {
            if self.extensions_page.accepts_text_edit() {
                self.extensions_page.push_char(new_text);
                cx.notify();
            }
            return;
        }
        if self.show_tasks && !self.shell.active_modal.is_open() {
            if !new_text.is_empty() {
                self.cloud_tasks.insert_text(new_text);
                cx.notify();
            }
            return;
        }
        if self.find.is_open() {
            // IME composition and programmatic edits bypass keydown routing;
            // send their text into the find query instead of the composer.
            for ch in new_text.chars() {
                self.find.push_char(ch);
            }
            self.refresh_find(cx);
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if self.content.get(range.clone()) != Some(new_text) {
            self.record_composer_edit(&range, new_text);
        }
        self.content =
            self.content[0..range.start].to_owned() + new_text + &self.content[range.end..];
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.slash_selected = 0;
        self.marked_range.take();
        self.sync_draft(true, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shell.active_modal.is_open() {
            if !self.modal_accepts_text_edit() {
                return;
            }
            let Some((value, cursor, anchor)) = self.modal_text_state() else {
                return;
            };
            let credential_edit = matches!(
                &self.shell.active_modal,
                ActiveModal::Extensions(modal) if modal.editing_credential() || modal.editing_mcp_server()
            );
            if self.modal_ime_snapshot.is_none() {
                self.record_modal_edit(TextEditKind::Replace);
                if !credential_edit {
                    self.modal_ime_snapshot = Some(self.shell.active_modal.clone());
                    self.modal_undo_break = true;
                }
            }
            let range = self
                .modal_marked_range
                .clone()
                .or_else(|| {
                    range_utf16
                        .as_ref()
                        .and_then(|range| self.modal_range_from_utf16(range))
                })
                .unwrap_or_else(|| {
                    crate::ui::modals::text_input::selected_range(&value, cursor, anchor)
                });
            if !self.modal_replace_range(range.clone(), new_text) {
                self.abort_modal_ime();
                return;
            }
            self.modal_marked_range = (!new_text.is_empty())
                .then(|| range.start..range.start + new_text.len());
            let selected = new_selected_range_utf16
                .as_ref()
                .map(|selection| {
                    let convert = |offset: usize| {
                        let mut utf8_offset = 0;
                        let mut utf16_offset = 0;
                        for ch in new_text.chars() {
                            if utf16_offset >= offset {
                                break;
                            }
                            utf16_offset += ch.len_utf16();
                            utf8_offset += ch.len_utf8();
                        }
                        utf8_offset
                    };
                    range.start + convert(selection.start)
                        ..range.start + convert(selection.end)
                })
                .unwrap_or_else(|| {
                    self.modal_marked_range
                        .clone()
                        .unwrap_or_else(|| range.start..range.start)
                });
            self.modal_select_range(selected);
            cx.notify();
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        if self.content.get(range.clone()) != Some(new_text) {
            self.record_composer_edit(&range, new_text);
        }
        self.content =
            self.content[0..range.start].to_owned() + new_text + &self.content[range.end..];
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .map(|new_range| new_range.start + range.start..new_range.end + range.end)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.sync_draft(true, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let lines = self.last_layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (line, col) = self.line_col(range.start);
        let shaped = lines.get(line)?;
        let para_top: Pixels = lines[..line]
            .iter()
            .map(|w| self.last_line_height * (w.wrap_boundaries.len() + 1) as f32)
            .fold(px(0.0), |a, b| a + b);
        let pos = shaped
            .position_for_index(col.min(shaped.len()), self.last_line_height)
            .unwrap_or(point(px(0.0), px(0.0)));
        Some(Bounds::new(
            point(
                bounds.left() + pos.x,
                bounds.top() + para_top + pos.y - self.last_scroll_y,
            ),
            size(px(1.0), self.last_line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let lines = self.last_layout.as_ref()?;
        let local = bounds.localize(&point)?;
        let utf8_index = self.wrapped_index_for_local(local, lines);
        Some(self.offset_to_utf16(utf8_index))
    }
}

// ----------------------------------------------------------------------
// Multiline composer element (registers the platform input handler on paint)
// ----------------------------------------------------------------------

/// Composer variants: the Start screen glow card (640px, no context bar) and
/// the Session footer (560px card over the context bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposerVariant {
    Home,
    Session,
}

struct ComposerElement {
    view: Entity<ChatView>,
    /// Placeholder shown while the buffer is empty (Start vs Session wording).
    placeholder: String,
}

struct ComposerPrepaint {
    lines: Vec<WrappedLine>,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
    line_height: Pixels,
    scroll_y: Pixels,
}

fn shape_composer_lines(
    display_text: &str,
    marked_range: Option<&Range<usize>>,
    font: &Font,
    font_size: Pixels,
    text_color: Hsla,
    wrap_width: Pixels,
    window: &mut Window,
) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut line_start = 0usize;
    for line_text in display_text.split('\n') {
        let runs = if line_text.is_empty() {
            Vec::new()
        } else {
            let base = TextRun {
                len: line_text.len(),
                font: font.clone(),
                color: text_color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            line_runs(line_text.len(), line_start, marked_range, &base)
        };
        let shaped = window
            .text_system()
            .shape_text(
                line_text.to_string().into(),
                font_size,
                &runs,
                Some(wrap_width),
                None,
            )
            .ok()
            .and_then(|mut v| (!v.is_empty()).then(|| v.swap_remove(0)))
            .unwrap_or_default();
        lines.push(shaped);
        line_start += line_text.len() + 1;
    }
    lines
}

impl IntoElement for ComposerElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

fn line_runs(
    line_len: usize,
    line_start: usize,
    marked: Option<&Range<usize>>,
    base: &TextRun,
) -> Vec<TextRun> {
    let Some(marked) = marked else {
        return vec![TextRun {
            len: line_len,
            ..base.clone()
        }];
    };
    let line_end = line_start + line_len;
    let start = marked.start.max(line_start);
    let end = marked.end.min(line_end);
    if start >= end {
        return vec![TextRun {
            len: line_len,
            ..base.clone()
        }];
    }
    vec![
        TextRun {
            len: start - line_start,
            ..base.clone()
        },
        TextRun {
            len: end - start,
            underline: Some(UnderlineStyle {
                color: Some(base.color),
                thickness: px(1.0),
                wavy: false,
            }),
            ..base.clone()
        },
        TextRun {
            len: line_end - end,
            ..base.clone()
        },
    ]
    .into_iter()
    .filter(|run| run.len > 0)
    .collect()
}

impl Element for ComposerElement {
    type RequestLayoutState = ();
    type PrepaintState = ComposerPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: Size {
                width: relative(1.).into(),
                height: Length::Auto,
            },
            ..Default::default()
        };
        let view = self.view.clone();
        let placeholder = self.placeholder.clone();
        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, cx| {
                let avail_w = match known_dimensions.width.or_else(|| match available_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                }) {
                    Some(w) if w > px(10.0) => w,
                    _ => px(516.0),
                };
                let wrap_width = (avail_w - px(2.0)).max(px(40.0));
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let line_height = window.line_height();
                let (content, marked) = {
                    let view_ref = view.read(cx);
                    (view_ref.content.clone(), view_ref.marked_range.clone())
                };
                let display_text = if content.is_empty() {
                    placeholder.clone()
                } else {
                    content
                };
                let font = style.font();
                let lines = shape_composer_lines(
                    &display_text,
                    marked.as_ref(),
                    &font,
                    font_size,
                    style.color,
                    wrap_width,
                    window,
                );
                let total_lines: usize = lines
                    .iter()
                    .map(|w| w.wrap_boundaries.len() + 1)
                    .sum::<usize>()
                    .clamp(1, 8);
                size(avail_w, line_height * total_lines as f32)
            },
        );
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let view = self.view.read(cx);
        let content = view.content.clone();
        let selected_range = view.selected_range.clone();
        let cursor = view.cursor_offset();
        let marked_range = view.marked_range.clone();
        let placeholder = self.placeholder.clone();
        let theme = HermesTheme::get(cx);
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let wrap_width = (bounds.size.width - px(2.0)).max(px(40.0));

        let (display_text, text_color) = if content.is_empty() {
            // Mockup placeholder tone (#858585).
            (placeholder, theme.mockup_text_dim.into())
        } else {
            (content.clone(), style.color)
        };

        let font = style.font();
        let lines = shape_composer_lines(
            &display_text,
            marked_range.as_ref(),
            &font,
            font_size,
            text_color,
            wrap_width,
            window,
        );

        let mut selections = Vec::new();
        let mut cursor_pos: Option<Point<Pixels>> = None;
        let mut cursor_rel_y = px(0.0);
        let mut start = 0usize;
        let mut para_top = px(0.0);
        for shaped in &lines {
            let line_end = start + shaped.len();
            let para_h = line_height * (shaped.wrap_boundaries.len() + 1) as f32;
            if selected_range.is_empty() {
                if cursor >= start && cursor <= line_end {
                    let pos = shaped
                        .position_for_index(cursor - start, line_height)
                        .unwrap_or(point(px(0.0), px(0.0)));
                    cursor_rel_y = para_top + pos.y;
                    cursor_pos = Some(point(bounds.left() + pos.x, bounds.top() + cursor_rel_y));
                }
            } else {
                let sel_start = selected_range.start.max(start);
                let sel_end = selected_range.end.min(line_end);
                if sel_start < sel_end {
                    let local_s0 = sel_start - start;
                    let local_s1 = sel_end - start;
                    let mut boundaries = Vec::with_capacity(shaped.wrap_boundaries.len() + 2);
                    boundaries.push(0usize);
                    for b in &shaped.wrap_boundaries {
                        let glyph_ix =
                            shaped.unwrapped_layout.runs[b.run_ix].glyphs[b.glyph_ix].index;
                        boundaries.push(glyph_ix);
                    }
                    boundaries.push(shaped.len());
                    for (sub_ix, win) in boundaries.windows(2).enumerate() {
                        let sub_start = win[0];
                        let sub_end = win[1];
                        if local_s0 < sub_end && local_s1 > sub_start {
                            let s0 = local_s0.max(sub_start);
                            let s1 = local_s1.min(sub_end);
                            let base_x = shaped.unwrapped_layout.x_for_index(sub_start);
                            let x0 = shaped.unwrapped_layout.x_for_index(s0) - base_x;
                            let x1 = shaped.unwrapped_layout.x_for_index(s1) - base_x;
                            let y = bounds.top() + para_top + line_height * sub_ix as f32;
                            selections.push(fill(
                                Bounds::from_corners(
                                    point(bounds.left() + x0, y),
                                    point(bounds.left() + x1, y + line_height),
                                ),
                                rgba(0x7aa7ff40),
                            ));
                        }
                    }
                }
            }
            start = line_end + 1;
            para_top += para_h;
        }

        let scroll_y = if bounds.size.height > px(0.0) {
            (cursor_rel_y + line_height - bounds.size.height).max(px(0.0))
        } else {
            px(0.0)
        };

        let cursor_quad = cursor_pos.map(|p| {
            fill(
                Bounds::new(point(p.x, p.y - scroll_y), size(px(2.0), line_height)),
                theme.accent_blue(),
            )
        });
        if scroll_y > px(0.0) {
            for sel in &mut selections {
                sel.bounds.origin.y -= scroll_y;
            }
        }

        ComposerPrepaint {
            lines,
            cursor: cursor_quad,
            selections,
            line_height,
            scroll_y,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.view.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );

        let scroll_y = prepaint.scroll_y;
        let line_height = prepaint.line_height;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in prepaint.selections.drain(..) {
                window.paint_quad(selection);
            }
            let mut para_top = px(0.0);
            for line in &prepaint.lines {
                let para_h = line_height * (line.wrap_boundaries.len() + 1) as f32;
                let _ = line.paint(
                    point(bounds.left(), bounds.top() + para_top - scroll_y),
                    line_height,
                    TextAlign::Left,
                    Some(bounds),
                    window,
                    cx,
                );
                para_top += para_h;
            }
            if focus_handle.is_focused(window) {
                if let Some(cursor) = prepaint.cursor.take() {
                    window.paint_quad(cursor);
                }
            }
        });

        let lines = std::mem::take(&mut prepaint.lines);
        self.view.update(cx, |view, _cx| {
            view.last_layout = Some(lines);
            view.last_bounds = Some(bounds);
            view.last_line_height = line_height;
            view.last_scroll_y = scroll_y;
        });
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
mod tests {
    use super::*;
    use crate::ui::reasoning::ThinkingDisclosure;
    use core::prelude::v1::test;

    #[test]
    fn prune_stale_pasted_images_only_removes_expired_spool_files() {
        let dir = std::env::temp_dir().join(format!("hex-prune-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create spool dir");
        let old = dir.join("pasted-123.png");
        let fresh = dir.join("pasted-456.png");
        let keeper = dir.join("notes.txt");
        std::fs::write(&old, b"x").expect("write old");
        std::fs::write(&fresh, b"x").expect("write fresh");
        std::fs::write(&keeper, b"x").expect("write keeper");
        let stale = std::time::SystemTime::now()
            - std::time::Duration::from_secs(40 * 24 * 3600);
        let handle = std::fs::File::options().write(true).open(&old).expect("open old");
        handle
            .set_times(std::fs::FileTimes::new().set_modified(stale))
            .expect("backdate old");
        drop(handle);

        ChatView::prune_stale_pasted_images(&dir, 30);

        assert!(!old.exists(), "expired spool file should be removed");
        assert!(fresh.exists(), "recent spool file should be kept");
        assert!(keeper.exists(), "non-spool files must be left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sidebar_process_rows_flatten_commands_and_keep_status() {
        let entry = ProcessEntry {
            id: "proc-1".to_string(),
            command: "sleep\n45; tail -c 2000 log".to_string(),
            cwd: "/tmp".to_string(),
            pid: Some(7),
            state: ProcessState::Running,
            uptime_secs: 1.5,
            exit_code: None,
            pty: true,
            output_chars: 10,
        };
        let row = sidebar_process_entry(&entry);
        assert_eq!(row.id, "proc-1");
        assert_eq!(row.command, "sleep 45; tail -c 2000 log");
        assert_eq!(row.status, RightProcessStatus::Running);
    }

    #[test]
    fn platform_tag_names_the_release_target() {
        let tag = platform_tag();
        assert!(tag.contains('-'), "expected os-arch tag, got {tag}");
        assert!(tag.starts_with(match std::env::consts::OS {
            "macos" => "darwin",
            other => other,
        }));
    }

    fn modal_test_view<'a>(
        cx: &'a mut TestAppContext,
        reduced_motion: bool,
    ) -> (Entity<ChatView>, &'a mut VisualTestContext) {
        cx.update(init_app);
        cx.set_global(motion::MotionSystem::with_policy(
            motion::MotionPolicy::new(reduced_motion),
        ));
        cx.add_window_view(|_, cx| {
            ChatView::new(
                AcpBridge::new(),
                app_runtime().handle().clone(),
                std::env::temp_dir(),
                cx,
            )
        })
    }

    fn extension_summary(id: &str, name: &str, category: &str) -> hex_protocol::models::ExtensionSummary {
        hex_protocol::models::ExtensionSummary {
            id: id.to_string(),
            name: name.to_string(),
            description: format!("{name} productivity tools"),
            version: "1.0.0".to_string(),
            category: category.to_string(),
            author: "HEX test".to_string(),
            homepage: String::new(),
            license: "Apache-2.0".to_string(),
            permissions: vec!["structured-cards".to_string()],
            enabled: false,
            status: "candidate".to_string(),
            source_kind: "local".to_string(),
            source_ref: "/tmp/fixture".to_string(),
            manifest_sha256: format!("sha256:{id}"),
            skill_count: 1,
            server_count: 0,
            secret_count: 0,
            installed_at: "2026-11-29T00:00:00Z".to_string(),
            updated_at: "2026-11-29T00:00:00Z".to_string(),
            icon_url: None,
            icon_path: None,
            icon_slug: None,
            verified: false,
        }
    }

    fn clarify_request(session_id: &str, clarify_id: &str) -> ClarifyRequestNotification {
        ClarifyRequestNotification {
            session_id: session_id.to_string(),
            clarify_id: clarify_id.to_string(),
            question: "Which approach should I use?".to_string(),
            options: vec!["Tree-sitter".to_string(), "Hand-written".to_string()],
            context: "Both approaches are present in the repository.".to_string(),
            allow_freeform: true,
        }
    }

    fn todo_item(id: &str, content: &str) -> TodoItem {
        TodoItem {
            id: id.to_string(),
            content: content.to_string(),
            status: hex_protocol::models::TodoStatus::Pending,
            parent: None,
            updated_at: None,
        }
    }

    #[gpui::test]
    fn stored_preferences_apply_to_the_production_view(cx: &mut TestAppContext) {
        cx.update(init_app);
        let preferences = DesktopPreferences {
            sidebar_collapsed: true,
            motion: motion::MotionPreference::Reduced,
            theme: crate::theme::ThemePreset::Midnight,
            density: crate::theme::InterfaceDensity::Compact,
            team_id: "team-alpha".into(),
            project_session_id: "project-alpha".into(),
            ..DesktopPreferences::default()
        };
        let (view, vc) = cx.add_window_view(|_, cx| {
            ChatView::with_preferences(
                AcpBridge::new(),
                app_runtime().handle().clone(),
                std::env::temp_dir(),
                preferences,
                cx,
            )
        });
        vc.update(|_, app| {
            view.update(app, |view, _| {
                assert!(view.shell.sidebar_collapsed);
                assert!(view.preferences.sidebar_collapsed);
                assert_eq!(view.preferences.motion, motion::MotionPreference::Reduced);
                assert_eq!(view.team_workspace.team_id, "team-alpha");
                assert_eq!(view.team_workspace.project_session_id, "project-alpha");
                assert!(view.persist_preferences);
            })
        });
    }

    #[gpui::test]
    fn turn_usage_drives_gauge_rail_and_threshold_notices(cx: &mut TestAppContext) {
        fn notice_count(view: &ChatView) -> usize {
            view.shell
                .feed
                .messages
                .iter()
                .filter(|message| matches!(message.as_ref(), MessageItem::SystemNotice(_)))
                .count()
        }
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, _| {
                view.shell.active_session_id = Some("sess_ctx".into());

                view.record_turn_usage("sess_ctx", 96_000, 1_500, Some(128_000));
                assert_eq!(view.shell.composer.token_gauge.current_tokens, 96_000);
                assert_eq!(view.shell.composer.token_gauge.max_tokens, 128_000);
                assert_eq!(
                    view.shell.composer.token_gauge.threshold(),
                    GaugeThreshold::Warning
                );
                assert_eq!(notice_count(view), 1);

                // Staying inside the band does not repeat the notice.
                view.record_turn_usage("sess_ctx", 97_000, 900, Some(128_000));
                assert_eq!(notice_count(view), 1);

                view.record_turn_usage("sess_ctx", 120_000, 700, Some(128_000));
                assert_eq!(
                    view.shell.composer.token_gauge.threshold(),
                    GaugeThreshold::Critical
                );
                assert_eq!(notice_count(view), 2);

                view.sync_right_sidebar_data();
                let context = view
                    .right_sidebar_data
                    .context
                    .as_ref()
                    .expect("rail mirrors the active session usage");
                assert_eq!(context.used_tokens, 120_000);
                assert_eq!(context.last_output_tokens, 700);
                assert_eq!(context.status, RightContextStatus::Critical);

                // Usage from another session never moves the active gauge.
                view.record_turn_usage("sess_other", 10_000, 10, Some(128_000));
                assert_eq!(view.shell.composer.token_gauge.current_tokens, 120_000);

                // New bands re-band the stored usage without a new turn.
                view.preferences.context_warning_percent = 80;
                view.preferences.context_critical_percent = 95;
                view.sync_context_thresholds();
                view.sync_right_sidebar_data();
                assert_eq!(
                    view.right_sidebar_data
                        .context
                        .as_ref()
                        .expect("usage survives a band change")
                        .status,
                    RightContextStatus::Warning
                );

                view.reset_context_usage();
                view.sync_right_sidebar_data();
                assert!(view.right_sidebar_data.context.is_none());
                assert_eq!(view.shell.composer.token_gauge.current_tokens, 0);
            });
        });
    }

    #[gpui::test]
    fn team_handoff_and_approval_actions_use_runtime_routing(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, _| {
            assert!(matches!(
                view.prepare_team_request(TeamAction::Handoff("device-b".into())),
                Ok(PreparedTeamRequest::Runtime(TeamAction::Handoff(_)))
            ));
            assert!(matches!(
                view.prepare_team_request(TeamAction::Approve("approval-1".into())),
                Ok(PreparedTeamRequest::Runtime(TeamAction::Approve(_)))
            ));
            assert!(matches!(
                view.prepare_team_request(TeamAction::Deny("approval-1".into())),
                Ok(PreparedTeamRequest::Runtime(TeamAction::Deny(_)))
            ));
            });
        });
    }

    #[gpui::test]
    fn live_team_header_opens_the_teams_workspace(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                view.team_workspace.team_id = "team-alpha".into();
                view.team_workspace.project_session_id = "project-alpha".into();
                view.team_workspace.status = Some(hex_protocol::models::TeamRuntimeStatus {
                    running: true,
                    team_id: "team-alpha".into(),
                    project_session_id: "project-alpha".into(),
                    local_device_id: "device-alpha".into(),
                    mode: "TEAM_PRIMARY_HOST".into(),
                    host_epoch: 4,
                    primary_device_record_id: Some("device-alpha".into()),
                    committed_turn_seq: 8,
                    applied_turn_seq: 8,
                    pending_turns: 0,
                    peers: vec![],
                    connecting: vec![],
                    last_error: None,
                    activity: None,
                    local_role: None,
                    approvals: None,
                });
                cx.notify();
            });
        });
        vc.run_until_parked();
        let bounds = vc
            .debug_bounds("team_session_header")
            .expect("live Teams header rendered in the chat pane");
        vc.simulate_click(bounds.center(), Modifiers::none());
        vc.run_until_parked();
        vc.update(|_, app| {
            view.update(app, |view, _| {
                assert!(view.show_teams);
                assert!(view.shell.sidebar.team_active);
            })
        });
    }

    #[gpui::test]
    fn edit_resend_arms_from_the_prompt_and_requires_a_runtime(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.shell.active_session_id = Some("sess_edit".into());
                view.show_home = false;
                view.shell.feed.add_user_message("first question");
                view.shell.feed.add_assistant_message("first answer");
                let target = view.shell.feed.add_user_message("second question");
                view.shell.feed.add_user_message("third question");

                view.begin_edit_resend(&target, cx);
                assert_eq!(view.content, "second question");
                let plan = view.pending_edit_resend.as_ref().expect("edit is armed");
                assert_eq!(plan.turns.len(), 2);
                assert_eq!(plan.items.len(), 2);
                assert!(view.shell.feed.iter_items().any(|item| matches!(
                    item,
                    MessageItem::SystemNotice(text) if text.contains("forks this chat")
                )));

                // Without a runtime the fork cannot start; the plan survives so
                // the operator can retry once connected.
                view.submit_text("second question, revised".into(), cx);
                assert!(view.pending_edit_resend.is_some());
                assert!(view.shell.feed.iter_items().any(|item| matches!(
                    item,
                    MessageItem::SystemNotice(text) if text.contains("Not connected")
                )));
            })
        });
    }

    #[gpui::test]
    fn prompt_params_bind_only_the_matching_live_team_session(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        let status = hex_protocol::models::TeamRuntimeStatus {
            running: true,
            team_id: "team-alpha".into(),
            project_session_id: "project-alpha".into(),
            local_device_id: "device-alpha".into(),
            mode: "TEAM_PRIMARY_HOST".into(),
            host_epoch: 4,
            primary_device_record_id: Some("device-alpha".into()),
            committed_turn_seq: 8,
            applied_turn_seq: 8,
            pending_turns: 0,
            peers: vec![],
            connecting: vec![],
            last_error: None,
            activity: None,
            local_role: Some("owner".into()),
            approvals: None,
        };
        vc.update(|_, app| {
            view.update(app, |view, _| {
                view.team_workspace.team_id = "team-alpha".into();
                view.team_workspace.project_session_id = "project-alpha".into();
                view.team_workspace.status = Some(status.clone());

                let params = view.prompt_params(
                    "conversation-alpha",
                    "review this",
                    vec!["/tmp/context.md".into()],
                );
                assert_eq!(params.project_session_id.as_deref(), Some("project-alpha"));
                assert_eq!(params.attachments, vec!["/tmp/context.md"]);

                view.team_workspace.status.as_mut().unwrap().running = false;
                let ordinary = view.prompt_params("conversation-alpha", "hello", vec![]);
                assert!(ordinary.project_session_id.is_none());
                assert!(ordinary.attachments.is_empty());

                view.team_workspace.status = Some(hex_protocol::models::TeamRuntimeStatus {
                    team_id: "team-beta".into(),
                    ..status
                });
                let mismatched = view.prompt_params("conversation-alpha", "hello", vec![]);
                assert!(mismatched.project_session_id.is_none());
            });
        });
    }

    fn advance_motion(app: &mut App, window_id: WindowId, frames: usize) {
        for _ in 0..frames {
            app.global_mut::<motion::MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
        }
    }

    fn advance_visual_motion(vc: &mut VisualTestContext, view: &Entity<ChatView>, frames: usize) {
        vc.update(|window, app| {
            advance_motion(app, window.window_handle().window_id(), frames);
            view.update(app, |_, cx| cx.notify());
            window.refresh();
        });
        vc.run_until_parked();
    }

    #[gpui::test]
    fn modal_native_shortcuts_move_and_select(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.simulate_keystrokes("cmd-k");
        vc.simulate_input("hello world");
        vc.simulate_keystrokes("cmd-left");
        vc.update(|_, app| {
            view.update(app, |view, _| {
                let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                    panic!("expected palette");
                };
                assert_eq!(palette.cursor, 0);
            });
        });

        vc.simulate_keystrokes("alt-right");
        vc.update(|_, app| {
            view.update(app, |view, _| {
                let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                    panic!("expected palette");
                };
                assert_eq!(palette.cursor, 5);
            });
        });
    }

    #[gpui::test]
    fn composer_native_shortcuts_move_and_select(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.simulate_input("hello world");
        vc.simulate_keystrokes("cmd-left");
        vc.update(|_, app| {
            view.update(app, |view, _| assert_eq!(view.cursor_offset(), 0));
        });

        vc.simulate_keystrokes("cmd-shift-right");
        vc.update(|_, app| {
            view.update(app, |view, _| assert_eq!(view.selected_range, 0..11));
        });

        vc.simulate_keystrokes("cmd-right");
        vc.simulate_keystrokes("alt-left");
        vc.update(|_, app| {
            view.update(app, |view, _| assert_eq!(view.cursor_offset(), 6));
        });
    }

    #[gpui::test]
    fn composer_word_motion_moves_and_selects(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.set_editor_content("hello world".to_string(), cx);
                view.move_to(6, cx);
                view.apply_editor_motion(TextUnit::Word, false, false, cx);
                assert_eq!(view.cursor_offset(), 0);

                view.move_to(0, cx);
                view.apply_editor_motion(TextUnit::Word, true, true, cx);
                assert_eq!(view.selected_range, 0..5);

                view.set_editor_content("hello world".to_string(), cx);
                view.move_to(11, cx);
                view.apply_editor_delete(TextUnit::Word, false, window, cx);
                assert_eq!(view.content, "hello ");
            });
        });
    }

    #[gpui::test]
    fn modal_word_motion_and_delete_share_the_editor_rules(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                let mut palette = crate::ui::modals::CommandPaletteModal::default();
                palette.set_query("hello world");
                view.shell.active_modal = ActiveModal::Palette(palette);
                view.apply_editor_motion(TextUnit::Word, false, false, cx);
                let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                    panic!("expected palette");
                };
                assert_eq!(palette.cursor, 6);

                view.apply_editor_delete(TextUnit::Word, false, window, cx);
                let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                    panic!("expected palette");
                };
                assert_eq!(palette.query, "world");
            });
        });
    }

    #[gpui::test]
    fn modal_word_keys_wait_until_the_modal_accepts_edits(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                let modal = SessionActionModal::open_menu("ses_1", "Native gestures", false, false);
                view.shell.active_modal = ActiveModal::SessionAction(modal);
                let menu = view.shell.active_modal.clone();

                // The action menu owns the keyboard and the rename draft is not
                // editable yet: nothing moves and no undo step is recorded.
                view.apply_editor_motion(TextUnit::Line, false, true, cx);
                view.apply_editor_delete(TextUnit::Word, false, window, cx);
                assert_eq!(view.shell.active_modal, menu);
                assert!(view.modal_undo.is_empty());

                // Choosing Rename hands the same keys the draft.
                let ActiveModal::SessionAction(modal) = &mut view.shell.active_modal else {
                    panic!("expected the session action modal");
                };
                modal.activate_menu(crate::ui::modals::session_actions::SessionMenuAction::Rename);
                view.apply_editor_motion(TextUnit::Word, false, true, cx);
                let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
                    panic!("expected the session action modal");
                };
                assert_eq!(modal.draft_cursor, 7);
                assert_eq!(modal.draft_anchor, 15);

                view.apply_editor_delete(TextUnit::Word, false, window, cx);
                let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
                    panic!("expected the session action modal");
                };
                assert_eq!(modal.draft, "Native ");
                assert_eq!(view.modal_undo.len(), 1);
            });
        });
    }

    #[gpui::test]
    fn modal_motion_reverses_and_reuses_outgoing_instance(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let (instance, card, scrim) = view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::About;
                view.sync_modal_motion(window, cx);
                let (instance, _) = view.rendered_modal.clone().expect("modal rendered");
                let (card, scrim) = ChatView::modal_spring_keys(cx, instance);
                (instance, card, scrim)
            });

            advance_motion(app, window_id, 4);
            let before_close = motion::MotionSystem::value(app, card);
            assert!(before_close > 0.0 && before_close < 1.0);

            view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::None;
                view.sync_modal_motion(window, cx);
                assert_eq!(view.rendered_modal, None);
                assert_eq!(view.outgoing_modals, vec![(instance, ActiveModal::About)]);
                assert_eq!(motion::MotionSystem::value(cx, card), before_close);
                assert!(!motion::MotionSystem::is_settled(cx, card));
                assert!(!motion::MotionSystem::is_settled(cx, scrim));
            });

            view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::About;
                view.sync_modal_motion(window, cx);
                assert_eq!(view.rendered_modal, Some((instance, ActiveModal::About)));
                assert!(view.outgoing_modals.is_empty());
                assert_eq!(motion::MotionSystem::value(cx, card), before_close);
            });

            view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::None;
                view.sync_modal_motion(window, cx);
            });
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_modal_motion(window, cx);
                assert!(view.outgoing_modals.is_empty());
                assert_eq!(motion::MotionSystem::value_or(cx, card, -1.0), -1.0);
                assert_eq!(motion::MotionSystem::value_or(cx, scrim, -1.0), -1.0);
            });
        });
    }

    #[gpui::test]
    fn modal_motion_settles_quickly_in_both_directions(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let (instance, card, scrim) = view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::About;
                view.sync_modal_motion(window, cx);
                let (instance, _) = view.rendered_modal.clone().expect("modal rendered");
                let (card, scrim) = ChatView::modal_spring_keys(cx, instance);
                (instance, card, scrim)
            });

            let mut opening_frames = 0;
            while app.global::<motion::MotionSystem>().driver_active(window_id)
                && opening_frames < 60
            {
                advance_motion(app, window_id, 1);
                opening_frames += 1;
            }
            assert!(
                opening_frames <= 28,
                "modal entrance took {opening_frames} frames"
            );
            assert_eq!(motion::MotionSystem::value(app, card), 1.0);
            assert_eq!(motion::MotionSystem::value(app, scrim), 1.0);

            view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::None;
                view.sync_modal_motion(window, cx);
                assert_eq!(view.outgoing_modals, vec![(instance, ActiveModal::About)]);
            });

            let mut closing_frames = 0;
            while app.global::<motion::MotionSystem>().driver_active(window_id)
                && closing_frames < 60
            {
                advance_motion(app, window_id, 1);
                closing_frames += 1;
            }
            assert!(
                closing_frames <= 28,
                "modal exit took {closing_frames} frames"
            );
            view.update(app, |view, cx| {
                view.sync_modal_motion(window, cx);
                assert!(view.outgoing_modals.is_empty());
            });
        });
    }

    #[gpui::test]
    fn modal_state_updates_keep_the_entrance_instance(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let (instance, card) = view.update(app, |view, cx| {
                view.shell.open_command_palette();
                view.sync_modal_motion(window, cx);
                let (instance, _) = view.rendered_modal.clone().expect("palette rendered");
                let (card, _) = ChatView::modal_spring_keys(cx, instance);
                (instance, card)
            });
            advance_motion(app, window_id, 4);
            let before_edit = motion::MotionSystem::value(app, card);

            view.update(app, |view, cx| {
                if let ActiveModal::Palette(palette) = &mut view.shell.active_modal {
                    palette.set_query("settings");
                }
                view.sync_modal_motion(window, cx);
                assert_eq!(
                    view.rendered_modal.as_ref().map(|(instance, _)| *instance),
                    Some(instance)
                );
                assert!(view.outgoing_modals.is_empty());
                assert_eq!(motion::MotionSystem::value(cx, card), before_edit);
            });
        });
    }

    #[gpui::test]
    fn queued_modal_promotion_gets_a_distinct_entrance(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let (first, first_card, first_modal) = view.update(app, |view, cx| {
                let first_modal = ToolApprovalModal::new("req_1", "bash", "cargo build", "R3");
                let second_modal = ToolApprovalModal::new("req_2", "bash", "cargo test", "R3");
                view.shell.open_approval(first_modal.clone());
                view.shell.open_approval(second_modal.clone());
                view.sync_modal_motion(window, cx);
                let (instance, _) = view
                    .rendered_modal
                    .clone()
                    .expect("first approval rendered");
                let (card, _) = ChatView::modal_spring_keys(cx, instance);
                (instance, card, first_modal)
            });
            advance_motion(app, window_id, 4);

            let (second, second_card) = view.update(app, |view, cx| {
                view.shell.dismiss_modal();
                view.sync_modal_motion(window, cx);
                let (instance, active) = view
                    .rendered_modal
                    .clone()
                    .expect("second approval promoted");
                match &active {
                    ActiveModal::Approval(modal) => assert_eq!(modal.request_id, "req_2"),
                    _ => panic!("expected the queued approval"),
                }
                let (card, _) = ChatView::modal_spring_keys(cx, instance);
                assert_eq!(
                    view.outgoing_modals,
                    vec![(first, ActiveModal::Approval(first_modal))]
                );
                assert_ne!(instance, first);
                (instance, card)
            });

            assert_ne!(second, first);
            assert_eq!(motion::MotionSystem::value_or(app, second_card, -1.0), 0.0);
            assert!(motion::MotionSystem::value(app, first_card) > 0.0);
            advance_motion(app, window_id, 1);
            assert!(motion::MotionSystem::value(app, second_card) > 0.0);
        });
    }

    #[gpui::test]
    fn reduced_motion_snaps_card_and_fades_scrim(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let (instance, card, scrim) = view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::About;
                view.sync_modal_motion(window, cx);
                let (instance, _) = view.rendered_modal.clone().expect("modal rendered");
                let (card, scrim) = ChatView::modal_spring_keys(cx, instance);
                assert_eq!(motion::MotionSystem::value(cx, card), 1.0);
                assert_eq!(motion::MotionSystem::value(cx, scrim), 0.0);
                (instance, card, scrim)
            });
            assert!(app
                .global::<motion::MotionSystem>()
                .driver_active(window_id));

            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.shell.active_modal = ActiveModal::None;
                view.sync_modal_motion(window, cx);
                assert_eq!(motion::MotionSystem::value(cx, card), 0.0);
                assert!(motion::MotionSystem::value(cx, scrim) > 0.0);
                assert!(!motion::MotionSystem::is_settled(cx, scrim));
                assert_eq!(view.outgoing_modals, vec![(instance, ActiveModal::About)]);
            });
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_modal_motion(window, cx);
                assert!(view.outgoing_modals.is_empty());
            });
        });
    }

    #[gpui::test]
    fn attachment_exit_reverses_without_resetting_the_chip(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let reveal = view.update(app, |view, cx| {
                view.stage_attachment("/tmp/an3.txt".to_string(), window, cx);
                view.attachment_reveal(cx, "/tmp/an3.txt")
            });
            advance_motion(app, window_id, 4);
            let entering = reveal.values(app);
            assert!(entering.spatial > 0.0 && entering.spatial < 1.0);

            view.update(app, |view, cx| {
                view.remove_attachment("/tmp/an3.txt", window, cx);
                assert!(view.attachments.is_empty());
                assert_eq!(view.outgoing_attachments, vec!["/tmp/an3.txt"]);
                assert_eq!(reveal.values(cx), entering);
            });
            advance_motion(app, window_id, 16);
            let exiting = reveal.values(app);
            assert!(exiting.opacity < entering.opacity);

            view.update(app, |view, cx| {
                view.stage_attachment("/tmp/an3.txt".to_string(), window, cx);
                assert_eq!(view.attachments, vec!["/tmp/an3.txt"]);
                assert!(view.outgoing_attachments.is_empty());
                assert_eq!(reveal.values(cx), exiting);
            });
            advance_motion(app, window_id, 600);
            assert_eq!(reveal.values(app).spatial, 1.0);
            assert_eq!(reveal.values(app).opacity, 1.0);

            view.update(app, |view, cx| {
                view.remove_attachment("/tmp/an3.txt", window, cx);
            });
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.prune_outgoing_attachments(cx);
                assert!(view.outgoing_attachments.is_empty());
                assert!(!motion::MotionSystem::has(cx, reveal.spatial));
                assert!(!motion::MotionSystem::has(cx, reveal.opacity));
            });
        });
    }

    #[gpui::test]
    fn attachment_chips_render_once_when_staging_overlaps_an_exit(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.stage_attachment("/tmp/dup.txt".to_string(), window, cx);
            });
            view.update(app, |view, cx| {
                view.remove_attachment("/tmp/dup.txt", window, cx);
            });
            // Fork/edit-restore assigns `attachments` wholesale while the
            // exit animation is still running; the duplicate must not render
            // twice under one element id.
            view.update(app, |view, cx| {
                view.attachments = vec!["/tmp/dup.txt".to_string()];
                cx.notify();
            });
        });
        vc.run_until_parked();
        let selector: &'static str = Box::leak(
            format!(
                "attach_chip_{}",
                motion::slot("attachment_reveal:/tmp/dup.txt")
            )
            .into_boxed_str(),
        );
        assert!(
            vc.debug_bounds(selector).is_some(),
            "re-staged chip must render exactly once: {selector}"
        );
    }

    #[gpui::test]
    fn approval_retarget_samples_the_current_color(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let key = view.update(app, |view, cx| {
                view.shell.feed.add_approval_card(ApprovalCard::new(
                    "approval_an3",
                    "bash",
                    "cargo test",
                    "R2",
                ));
                view.sync_approval_motion(window, cx);
                assert_eq!(
                    motion::MotionSystem::value(cx, view.approval_spring(cx, "approval_an3")),
                    1.0
                );
                view.approval_spring(cx, "approval_an3")
            });
            advance_motion(app, window_id, 4);

            view.update(app, |view, cx| {
                view.shell
                    .feed
                    .update_approval_state("approval_an3", ApprovalCardState::Approved);
                view.sync_approval_motion(window, cx);
                assert_eq!(motion::MotionSystem::value(cx, key), 0.0);
            });
            advance_motion(app, window_id, 4);
            let (progress, color) = view.update(app, |view, cx| {
                let progress = motion::MotionSystem::value(cx, key);
                assert!(progress > 0.0 && progress < 1.0);
                let visual = view.approval_visuals["approval_an3"];
                let color = visual.color(HermesTheme::get(cx), progress);
                view.shell
                    .feed
                    .update_approval_state("approval_an3", ApprovalCardState::Denied);
                view.sync_approval_motion(window, cx);
                let next = view.approval_visuals["approval_an3"];
                assert_eq!(next.from_state, ApprovalCardState::Approved);
                assert_eq!(next.state, ApprovalCardState::Denied);
                assert_eq!(next.from_color, color);
                assert_eq!(motion::MotionSystem::value(cx, key), 0.0);
                (progress, color)
            });
            assert!(progress > 0.0 && progress < 1.0);
            assert_ne!(color, HermesTheme::get(app).warning_amber().into());

            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                assert_eq!(motion::MotionSystem::value(cx, key), 1.0);
                view.shell.feed.clear();
                view.sync_approval_motion(window, cx);
                assert!(view.approval_visuals.is_empty());
                assert!(!motion::MotionSystem::has(cx, key));
            });
        });
    }

    #[gpui::test]
    fn feed_disclosures_retarget_during_rapid_toggles(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            let window_id = window.window_handle().window_id();
            let (reasoning, input, output) = view.update(app, |view, cx| {
                view.shell.feed.messages.push(Rc::new(MessageItem::Assistant(
                    AssistantMessageView::new("assistant_an3", "Answer")
                        .with_work_expanded(true)
                        .with_reasoning(ThinkingDisclosure::new("Thinking"))
                        .with_tool_call(
                            ToolCallCard::new("call_an3", "bash", "{}")
                                .with_details_expanded(true)
                                .with_output("ok"),
                        ),
                )));
                let theme = HermesTheme::get(cx).clone();
                let owner = cx.entity().entity_id();
                if let MessageItem::Assistant(assistant) = view.shell.feed.messages[0].as_ref() {
                    let _ = assistant
                        .render_with_action_bar_motion(&theme, None, None, window, cx, owner);
                }
                (
                    motion::RevealMotion::for_identity(owner, "work_step_reveal", "assistant_an3:0"),
                    motion::RevealMotion::for_identity(owner, "tool_reveal", "call_an3:input"),
                    motion::RevealMotion::for_identity(owner, "tool_reveal", "call_an3:output"),
                )
            });
            assert_eq!(output.values(app).spatial, 1.0);

            view.update(app, |view, cx| {
                view.toggle_work_step("assistant_an3", 0, window, cx);
                view.toggle_tool_input("assistant_an3", "call_an3", window, cx);
                view.toggle_tool_output("assistant_an3", "call_an3", window, cx);
            });
            advance_motion(app, window_id, 4);
            let entering = reasoning.values(app);
            assert!(entering.spatial > 0.0 && entering.spatial < 1.0);
            assert!(output.values(app).spatial > 0.0 && output.values(app).spatial < 1.0);

            view.update(app, |view, cx| {
                view.toggle_work_step("assistant_an3", 0, window, cx);
                view.toggle_tool_input("assistant_an3", "call_an3", window, cx);
                view.toggle_tool_output("assistant_an3", "call_an3", window, cx);
                assert_eq!(reasoning.values(cx), entering);
                assert_eq!(input.values(cx).spatial, entering.spatial);
                assert!(output.values(cx).spatial < 1.0);
                view.toggle_work_step("assistant_an3", 0, window, cx);
                view.toggle_tool_input("assistant_an3", "call_an3", window, cx);
                assert_eq!(reasoning.values(cx), entering);
                assert_eq!(input.values(cx).spatial, entering.spatial);
            });
            advance_motion(app, window_id, 600);
            assert_eq!(reasoning.values(app).spatial, 1.0);
            assert_eq!(input.values(app).spatial, 1.0);
            assert_eq!(output.values(app).spatial, 1.0);
        });
    }

    #[gpui::test]
    fn composer_controls_have_independent_hover_and_press_springs(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.run_until_parked();
        let bounds = vc
            .debug_bounds("composer_send")
            .expect("rendered send control");
        let owner = view.entity_id();
        let send = motion::ControlMotion::for_identity(owner, "composer_control", "send");
        let attach = motion::ControlMotion::for_identity(owner, "composer_control", "attach");

        vc.simulate_mouse_move(bounds.center(), None, Modifiers::none());
        advance_visual_motion(vc, &view, 4);
        assert!(vc.read(|app| send.values(app).hover) > 0.0);
        assert_eq!(vc.read(|app| attach.values(app).hover), 0.0);

        vc.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::none());
        advance_visual_motion(vc, &view, 2);
        assert!(vc.read(|app| send.values(app).press) > 0.0);
        assert_eq!(vc.read(|app| attach.values(app).press), 0.0);

        vc.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::none());
        advance_visual_motion(vc, &view, 600);
        assert_eq!(vc.read(|app| send.values(app).press), 0.0);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    #[gpui::test]
    fn sidebar_width_retargets_without_a_layout_jump(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                cx.notify();
            });
        });
        vc.run_until_parked();
        let initial = vc
            .debug_bounds("animated_sidebar")
            .expect("expanded sidebar rendered");
        assert_eq!(initial.size.width, px(SIDEBAR_WIDTH));

        let (width, opacity) =
            vc.update(|_, app| view.update(app, |view, cx| view.sidebar_motion_keys(cx)));
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.shell.toggle_sidebar();
                cx.notify();
            });
        });
        advance_visual_motion(vc, &view, 4);
        let collapsing = vc
            .debug_bounds("animated_sidebar")
            .expect("collapsing sidebar stays mounted");
        assert!(collapsing.size.width > px(0.0));
        assert!(collapsing.size.width < initial.size.width);
        let before_retarget = vc.read(|app| motion::MotionSystem::value(app, width));

        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.shell.toggle_sidebar();
                assert_eq!(motion::MotionSystem::value(cx, width), before_retarget);
                cx.notify();
            });
        });
        advance_visual_motion(vc, &view, 600);
        let expanded = vc
            .debug_bounds("animated_sidebar")
            .expect("reopened sidebar rendered");
        assert_eq!(expanded.size.width, initial.size.width);
        assert_eq!(vc.read(|app| motion::MotionSystem::value(app, width)), 1.0);
        assert_eq!(
            vc.read(|app| motion::MotionSystem::value(app, opacity)),
            1.0
        );
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    #[gpui::test]
    fn rapid_session_swaps_reuse_the_two_crossfade_layers(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                view.shell.feed.add_user_message("From A");
                for id in ["a", "b", "c"] {
                    view.shell
                        .sidebar
                        .add_session(SessionItem::new(id, format!("Chat {id}")));
                }
                view.shell.select_session("a".to_string());
                let mut feed_b = MessageFeed::new();
                feed_b.add_user_message("From B");
                let mut feed_c = MessageFeed::new();
                feed_c.add_user_message("From C");
                view.sessions.put(
                    "b".to_string(),
                    SessionState {
                        feed: feed_b,
                        draft: String::new(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: String::new(),
                        current_provider: String::new(),
                        mode: SessionMode::Agent,
                        planning: PlanningState::default(),
                    },
                );
                view.sessions.put(
                    "c".to_string(),
                    SessionState {
                        feed: feed_c,
                        draft: String::new(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: String::new(),
                        current_provider: String::new(),
                        mode: SessionMode::Agent,
                        planning: PlanningState::default(),
                    },
                );
                view.sync_session_transition(window, cx);
                cx.notify();
            });
        });
        vc.run_until_parked();

        vc.update(|_, app| {
            view.update(app, |view, cx| view.switch_session("b".to_string(), cx));
        });
        advance_visual_motion(vc, &view, 4);
        let (first_incoming, first_outgoing, incoming_value, outgoing_value) = vc.read(|app| {
            let view = view.read(app);
            (
                view.session_incoming_motion.expect("incoming layer"),
                view.session_outgoing_motion.expect("outgoing layer"),
                view.session_incoming_motion
                    .expect("incoming layer")
                    .values(app)
                    .spatial,
                view.session_outgoing_motion
                    .expect("outgoing layer")
                    .values(app)
                    .spatial,
            )
        });
        assert!(incoming_value > 0.0 && incoming_value < 1.0);
        assert!(outgoing_value > 0.0 && outgoing_value < 1.0);

        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.switch_session("c".to_string(), cx);
                view.sync_session_transition(window, cx);
                assert_eq!(
                    view.session_outgoing_motion
                        .expect("outgoing layer")
                        .spatial,
                    first_incoming.spatial
                );
                assert_eq!(
                    view.session_incoming_motion
                        .expect("incoming layer")
                        .spatial,
                    first_outgoing.spatial
                );
                assert_eq!(
                    motion::MotionSystem::value(cx, first_incoming.spatial),
                    incoming_value
                );
                assert_eq!(
                    motion::MotionSystem::value(cx, first_outgoing.spatial),
                    outgoing_value
                );
                let outgoing = view.outgoing_session_feed.as_ref().expect("outgoing feed");
                assert!(matches!(
                    outgoing.messages.first().map(|m| &**m),
                    Some(MessageItem::User(card)) if card.content == "From B"
                ));
            });
        });
        advance_visual_motion(vc, &view, 600);
        assert!(vc.read(|app| view.read(app).outgoing_session_feed.is_none()));
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    fn update_plan() -> CloudUpdatePlan {
        CloudUpdatePlan {
            apply_allowed: Some(true),
            reason: None,
            mandatory_upgrade_required: Some(false),
            channel: None,
            updates: Some(vec![hex_protocol::models::CloudUpdateItem {
                component: "hex-desktop".to_string(),
                installed_version: Some("1.0.0".to_string()),
                target_version: Some("1.1.0".to_string()),
                mandatory: Some(false),
                release_notes: None,
                rollback_to: None,
            }]),
            rollbacks: None,
            compatibility_issues: None,
        }
    }

    #[gpui::test]
    fn visual_notification_preferences_gate_badges_and_optional_banners(
        cx: &mut TestAppContext,
    ) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, _| {
                view.cloud_update = Some(update_plan());
                view.shell.modal_queue.push_back(ActiveModal::Approval(
                    ToolApprovalModal::new("req_1", "bash", "cargo test", "R3"),
                ));
                assert_eq!(view.pending_approval_count(), 1);
                assert_eq!(view.notification_count(), 2);
                assert_eq!(view.update_banner_line().unwrap().1, false);

                view.preferences.approval_badges = false;
                assert_eq!(view.pending_approval_count(), 1);
                assert_eq!(view.notification_count(), 1);
                view.sync_dock_badge();
                assert_eq!(
                    view.dock_badge_count, 0,
                    "Dock badge must honor the approval-badge preference"
                );

                view.preferences.update_badges = true;
                view.preferences.update_banners = false;
                assert_eq!(view.notification_count(), 1);
                assert!(view.update_banner_line().is_none());

                view.preferences.update_badges = false;
                assert_eq!(view.notification_count(), 0);
                assert!(view.update_banner_line().is_none());

                view.cloud_update.as_mut().unwrap().mandatory_upgrade_required = Some(true);
                assert_eq!(view.update_banner_line().unwrap().1, true);

                view.cloud_update.as_mut().unwrap().apply_allowed = Some(false);
                assert_eq!(view.update_banner_line().unwrap().1, true);

                view.preferences.approval_badges = true;
                view.sync_dock_badge();
                assert_eq!(view.dock_badge_count, 1);
            });
        });
    }

    #[gpui::test]
    fn dismissed_update_banner_returns_when_the_version_changes(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, _| {
                view.cloud_update = Some(update_plan());
                assert!(view.banner_visible_line().is_some());

                view.update_banner_dismissed =
                    Some(view.update_banner_line().unwrap().0);
                assert!(view.banner_visible_line().is_none());

                view.cloud_update.as_mut().unwrap().mandatory_upgrade_required = Some(true);
                assert!(
                    view.banner_visible_line().is_some(),
                    "mandatory updates ignore dismissal"
                );

                view.cloud_update.as_mut().unwrap().mandatory_upgrade_required = Some(false);
                let mut next = update_plan();
                next.updates.as_mut().unwrap()[0].target_version = Some("1.2.0".to_string());
                view.cloud_update = Some(next);
                assert!(
                    view.banner_visible_line().is_some(),
                    "a new version line re-shows the banner"
                );
            });
        });
    }

    #[gpui::test]
    fn update_banner_bounces_then_exits_from_its_live_state(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        let (banner_spatial, banner_opacity) = vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.cloud_update = Some(update_plan());
                view.sync_update_banner_motion(window, cx);
                let (banner_spatial, banner_opacity) = view.update_banner_keys(cx);
                assert_eq!(motion::MotionSystem::value(cx, banner_spatial), 0.0);
                assert_eq!(motion::MotionSystem::value(cx, banner_opacity), 0.0);
                (banner_spatial, banner_opacity)
            })
        });

        let mut banner_peak: f32 = 0.0;
        vc.update(|_, app| {
            for _ in 0..600 {
                app.global_mut::<motion::MotionSystem>()
                    .tick(window_id, Duration::from_millis(16));
                banner_peak = banner_peak.max(motion::MotionSystem::value(app, banner_spatial));
            }
        });
        assert!(banner_peak > 1.0 && banner_peak < 1.5);

        let banner_before_exit = vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.update_banner_visual = None;
                view.sync_update_banner_motion(window, cx);
                assert_eq!(motion::MotionSystem::value(cx, banner_spatial), 0.0);
                for _ in 0..4 {
                    cx.global_mut::<motion::MotionSystem>()
                        .tick(window_id, Duration::from_millis(16));
                }
                let banner_before_exit = motion::MotionSystem::value(cx, banner_spatial);

                view.cloud_update = None;
                view.sync_update_banner_motion(window, cx);
                let banner_during_exit = motion::MotionSystem::value(cx, banner_spatial);
                assert!(banner_during_exit > 0.0 && banner_during_exit < 1.5);
                assert!(view.update_banner_visual.is_some());
                banner_before_exit
            })
        });
        assert!(banner_before_exit > 0.0 && banner_before_exit < 1.5);

        vc.update(|window, app| {
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_update_banner_motion(window, cx);
                assert_eq!(view.update_banner_visual, None);
                assert!(!motion::MotionSystem::has(cx, banner_spatial));
                assert!(!motion::MotionSystem::has(cx, banner_opacity));
            });
        });
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    #[gpui::test]
    fn reduced_shell_motion_snaps_space_and_fades_opacity(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        let (sidebar_width, sidebar_opacity, banner_spatial, banner_opacity) =
            vc.update(|window, app| {
                view.update(app, |view, cx| {
                    view.sync_sidebar_motion(window, cx);
                    let (sidebar_width, sidebar_opacity) = view.sidebar_motion_keys(cx);
                    view.shell.toggle_sidebar();
                    view.sync_sidebar_motion(window, cx);
                    assert_eq!(motion::MotionSystem::value(cx, sidebar_width), 0.0);
                    assert!(motion::MotionSystem::value(cx, sidebar_opacity) > 0.0);

                    view.cloud_update = Some(update_plan());
                    view.sync_update_banner_motion(window, cx);
                    let (banner_spatial, banner_opacity) = view.update_banner_keys(cx);
                    assert_eq!(motion::MotionSystem::value(cx, banner_spatial), 1.0);
                    assert_eq!(motion::MotionSystem::value(cx, banner_opacity), 0.0);
                    (
                        sidebar_width,
                        sidebar_opacity,
                        banner_spatial,
                        banner_opacity,
                    )
                })
            });
        assert!(vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));

        vc.update(|_, app| advance_motion(app, window_id, 600));
        assert_eq!(
            vc.read(|app| motion::MotionSystem::value(app, banner_opacity)),
            1.0
        );
        assert_eq!(
            vc.read(|app| motion::MotionSystem::value(app, sidebar_opacity)),
            0.0
        );
        assert_eq!(
            vc.read(|app| motion::MotionSystem::value(app, sidebar_width)),
            0.0
        );
        assert_eq!(
            vc.read(|app| motion::MotionSystem::value(app, banner_spatial)),
            1.0
        );
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    #[gpui::test]
    fn startup_connection_popup_bounces_then_exits_and_never_retriggers_on_turns(
        cx: &mut TestAppContext,
    ) {
        let (view, vc) = modal_test_view(cx, false);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        let (popup_spatial, popup_opacity) = vc.update(|window, app| {
            view.update(app, |view, cx| {
                // Initially disconnected: popup must stay hidden.
                view.maybe_trigger_startup_connected_popup(cx);
                view.sync_connection_popup_motion(window, cx);
                assert!(!view.connection_popup_visible);
                assert!(!view.connection_popup_mounted);
                assert!(!view.connection_popup_shown_once);

                // First transition to Connected triggers the startup popup even if provider is "custom".
                view.shell.sidebar.provider_status.provider_name = "custom".to_string();
                view.shell.sidebar.provider_status.state = ProviderState::Connected;
                view.maybe_trigger_startup_connected_popup(cx);
                assert!(view.connection_popup_visible);
                assert!(view.connection_popup_shown_once);

                view.sync_connection_popup_motion(window, cx);
                assert!(view.connection_popup_mounted);
                let (spatial, opacity) = view.connection_popup_keys(cx);
                assert_eq!(motion::MotionSystem::value(cx, spatial), 0.0);
                assert_eq!(motion::MotionSystem::value(cx, opacity), 0.0);
                (spatial, opacity)
            })
        });

        let mut popup_peak: f32 = 0.0;
        vc.update(|_, app| {
            for _ in 0..600 {
                app.global_mut::<motion::MotionSystem>()
                    .tick(window_id, Duration::from_millis(16));
                popup_peak = popup_peak.max(motion::MotionSystem::value(app, popup_spatial));
            }
        });
        assert!(popup_peak > 1.0 && popup_peak < 1.5);

        vc.update(|window, app| {
            view.update(app, |view, cx| {
                // Dismiss and confirm exit animation keeps it mounted until settled.
                view.connection_popup_visible = false;
                view.sync_connection_popup_motion(window, cx);
                assert!(view.connection_popup_mounted);

                // Subsequent turn transitions (Generating -> Connected) must not re-trigger it.
                view.shell.sidebar.provider_status.state = ProviderState::Generating;
                view.maybe_trigger_startup_connected_popup(cx);
                view.shell.sidebar.provider_status.state = ProviderState::Connected;
                view.maybe_trigger_startup_connected_popup(cx);
                assert!(!view.connection_popup_visible);
            });
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_connection_popup_motion(window, cx);
                assert!(!view.connection_popup_mounted);
                assert!(!motion::MotionSystem::has(cx, popup_spatial));
                assert!(!motion::MotionSystem::has(cx, popup_opacity));
            });
        });
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    #[gpui::test]
    fn startup_connection_popup_reduced_motion_snaps_spatial_and_fades_opacity(
        cx: &mut TestAppContext,
    ) {
        let (view, vc) = modal_test_view(cx, true);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        let (popup_spatial, popup_opacity) = vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.shell.sidebar.provider_status.state = ProviderState::Connected;
                view.maybe_trigger_startup_connected_popup(cx);
                view.sync_connection_popup_motion(window, cx);
                let (spatial, opacity) = view.connection_popup_keys(cx);
                assert_eq!(motion::MotionSystem::value(cx, spatial), 1.0);
                assert_eq!(motion::MotionSystem::value(cx, opacity), 0.0);
                (spatial, opacity)
            })
        });
        assert!(vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));

        vc.update(|window, app| {
            advance_motion(app, window_id, 600);
            assert_eq!(motion::MotionSystem::value(app, popup_opacity), 1.0);
            view.update(app, |view, cx| {
                view.connection_popup_visible = false;
                view.sync_connection_popup_motion(window, cx);
                assert_eq!(motion::MotionSystem::value(cx, popup_spatial), 0.0);
                assert!(view.connection_popup_mounted);
            });
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_connection_popup_motion(window, cx);
                assert!(!view.connection_popup_mounted);
            });
        });
        assert!(!vc.read(|app| app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)));
    }

    #[gpui::test]
    fn planning_controls_cycle_and_route_without_persisting(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                assert_eq!(view.session_mode, SessionMode::Agent);
                view.on_cycle_session_mode(&CycleSessionMode, window, cx);
                assert_eq!(view.session_mode, SessionMode::Code);
                view.on_cycle_session_mode(&CycleSessionMode, window, cx);
                assert_eq!(view.session_mode, SessionMode::Plan);

                view.set_editor_content("/mode agent".to_string(), cx);
                assert!(view.route_slash_command("/mode agent", cx));
                assert_eq!(view.session_mode, SessionMode::Agent);
                assert!(view.content.is_empty());

                view.set_session_mode(SessionMode::Plan, cx);
                view.request_new_chat(cx);
                assert_eq!(view.session_mode, SessionMode::Agent);
            });
        });
    }

    #[gpui::test]
    fn tab_cycles_mode_and_smoothly_transitions_glow_color(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        let (blue, green, amber) = vc.update(|_, app| {
            let theme = HermesTheme::get(app);
            (theme.accent_blue(), theme.sage_fg(), theme.warning_amber())
        });

        vc.update(|window, app| {
            view.update(app, |view, cx| {
                let theme = HermesTheme::get(cx).clone();
                assert_eq!(view.session_mode, SessionMode::Agent);
                assert_eq!(view.current_mode_glow_accent(&theme, cx), blue);

                // Pressing Tab in Composer cycles Agent -> Code and starts a glow transition.
                view.focus_handle.focus(window);
                view.on_cycle_session_mode(&CycleSessionMode, window, cx);
                assert_eq!(view.session_mode, SessionMode::Code);
                view.sync_mode_glow_motion(window, cx);
                let start = view.current_mode_glow_accent(&theme, cx);
                assert!((start.r - blue.r).abs() < 0.01 && (start.g - blue.g).abs() < 0.01 && (start.b - blue.b).abs() < 0.01);
            });

            // Mid-transition frame must interpolate between blue and green.
            for _ in 0..4 {
                app.global_mut::<motion::MotionSystem>()
                    .tick(window_id, Duration::from_millis(16));
            }
            view.update(app, |view, cx| {
                let theme = HermesTheme::get(cx).clone();
                let mid = view.current_mode_glow_accent(&theme, cx);
                assert_ne!(mid, blue);
                assert_ne!(mid, green);
            });

            // After settling, glow reaches Code green and cleans up the spring.
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_mode_glow_motion(window, cx);
                let theme = HermesTheme::get(cx).clone();
                assert_eq!(view.current_mode_glow_accent(&theme, cx), green);
                assert!(!motion::MotionSystem::has(cx, view.mode_glow_key(cx)));

                // Cycling to Plan transitions to Plan amber.
                view.on_cycle_session_mode(&CycleSessionMode, window, cx);
                assert_eq!(view.session_mode, SessionMode::Plan);
                view.sync_mode_glow_motion(window, cx);
            });

            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_mode_glow_motion(window, cx);
                let theme = HermesTheme::get(cx).clone();
                assert_eq!(view.current_mode_glow_accent(&theme, cx), amber);
            });
        });

        // Verify Tab is actually bound in Composer keybindings.
        vc.simulate_keystrokes("tab");
        vc.update(|_, app| {
            view.update(app, |view, _| {
                assert_eq!(view.session_mode, SessionMode::Agent);
            });
        });
    }

    #[gpui::test]
    fn mode_text_blur_sideswipe_animates_across_mode_cycles(cx: &mut TestAppContext) {
        let (view, mut vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                assert!(view.mode_text_transition(cx).is_none());
            });
        });
        assert!(vc.debug_bounds("composer_mode_transition").is_none());

        // Cycling Agent -> Code triggers the blur sideswipe transition.
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.focus_handle.focus(window);
                view.on_cycle_session_mode(&CycleSessionMode, window, cx);
                assert_eq!(view.session_mode, SessionMode::Code);
                view.sync_mode_text_motion(window, cx);
                let transition = view.mode_text_transition(cx).expect("transition started");
                assert_eq!(transition.0, SessionMode::Agent);
                assert_eq!(transition.1, SessionMode::Code);
                assert_eq!(transition.2, 0.0);
                assert!(!transition.3);
            });
        });

        advance_visual_motion(&mut vc, &view, 4);
        assert!(vc.debug_bounds("composer_mode_transition").is_some());
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                let (_, _, t, reduced) = view.mode_text_transition(cx).expect("mid-swipe transition");
                assert!(t > 0.0 && t < 1.0);
                let (out_dx, in_dx, blur, out_alpha, in_alpha) =
                    ChatView::mode_swipe_metrics(t, reduced);
                assert!(out_dx < 0.0 && in_dx > 0.0);
                assert!(blur > 0.1);
                assert!(out_alpha > 0.0 && in_alpha > 0.0);
            });
        });

        // Once settled, the spring clears and returns to the static label path.
        advance_visual_motion(&mut vc, &view, 60);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.sync_mode_text_motion(window, cx);
                assert!(view.mode_text_transition(cx).is_none());
                assert!(!motion::MotionSystem::has(cx, view.mode_text_key(cx)));
            });
        });

        // Cycling Agent -> Code under reduced motion zeroes swipe/blur while still crossfading.
        let (reduced_view, reduced_vc) = modal_test_view(cx, true);
        let reduced_win = reduced_vc.update(|window, _| window.window_handle().window_id());
        reduced_vc.update(|window, app| {
            reduced_view.update(app, |view, cx| {
                view.on_cycle_session_mode(&CycleSessionMode, window, cx);
                assert_eq!(view.session_mode, SessionMode::Code);
                view.sync_mode_text_motion(window, cx);
                let (from, to, t, reduced) =
                    view.mode_text_transition(cx).expect("reduced crossfade");
                assert_eq!(from, SessionMode::Agent);
                assert_eq!(to, SessionMode::Code);
                assert_eq!(t, 0.0);
                assert!(reduced);
                let (out_dx, in_dx, blur, out_alpha, in_alpha) =
                    ChatView::mode_swipe_metrics(0.5, reduced);
                assert_eq!(out_dx, 0.0);
                assert_eq!(in_dx, 0.0);
                assert_eq!(blur, 0.0);
                assert!(out_alpha > 0.0 && in_alpha > 0.0);
            });
            advance_motion(app, reduced_win, 60);
            reduced_view.update(app, |view, cx| {
                view.sync_mode_text_motion(window, cx);
                assert!(view.mode_text_transition(cx).is_none());
            });
        });
    }

    #[gpui::test]
    fn prompt_params_carry_the_live_session_mode(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, _| {
                view.session_mode = SessionMode::Plan;
                let params = view.prompt_params("ses_plan", "Inspect the parser", Vec::new());
                assert_eq!(params.mode, Some(SessionMode::Plan));
                assert_eq!(params.session_id, "ses_plan");
            });
        });
    }

    #[gpui::test]
    fn runtime_mode_notifications_update_active_and_cached_sessions(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                view.shell.select_session("ses_mode_active".to_string());
                view.sessions.put(
                    "ses_mode_cached".to_string(),
                    SessionState::default(),
                );

                view.route_event(
                    AcpEvent::ModeChanged {
                        session_id: "ses_mode_active".to_string(),
                        mode: SessionMode::Plan,
                    },
                    cx,
                );
                assert_eq!(view.session_mode, SessionMode::Plan);

                view.shell
                    .sidebar
                    .add_session(SessionItem::new("ses_mode_active", "Initial prompt..."));
                view.route_event(
                    AcpEvent::SessionTitleUpdated {
                        session_id: "ses_mode_active".to_string(),
                        title: "Plan Mode QA Guide".to_string(),
                    },
                    cx,
                );
                let updated_title = view
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .find(|s| s.id == "ses_mode_active")
                    .map(|s| s.title.as_str());
                assert_eq!(updated_title, Some("Plan Mode QA Guide"));

                view.route_event(
                    AcpEvent::ModeChanged {
                        session_id: "ses_mode_cached".to_string(),
                        mode: SessionMode::Code,
                    },
                    cx,
                );
                assert_eq!(view.session_mode, SessionMode::Plan);
                assert_eq!(
                    view.sessions.get(&"ses_mode_cached".to_string()).unwrap().mode,
                    SessionMode::Code
                );
            });
        });
    }

    #[gpui::test]
    fn home_plan_prompt_keeps_its_mode_when_the_session_is_adopted(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.show_home = true;
                view.session_mode = SessionMode::Plan;
                view.pending_home_prompt = Some("Inspect the parser".to_string());
                view.adopt_session(
                    SessionNewResponse {
                        session_id: "ses_home_plan".to_string(),
                        cwd: String::new(),
                        model: "test-model".to_string(),
                        mode: Some(SessionMode::Agent),
                        provider: None,
                        tools_count: None,
                        skills_count: None,
                        cow_backend: None,
                        splash_text: None,
                    },
                    true,
                    cx,
                );
                assert!(!view.show_home);
                assert_eq!(view.session_mode, SessionMode::Plan);
                assert!(view.pending_home_prompt.is_none());
            });
        });
    }

    #[gpui::test]
    fn early_planning_notifications_survive_session_adoption(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.route_event(
                    AcpEvent::TodosUpdated {
                        session_id: "ses_early".to_string(),
                        todos: vec![todo_item("todo_1", "Inspect parser")],
                    },
                    cx,
                );
                view.route_event(
                    AcpEvent::PlanArtifactReady {
                        session_id: "ses_early".to_string(),
                        plan: PlanArtifact {
                            path: ".hex/plans/parser.md".to_string(),
                            title: "Parser Plan".to_string(),
                            markdown: Some("# Parser Plan".to_string()),
                        },
                    },
                    cx,
                );
                view.route_event(
                    AcpEvent::ClarificationRequested(clarify_request("ses_early", "clarify_1")),
                    cx,
                );

                assert_eq!(view.planning, PlanningState::default());
                assert!(view.pending_planning.contains_key("ses_early"));
                view.adopt_planning_updates("ses_early");

                assert_eq!(view.planning.todos.len(), 1);
                assert_eq!(
                    view.planning.clarification.as_ref().unwrap().request.clarify_id,
                    "clarify_1"
                );
                assert!(view.shell.feed.messages.iter().any(|item| {
                    matches!(item.as_ref(), MessageItem::PlanArtifact(card) if card.plan.path == ".hex/plans/parser.md")
                }));
                assert!(!view.pending_planning.contains_key("ses_early"));
            });
        });
    }

    #[gpui::test]
    fn clarification_intercepts_prompt_and_closes_when_disconnected(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                view.shell.select_session("ses_clarify".to_string());
                view.running_turns.insert("ses_clarify".to_string());
                view.planning
                    .request_clarification(clarify_request("ses_clarify", "clarify_1"));
                view.content = "Use Tree-sitter".to_string();

                view.submit_text(view.content.clone(), cx);

                assert!(view.planning.clarification.is_none());
                assert_eq!(view.content, "Use Tree-sitter");
                assert!(!view
                    .shell
                    .feed
                    .messages
                    .iter()
                    .any(|item| { matches!(item.as_ref(), MessageItem::User(_)) }));
                assert!(view.shell.feed.messages.iter().any(|item| {
                    matches!(
                        item.as_ref(),
                        MessageItem::Clarify(card)
                            if matches!(card.outcome, ClarifyOutcome::Closed(_))
                    )
                }));
            });
        });
    }

    #[gpui::test]
    fn raw_planning_tools_stay_out_of_the_work_timeline(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                view.shell.select_session("ses_tools".to_string());
                for (call_id, tool_name) in [
                    ("call_todo", "todo"),
                    ("call_clarify", "clarify"),
                    ("call_plan", "write_plan"),
                ] {
                    view.route_event(
                        AcpEvent::ToolCall {
                            session_id: "ses_tools".to_string(),
                            call_id: call_id.to_string(),
                            tool_name: tool_name.to_string(),
                            arguments_json: "{}".to_string(),
                        },
                        cx,
                    );
                }
                let tool_names: Vec<&str> = view
                    .shell
                    .feed
                    .messages
                    .iter()
                    .filter_map(|item| match item.as_ref() {
                        MessageItem::Assistant(assistant) => Some(assistant.tool_calls.iter()),
                        _ => None,
                    })
                    .flatten()
                    .map(|call| call.tool_name.as_str())
                    .collect();
                assert_eq!(tool_names, vec!["write_plan"]);
            });
        });
    }

    #[gpui::test]
    fn failed_plan_implementation_preserves_inactive_session_mode(cx: &mut TestAppContext) {
        let workspace = tempfile::tempdir().unwrap();
        let plans = workspace.path().join(".hex/plans");
        std::fs::create_dir_all(&plans).unwrap();
        std::fs::write(plans.join("bridge.md"), "# Bridge\n").unwrap();
        cx.update(init_app);
        let (view, vc) = cx.add_window_view(|_, cx| {
            ChatView::new(
                AcpBridge::new(),
                app_runtime().handle().clone(),
                workspace.path().to_path_buf(),
                cx,
            )
        });
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.show_home = false;
                view.shell
                    .sidebar
                    .add_session(SessionItem::new("plan_session", "Plan"));
                view.shell
                    .sidebar
                    .add_session(SessionItem::new("other_session", "Other"));
                view.shell.select_session("plan_session".to_string());
                view.session_mode = SessionMode::Plan;
                view.sessions.put(
                    "other_session".to_string(),
                    SessionState::default(),
                );
                view.shell.feed.add_plan_artifact(PlanArtifactCard::new(PlanArtifact {
                    path: ".hex/plans/bridge.md".to_string(),
                    title: "Bridge".to_string(),
                    markdown: Some("# Bridge\n".to_string()),
                }));

                view.handle_plan_action(
                    ".hex/plans/bridge.md",
                    PlanAction::Implement,
                    window,
                    cx,
                );
                view.switch_session("other_session".to_string(), cx);
            });
        });
        vc.run_until_parked();
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                assert_eq!(
                    view.sessions.get(&"plan_session".to_string()).unwrap().mode,
                    SessionMode::Plan
                );
                view.switch_session("plan_session".to_string(), cx);
                assert_eq!(view.session_mode, SessionMode::Plan);
                assert!(!view.shell.feed.messages.iter().any(|item| {
                    matches!(item.as_ref(), MessageItem::User(_))
                }));
            });
        });
    }

    #[gpui::test]
    fn cached_session_switch_preserves_draft_attachments_model_and_mode(cx: &mut TestAppContext) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        cx.update(init_app);
        let (view, vc) = cx.add_window_view(|_, cx| {
            ChatView::new(
                AcpBridge::new(),
                rt.handle().clone(),
                std::env::temp_dir(),
                cx,
            )
        });
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.shell
                    .sidebar
                    .add_session(SessionItem::new("a", "Chat A"));
                view.shell
                    .sidebar
                    .add_session(SessionItem::new("b", "Chat B"));
                view.shell.select_session("a".to_string());
                view.content = "Draft A".to_string();
                view.attachments = vec!["a.txt".to_string()];
                view.model_id = Some("model-a".to_string());
                view.current_model = "model-a".to_string();
                view.current_provider = "Provider A".to_string();
                view.session_mode = SessionMode::Code;
                view.planning.todos = vec![todo_item("todo_a", "Draft A task")];
                view.planning
                    .request_clarification(clarify_request("a", "clarify_a"));
                let planning_a = view.planning.clone();
                let mut planning_b = PlanningState {
                    todos: vec![todo_item("todo_b", "Draft B task")],
                    ..PlanningState::default()
                };
                planning_b.request_clarification(clarify_request("b", "clarify_b"));
                view.sessions.put(
                    "b".to_string(),
                    SessionState {
                        feed: MessageFeed::new(),
                        draft: "Draft B".to_string(),
                        attachments: vec!["b.txt".to_string()],
                        model_id: Some("model-b".to_string()),
                        current_model: "model-b".to_string(),
                        current_provider: "Provider B".to_string(),
                        mode: SessionMode::Plan,
                        planning: planning_b.clone(),
                    },
                );

                view.switch_session("b".to_string(), cx);
                assert_eq!(view.content, "Draft B");
                assert_eq!(view.attachments, vec!["b.txt".to_string()]);
                assert_eq!(view.shell.composer.model_pill.model_name, "model-b");
                assert_eq!(view.shell.composer.model_pill.provider_name, "Provider B");
                assert_eq!(view.session_mode, SessionMode::Plan);
                assert_eq!(view.planning, planning_b);

                view.switch_session("a".to_string(), cx);
                assert_eq!(view.content, "Draft A");
                assert_eq!(view.attachments, vec!["a.txt".to_string()]);
                assert_eq!(view.shell.composer.model_pill.model_name, "model-a");
                assert_eq!(view.shell.composer.model_pill.provider_name, "Provider A");
                assert_eq!(view.session_mode, SessionMode::Code);
                assert_eq!(view.planning, planning_a);
            });
        });
    }

    #[gpui::test]
    fn inactive_session_cache_evicts_only_the_least_recently_used_feed(
        cx: &mut TestAppContext,
    ) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, _| {
                let state = |label: &str| SessionState {
                    feed: {
                        let mut feed = MessageFeed::new();
                        feed.add_user_message(label);
                        feed
                    },
                    draft: label.to_string(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: String::new(),
                    current_provider: String::new(),
                    mode: SessionMode::Agent,
                    planning: PlanningState::default(),
                };

                for index in 0..SESSION_CACHE_CAPACITY {
                    let id = format!("session-{index}");
                    view.sessions.put(id.clone(), state(&id));
                }
                // Touch the oldest entry so session-1 becomes the eviction candidate.
                assert!(view.sessions.get(&"session-0".to_string()).is_some());
                view.sessions
                    .put("session-new".to_string(), state("new"));

                assert_eq!(view.sessions.len(), SESSION_CACHE_CAPACITY);
                assert!(view.sessions.contains(&"session-0".to_string()));
                assert!(!view.sessions.contains(&"session-1".to_string()));
                assert!(view.sessions.contains(&"session-new".to_string()));
            });
        });
    }

    #[test]
    fn late_approval_notice_distinguishes_closed_from_unknown() {
        for status in ["expired", "canceled", "resolved"] {
            let notice = late_approval_notice(status, "appr_1");
            assert!(notice.contains(&format!("already {status}")), "{notice}");
            assert!(notice.contains("ignored"), "{notice}");
            assert!(!notice.contains("Retry"), "{notice}");
        }
        let unknown = late_approval_notice("acknowledged", "appr_1");
        assert!(unknown.contains("Retry or deny"), "{unknown}");
        assert!(!unknown.contains("ignored"), "{unknown}");
    }

    #[test]
    fn authoritative_final_replaces_nonempty_truncated_preview() {
        let mut feed = MessageFeed::new();
        let id = feed.start_assistant_streaming();
        feed.append_streaming_chunk("The quick brown f");
        feed.finish_streaming();

        apply_authoritative_final(
            &mut feed,
            Some(&id),
            "The quick brown fox jumps over the lazy dog.",
            "claude-3-7-sonnet",
        );

        assert_eq!(feed.len(), 1);
        match feed.messages[0].as_ref() {
            MessageItem::Assistant(a) => {
                assert_eq!(a.content, "The quick brown fox jumps over the lazy dog.");
                assert!(!a.is_streaming);
                assert_eq!(a.model_name, "claude-3-7-sonnet");
            }
            _ => panic!("expected assistant row"),
        }
    }

    #[test]
    fn authoritative_final_targets_only_its_turn_row() {
        let mut feed = MessageFeed::new();
        let older_id = feed.add_assistant_message("Earlier completed answer.");
        let current_id = feed.start_assistant_streaming();
        feed.append_streaming_chunk("partial");
        feed.finish_streaming();

        apply_authoritative_final(&mut feed, Some(&current_id), "Full current answer.", "m1");

        assert_eq!(feed.len(), 2);
        match feed.messages[0].as_ref() {
            MessageItem::Assistant(a) => {
                assert_eq!(a.id, older_id);
                assert_eq!(a.content, "Earlier completed answer.");
            }
            _ => panic!("expected assistant row"),
        }
        match feed.messages[1].as_ref() {
            MessageItem::Assistant(a) => {
                assert_eq!(a.id, current_id);
                assert_eq!(a.content, "Full current answer.");
                assert!(!a.is_streaming);
            }
            _ => panic!("expected assistant row"),
        }
    }

    #[test]
    fn authoritative_final_adds_row_when_preview_missing() {
        let mut feed = MessageFeed::new();
        feed.add_user_message("Question?");

        apply_authoritative_final(&mut feed, Some("missing_id"), "Recovered final.", "m1");

        assert_eq!(feed.len(), 2);
        match feed.messages[1].as_ref() {
            MessageItem::Assistant(a) => {
                assert_eq!(a.content, "Recovered final.");
                assert!(!a.is_streaming);
                assert_eq!(a.model_name, "m1");
            }
            _ => panic!("expected assistant row"),
        }
    }

    #[test]
    fn authoritative_final_without_id_appends_new_row() {
        let mut feed = MessageFeed::new();
        let orphan_id = feed.start_assistant_streaming();
        feed.append_streaming_chunk("orphan preview");
        feed.finish_streaming();

        apply_authoritative_final(&mut feed, None, "Final without correlation.", "m1");

        assert_eq!(feed.len(), 2);
        match feed.messages[0].as_ref() {
            MessageItem::Assistant(a) => {
                assert_eq!(a.id, orphan_id);
                assert_eq!(a.content, "orphan preview");
            }
            _ => panic!("expected assistant row"),
        }
        match feed.messages[1].as_ref() {
            MessageItem::Assistant(a) => {
                assert_eq!(a.content, "Final without correlation.");
                assert!(!a.is_streaming);
            }
            _ => panic!("expected assistant row"),
        }
    }

    #[test]
    fn empty_authoritative_final_is_noop() {
        let mut feed = MessageFeed::new();
        let id = feed.start_assistant_streaming();
        feed.append_streaming_chunk("preview");
        feed.finish_streaming();

        apply_authoritative_final(&mut feed, Some(&id), "", "m1");

        assert_eq!(feed.len(), 1);
        match feed.messages[0].as_ref() {
            MessageItem::Assistant(a) => assert_eq!(a.content, "preview"),
            _ => panic!("expected assistant row"),
        }
    }

    #[gpui::test]
    fn cached_catalog_opens_model_picker_immediately(cx: &mut gpui::TestAppContext) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        cx.update(init_app);
        let workspace = std::env::temp_dir();
        let (view, vc) = cx.add_window_view(|_window, cx| {
            ChatView::new(AcpBridge::new(), rt.handle().clone(), workspace.clone(), cx)
        });
        vc.update(|_, app| {
            view.update(app, |chat, cx| {
                chat.model_catalog = vec![ModelEntry::new("gpt-6-luna", "gpt-6-luna", "custom", false)];
                chat.model_id = Some("gpt-6-luna".into());
                chat.current_provider = "custom".into();
                chat.request_model_picker(cx);
                let ActiveModal::ModelPicker(picker) = &chat.shell.active_modal else {
                    panic!("expected ready model picker");
                };
                assert!(picker.is_ready(), "cached catalog must open ready without loading state");
                assert_eq!(picker.stage, ModelPickerStage::Models);
                assert_eq!(picker.models.len(), 1);

                // First effort click toggles off an already-open picker; next opens Effort stage first.
                chat.request_model_picker_effort(cx);
                assert!(matches!(chat.shell.active_modal, ActiveModal::None));
                chat.request_model_picker_effort(cx);
                let ActiveModal::ModelPicker(picker) = &chat.shell.active_modal else {
                    panic!("expected ready effort selector");
                };
                assert!(picker.is_ready());
                assert_eq!(picker.stage, ModelPickerStage::Effort);
            });
        });
    }

    #[gpui::test]
    fn composer_wraps_long_single_paragraph_prompt(cx: &mut gpui::TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        let prompt = "What can this repo do better than hermes agent or openclaw? Is this a viable alternative for people writing production software every day?";
        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.content = prompt.to_string();
                let end = chat.content.len();
                chat.selected_range = end..end;
                cx.notify();
            });
            window.refresh();
        });
        vc.run_until_parked();
        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                let layout = chat.last_layout.as_ref().expect("shaped layout");
                assert_eq!(layout.len(), 1);
                assert!(
                    !layout[0].wrap_boundaries.is_empty(),
                    "long prompt must soft-wrap instead of overflowing horizontally"
                );
                let bounds = chat.last_bounds.expect("composer bounds");
                assert!(
                    bounds.size.height > chat.last_line_height,
                    "wrapped composer must grow vertically"
                );
                let before = chat.cursor_offset();
                chat.move_vertically(true, cx);
                assert!(
                    chat.cursor_offset() < before,
                    "up arrow must navigate between wrapped visual lines"
                );
            });
            window.refresh();
        });
    }

    #[gpui::test]
    fn disclosure_toggle_preserves_scroll_offset(cx: &mut gpui::TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.show_home = false;
                chat.shell.active_session_id = Some("ses_scroll".to_string());
                chat.shell.feed.add_user_message("Question 1");
                let mut msg = AssistantMessageView::new(
                    "asst_scroll_1",
                    vec!["Paragraph line"; 30].join("\n\n"),
                );
                msg.reasoning = Some(ThinkingDisclosure::new(
                    vec!["Reasoning detail line"; 20].join("\n"),
                ));
                chat.shell.feed.messages.push(Rc::new(MessageItem::Assistant(msg)));
                chat.shell.feed.add_user_message("Question 2");
                chat.shell
                    .feed
                    .add_assistant_message(vec!["Follow up line"; 30].join("\n\n"));
                chat.shell.feed.mark_changed();
                cx.notify();
            });
            window.refresh();
        });
        vc.run_until_parked();

        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.feed_list.scroll_to(gpui::ListOffset {
                    item_ix: 1,
                    offset_in_item: px(36.0),
                });
                cx.notify();
            });
            window.refresh();
        });
        vc.run_until_parked();

        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.toggle_reasoning("asst_scroll_1", window, cx);
            });
            window.refresh();
        });
        vc.run_until_parked();

        vc.update(|_, app| {
            view.update(app, |chat, _| {
                let top = chat.feed_list.logical_scroll_top();
                assert_eq!(top.item_ix, 1, "disclosure toggle must not jump to bottom");
                assert!(
                    (top.offset_in_item - px(36.0)).abs() < px(1.0),
                    "expected static offset_in_item ~36px, got {:?}",
                    top.offset_in_item
                );
            });
        });
    }

    #[gpui::test]
    fn extension_presentation_refresh_removes_disabled_cards_and_themes(
        cx: &mut TestAppContext,
    ) {
        use hex_protocol::models::{ExtensionStructuredCard, ExtensionTheme};
        let (view, vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                let card = ExtensionStructuredCard {
                    extension_id: "com.example.demo".into(),
                    tool_name: "ext:com.example.demo:docs__read".into(),
                    title: "Documentation".into(),
                    fields: vec![],
                };
                view.shell.feed.add_tool_call(
                    ToolCallCard::new("call_docs", &card.tool_name, "{}")
                        .with_presentation(card.clone()),
                );
                let theme = ExtensionTheme {
                    extension_id: "com.example.demo".into(),
                    id: "demo".into(),
                    name: "Demo".into(),
                    description: String::new(),
                    colors: Default::default(),
                };
                view.apply_extension_presentation(
                    ExtensionPresentation {
                        themes: vec![theme],
                        structured_cards: vec![card],
                    },
                    cx,
                );
                view.applied_extension_theme =
                    Some(("com.example.demo".into(), "demo".into()));
                cx.set_global(view.configured_extension_theme());
                assert!(matches!(view.shell.feed.messages[0].as_ref(), MessageItem::Assistant(assistant)
                    if assistant.tool_calls[0].presentation.is_some()));

                view.apply_extension_presentation(ExtensionPresentation::default(), cx);
                assert!(view.applied_extension_theme.is_none());
                assert!(matches!(view.shell.feed.messages[0].as_ref(), MessageItem::Assistant(assistant)
                    if assistant.tool_calls[0].presentation.is_none()));
                assert_eq!(
                    HermesTheme::get(cx).accent_blue,
                    HermesTheme::default().accent_blue
                );
            });
        });
    }

    #[gpui::test]
    fn extensions_manager_renders_search_and_keyboard_navigation(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.open_extensions_modal(cx);
                let ActiveModal::Extensions(modal) = &mut view.shell.active_modal else {
                    panic!("expected extensions manager");
                };
                modal.apply_list(hex_protocol::models::ExtensionsListResponse {
                    extensions: vec![
                        extension_summary("database-tools", "Database Tools", "Database & Analytics"),
                        extension_summary("writing-tools", "Writing Tools", "Productivity"),
                    ],
                    revision: "sha256:extensions-test".to_string(),
                    presentation: Default::default(),
                });
                cx.notify();
            });
        });
        vc.run_until_parked();
        assert!(vc.debug_bounds("extensions_search").is_some());
        assert!(vc.debug_bounds("extensions_add").is_some());
        assert!(vc.debug_bounds("extensions_installed_toggle").is_some());

        vc.simulate_keystrokes("/");
        vc.simulate_input("database");
        vc.run_until_parked();
        vc.read(|app| {
            let view = view.read(app);
            let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            assert!(modal.searching);
            assert_eq!(modal.query, "database");
            assert_eq!(modal.filtered_extensions().len(), 1);
        });
        vc.simulate_keystrokes("enter");
        vc.simulate_keystrokes("tab");
        vc.run_until_parked();
        vc.read(|app| {
            let view = view.read(app);
            let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            assert!(!modal.searching);
            assert_eq!(modal.active_tab, crate::ui::modals::ExtensionsTab::Skills);
        });
    }

    #[gpui::test]
    fn extensions_candidate_requires_explicit_approval(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.open_extensions_modal(cx);
                let ActiveModal::Extensions(modal) = &mut view.shell.active_modal else {
                    panic!("expected extensions manager");
                };
                modal.apply_list(hex_protocol::models::ExtensionsListResponse {
                    extensions: vec![extension_summary("review-me", "Review Me", "Coding")],
                    revision: "sha256:extensions-review".to_string(),
                    presentation: Default::default(),
                });
                modal.show_installed = true;
                assert!(view.handle_modal_key("enter", cx));
                assert!(view.shell.active_modal.same_instance(&ActiveModal::Extensions(
                    ExtensionsModal::new(),
                )));
                view.execute_extension_interaction(
                    ExtensionsInteraction::Enable("review-me".to_string()),
                    cx,
                );
                let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                    panic!("expected extensions manager");
                };
                assert!(!modal.extensions[0].enabled);
                assert_eq!(modal.extensions[0].status, "candidate");
                assert!(modal.error.as_deref().is_some_and(|error| error.contains("offline")));

                view.execute_extension_interaction(
                    ExtensionsInteraction::ApproveAndEnable("review-me".to_string()),
                    cx,
                );
                let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                    panic!("expected extensions manager");
                };
                assert!(!modal.extensions[0].enabled);
            });
        });
    }

    #[gpui::test]
    fn extensions_credentials_never_enter_undo_or_ime_snapshots(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.open_extensions_modal(cx);
                let ActiveModal::Extensions(modal) = &mut view.shell.active_modal else {
                    panic!("expected extensions manager");
                };
                modal.handle_interaction(ExtensionsInteraction::BeginCredential {
                    extension_id: "review-me".to_string(),
                    key: "api_key".to_string(),
                });
                view.clear_modal_history();
                view.modal_insert_text("fixture-value", cx);
                view.replace_and_mark_text_in_range(
                    Some(std::ops::Range { start: 0, end: 1 }),
                    "x",
                    None,
                    window,
                    cx,
                );
                assert!(view.modal_ime_snapshot.is_none());
                assert!(view.modal_undo.is_empty());
                assert!(view.modal_redo.is_empty());
                assert!(!view.undo_modal());
                assert!(!view.redo_modal());
                assert!(view.modal_selected_text().is_none());
                assert!(view.handle_modal_key("cmd-c", cx));
                assert!(view.modal_selected_text().is_none());
                let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                    panic!("expected extensions manager");
                };
                assert!(modal.editing_credential());
                assert_eq!(modal.text_selection().expect("credential draft").0.len(), 13);
            });
        });
    }

    #[gpui::test]
    fn extensions_manager_waits_behind_unresolved_approvals(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.shell.open_approval(ToolApprovalModal::new(
                    "approval-extensions",
                    "bash",
                    "cargo test",
                    "R2",
                ));
                view.open_extensions_modal(cx);
                assert!(matches!(view.shell.active_modal, ActiveModal::Approval(_)));
                assert!(matches!(view.shell.modal_queue[0], ActiveModal::Extensions(_)));
                view.shell.dismiss_modal();
                assert!(matches!(view.shell.active_modal, ActiveModal::Extensions(_)));
                assert!(view.shell.modal_queue.is_empty());
            });
        });
    }

    #[test]
    fn extract_restored_plans_hydrates_confined_workspace_markdown() {
        let dir = std::env::temp_dir().join(format!("hex_restored_plan_{}", std::process::id()));
        let plans_dir = dir.join(".hex").join("plans");
        std::fs::create_dir_all(&plans_dir).unwrap();
        let plan_file = plans_dir.join("2026-11-29_qa.md");
        std::fs::write(&plan_file, "# Plan Mode QA\n\n## Steps\n- Check card\n").unwrap();

        let response = "Created [.hex/plans/2026-11-29_qa.md](.hex/plans/2026-11-29_qa.md) and ignored .hex/plans/../secret.md.";
        let restored = extract_restored_plans(dir.to_str().unwrap(), response);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].path, ".hex/plans/2026-11-29_qa.md");
        assert_eq!(restored[0].title, "Plan Mode QA");
        assert!(restored[0]
            .markdown
            .as_deref()
            .unwrap()
            .contains("## Steps"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn todo_stack_collapses_symmetrically_with_measured_height(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        let reveal = vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.show_home = false;
                chat.shell.active_session_id = Some("ses_todos".to_string());
                chat.planning.todos = vec![hex_protocol::models::TodoItem {
                    id: "t1".to_string(),
                    content: "Verify collapsible checklist".to_string(),
                    status: hex_protocol::models::TodoStatus::Completed,
                    parent: None,
                    updated_at: None,
                }];
                chat.sync_todo_stack_motion(window, cx);
                let reveal = motion::RevealMotion::for_identity(
                    cx.entity().entity_id(),
                    "todo_stack_reveal",
                    "composer_todos",
                );
                assert_eq!(reveal.values(cx).spatial, 1.0);
                motion::MotionSystem::set_measured_height(cx, reveal.spatial, 72.0);
                chat.todos_expanded = false;
                chat.sync_todo_stack_motion(window, cx);
                reveal
            })
        });

        for _ in 0..4 {
            vc.update(|_, app| {
                app.global_mut::<motion::MotionSystem>()
                    .tick(window_id, Duration::from_millis(16));
            });
        }
        vc.update(|_, app| {
            let values = reveal.values(app);
            assert!(values.spatial > 0.0 && values.spatial < 1.0);
            assert!(values.measured_height.is_some_and(|h| h > 0.0));
        });

        vc.update(|_, app| advance_motion(app, window_id, 600));
        vc.update(|_, app| {
            let values = reveal.values(app);
            assert_eq!(values.spatial, 0.0);
            assert!(!values.is_visible());
        });
    }

    #[gpui::test]
    fn todo_stack_defaults_collapsed_when_all_tasks_complete(cx: &mut TestAppContext) {
        let (view, mut vc) = modal_test_view(cx, false);
        vc.update(|_, app| {
            view.update(app, |chat, cx| {
                chat.show_home = false;
                chat.shell.active_session_id = Some("ses_done".to_string());
                chat.apply_todo_snapshot(
                    "ses_done",
                    vec![
                        TodoItem {
                            id: "t1".to_string(),
                            content: "Inspect workspace".to_string(),
                            status: hex_protocol::models::TodoStatus::Completed,
                            parent: None,
                            updated_at: None,
                        },
                        TodoItem {
                            id: "t2".to_string(),
                            content: "Write plan".to_string(),
                            status: hex_protocol::models::TodoStatus::InProgress,
                            parent: None,
                            updated_at: None,
                        },
                    ],
                );
                assert!(chat.todos_expanded);

                chat.apply_todo_snapshot(
                    "ses_done",
                    vec![
                        TodoItem {
                            id: "t1".to_string(),
                            content: "Inspect workspace".to_string(),
                            status: hex_protocol::models::TodoStatus::Completed,
                            parent: None,
                            updated_at: None,
                        },
                        TodoItem {
                            id: "t2".to_string(),
                            content: "Write plan".to_string(),
                            status: hex_protocol::models::TodoStatus::Completed,
                            parent: None,
                            updated_at: None,
                        },
                    ],
                );
                assert!(!chat.todos_expanded);
                cx.notify();
            });
        });
        advance_visual_motion(&mut vc, &view, 60);
        assert!(vc.debug_bounds("todo_stack_header").is_some());
        assert!(vc.debug_bounds("todo_stack_rows").is_none());

        // Clicking header expands completed tasks; duplicate complete updates keep user's choice.
        let header = vc.debug_bounds("todo_stack_header").unwrap().center();
        vc.simulate_click(header, Modifiers::none());
        vc.run_until_parked();
        advance_visual_motion(&mut vc, &view, 60);
        assert!(vc.debug_bounds("todo_stack_rows").is_some());

        vc.update(|_, app| {
            view.update(app, |chat, _| {
                chat.apply_todo_snapshot(
                    "ses_done",
                    vec![
                        TodoItem {
                            id: "t1".to_string(),
                            content: "Inspect workspace".to_string(),
                            status: hex_protocol::models::TodoStatus::Completed,
                            parent: None,
                            updated_at: None,
                        },
                        TodoItem {
                            id: "t2".to_string(),
                            content: "Write plan".to_string(),
                            status: hex_protocol::models::TodoStatus::Completed,
                            parent: None,
                            updated_at: None,
                        },
                    ],
                );
                assert!(chat.todos_expanded);
            });
        });
    }

    #[gpui::test]
    fn jump_to_latest_scrolls_smoothly_to_bottom(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, false);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.show_home = false;
                chat.shell.active_session_id = Some("ses_jump".to_string());
                for i in 0..8 {
                    chat.shell.feed.add_user_message(format!("Question {i}"));
                    chat.shell
                        .feed
                        .add_assistant_message(vec![format!("Answer {i} line"); 18].join("\n\n"));
                }
                chat.shell.feed.mark_changed();
                cx.notify();
            });
            window.refresh();
        });
        vc.run_until_parked();

        vc.update(|window, app| {
            view.update(app, |chat, cx| {
                chat.feed_list.scroll_to(gpui::ListOffset {
                    item_ix: 0,
                    offset_in_item: px(0.0),
                });
                cx.notify();
            });
            window.refresh();
        });
        vc.run_until_parked();

        let start_y = vc.update(|window, app| {
            view.update(app, |chat, cx| {
                let y0 = -f32::from(chat.feed_list.scroll_px_offset_for_scrollbar().y);
                chat.start_jump_to_latest(window, cx);
                assert!(chat.feed_scroll_anim.is_some());
                y0
            })
        });

        for _ in 0..4 {
            vc.update(|window, app| {
                app.global_mut::<motion::MotionSystem>()
                    .tick(window_id, Duration::from_millis(16));
                view.update(app, |chat, cx| {
                    chat.sync_feed_scroll_motion(cx);
                });
                window.refresh();
            });
        }
        let mid_y = vc.update(|_, app| {
            view.update(app, |chat, _| {
                assert!(chat.feed_scroll_anim.is_some());
                -f32::from(chat.feed_list.scroll_px_offset_for_scrollbar().y)
            })
        });
        assert!(mid_y > start_y, "expected smooth intermediate scroll down");

        vc.update(|window, app| {
            advance_motion(app, window_id, 600);
            view.update(app, |chat, cx| {
                chat.sync_feed_scroll_motion(cx);
                assert!(chat.feed_scroll_anim.is_none());
            });
            window.refresh();
        });
    }

    #[gpui::test]
    fn mention_accept_inserts_path_and_stages_attachment(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                view.mention_files =
                    vec!["src/chat.rs".to_string(), "docs/notes.md".to_string()];
                view.set_editor_content("see @ch".to_string(), cx);
                view.selected_range = view.content.len()..view.content.len();
                assert!(view.accept_mention(window, cx));
                assert_eq!(view.content, "see @src/chat.rs ");
                assert_eq!(view.attachments.len(), 1);
                assert!(view.attachments[0].ends_with("src/chat.rs"));
            });
        });
    }

    #[gpui::test]
    fn quote_selection_inserts_blockquote_into_composer(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|window, app| {
            let mut selection = crate::ui::TextSelectionGlobal::default();
            selection.begin_drag("sel_quote".to_string(), "one\ntwo".to_string(), 0);
            selection.set_range("sel_quote".to_string(), "one\ntwo".to_string(), 0..7);
            app.set_global(selection);
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                view.set_editor_content("Explain: ".to_string(), cx);
                view.on_quote_selection(&shortcuts::QuoteSelection, window, cx);
                assert!(view.content.starts_with("Explain: \n> one\n> two\n\n"), "{}", view.content);
            });
        });
    }

    #[gpui::test]
    fn quote_selection_without_a_selection_notices_the_user(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|window, app| {
            app.set_global(crate::ui::TextSelectionGlobal::default());
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                view.on_quote_selection(&shortcuts::QuoteSelection, window, cx);
                assert!(view.content.is_empty());
                assert!(view.shell.feed.messages.iter().any(|message| matches!(
                    message.as_ref(),
                    MessageItem::SystemNotice(notice) if notice.contains("Nothing is selected"),
                )));
            });
        });
    }

    #[gpui::test]
    fn running_turns_queue_prompts_and_drain_after_completion(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                view.show_home = false;
                view.shell.select_session("ses_queue".to_string());
                view.running_turns.insert("ses_queue".to_string());
                view.set_editor_content("second thought".to_string(), cx);
                view.submit_text("second thought".to_string(), cx);
                assert!(view.content.is_empty());
                assert_eq!(view.queued_prompts.get("ses_queue").unwrap().len(), 1);

                view.submit_text("/clear".to_string(), cx);
                assert_eq!(
                    view.queued_prompts.get("ses_queue").unwrap().len(),
                    1,
                    "slash commands keep their mid-turn no-op treatment"
                );

                view.running_turns.remove("ses_queue");
                view.drain_prompt_queue("ses_queue", cx);
                assert!(!view.queued_prompts.contains_key("ses_queue"));
                assert!(view.running_turns.contains("ses_queue"));
                assert!(view.shell.feed.messages.iter().any(|message| matches!(
                    message.as_ref(),
                    MessageItem::User(user) if user.content == "second thought"
                )));
            });
        });
    }

    #[gpui::test]
    fn chat_mode_retracts_home_dock_and_opening_chat_collapses_projects(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        let window_id = vc.update(|window, _| window.window_handle().window_id());
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                view.show_home = true;
                view.shell.sidebar.projects = vec![crate::ui::sidebar::SidebarProject {
                    id: "p1".into(),
                    name: "Hex-App".into(),
                    path: "/tmp/Hex-App".into(),
                    stack: "rust".into(),
                    is_cloud: false,
                }];
                assert_eq!(view.session_mode, SessionMode::Agent);
                view.sync_home_dock_retract_motion(window, cx);
                assert_eq!(view.home_dock_retract_state(cx), (1.0, true));

                view.toggle_chat_mode(cx);
                assert_eq!(view.session_mode, SessionMode::Chat);
                view.sync_home_dock_retract_motion(window, cx);
            });
            advance_motion(app, window_id, 600);
            view.update(app, |view, cx| {
                view.sync_home_dock_retract_motion(window, cx);
                let (retract, visible) = view.home_dock_retract_state(cx);
                assert!(retract < 0.02, "expected retracted dock, got {retract}");
                assert!(!visible);

                view.toggle_chat_mode(cx);
                assert_eq!(view.session_mode, SessionMode::Agent);

                view.shell
                    .sidebar
                    .add_session(SessionItem::new("ses_recent", "General question"));
                view.sessions.put(
                    "ses_recent".to_string(),
                    SessionState {
                        feed: MessageFeed::new(),
                        draft: String::new(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: String::new(),
                        current_provider: String::new(),
                        mode: SessionMode::Chat,
                        planning: PlanningState::default(),
                    },
                );
                view.switch_session("ses_recent".to_string(), cx);
                assert!(view.shell.sidebar.projects_collapsed);
                assert!(view.shell.sidebar.collapsed_projects.contains("/tmp/Hex-App"));
                assert_eq!(view.session_mode, SessionMode::Chat);
            });
        });
    }

    #[gpui::test]
    fn non_hex_events_surface_permissions_plans_modes_and_settle_disconnect(
        cx: &mut TestAppContext,
    ) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_window, app| {
            view.update(app, |view, cx| {
                let instance_id = hex_harness::HarnessInstanceId::new("claude-native");
                let instance = hex_harness::HarnessInstance::new(
                    instance_id.clone(),
                    hex_harness::HarnessKind::Claude,
                    "Claude Code",
                    hex_harness::LaunchSpec::binary("claude", vec![]),
                );
                view.harness
                    .install(std::sync::Arc::new(crate::harness::claude::ClaudeAdapter::new(
                        instance,
                    )));
                let sid = "ses_claude_1".to_string();
                view.harness.record_session_on(&instance_id, &sid, &sid, true);
                view.show_home = false;
                view.shell.active_session_id = Some(sid.clone());
                view.running_turns.insert(sid.clone());
                view.shell.feed.start_assistant_streaming();

                // 1. PermissionRequest opens an approval modal and feed card.
                view.route_event(
                    AcpEvent::PermissionRequest {
                        session_id: sid.clone(),
                        request_id: "perm_9".to_string(),
                        title: "Bash".to_string(),
                        detail: Some("cargo test".to_string()),
                        options: vec![hex_harness::PermissionOption {
                            option_id: "allow-once".to_string(),
                            name: "Allow once".to_string(),
                            kind: "allow_once".to_string(),
                        }],
                    },
                    cx,
                );
                assert!(matches!(
                    &view.shell.active_modal,
                    ActiveModal::Approval(modal) if modal.request_id == "perm_9"
                ));

                // 2. PlanEntries populates planning todos.
                view.route_event(
                    AcpEvent::PlanEntries {
                        session_id: sid.clone(),
                        entries: vec![hex_harness::PlanEntry {
                            content: "Verify patch".to_string(),
                            status: hex_harness::PlanEntryStatus::InProgress,
                            priority: None,
                        }],
                    },
                    cx,
                );
                assert_eq!(view.planning.todos.len(), 1);
                assert_eq!(view.planning.todos[0].content, "Verify patch");

                // 3. CurrentMode updates active session mode.
                view.route_event(
                    AcpEvent::CurrentMode {
                        session_id: sid.clone(),
                        mode_id: "plan".to_string(),
                    },
                    cx,
                );
                assert_eq!(view.session_mode, SessionMode::Plan);

                // 4. Non-HEX Disconnected settles running turn & approvals without HEX supervision.
                view.route_event(
                    AcpEvent::Disconnected {
                        kind: hex_harness::HarnessKind::Claude,
                        reason: "exited".to_string(),
                    },
                    cx,
                );
                assert!(!view.running_turns.contains(&sid));
                assert!(!view.shell.feed.is_streaming);
                assert!(!view.supervisor_active);
                assert!(matches!(view.shell.active_modal, ActiveModal::None));
            });
        });
    }

    #[gpui::test]
    fn sidebar_agent_pill_opens_agent_picker_and_switches_harness(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_window, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                assert_eq!(view.shell.sidebar.active_agent_name, "HEX Agent");
                assert_eq!(view.shell.sidebar.active_agent_id, "hex");

                let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
                let claude_inst = hex_harness::HarnessInstance::new(
                    claude_id,
                    hex_harness::HarnessKind::Claude,
                    "Claude Code",
                    hex_harness::LaunchSpec::binary("claude", vec![]),
                );
                view.harness
                    .install(std::sync::Arc::new(crate::harness::claude::ClaudeAdapter::new(
                        claude_inst,
                    )));

                view.open_agent_picker(cx);
                let ActiveModal::AgentPicker(modal) = &view.shell.active_modal else {
                    panic!("expected AgentPicker modal");
                };
                assert!(modal.rows.iter().any(|r| r.id == "hex" && r.active));

                view.execute_agent_picker_interaction(
                    AgentPickerInteraction::Select("claude-native".to_string()),
                    cx,
                );
                assert!(matches!(view.shell.active_modal, ActiveModal::None));
                assert_eq!(view.harness.active_id().as_str(), "claude-native");
                assert_eq!(view.shell.sidebar.active_agent_name, "Claude Code");
                assert!(matches!(
                    view.tabs.get(view.active_tab_index),
                    Some(BrowserTab::NewTab { harness_id, .. }) if harness_id == "claude-native"
                ));

                // Opening settings from the agent picker lands on Agent & Tools -> Agents.
                view.open_agent_picker(cx);
                view.execute_agent_picker_interaction(AgentPickerInteraction::OpenSettings, cx);
                let ActiveModal::Settings(settings) = &view.shell.active_modal else {
                    panic!("expected Settings modal");
                };
                assert_eq!(
                    settings.active_section,
                    crate::ui::modals::SettingsSection::Agents
                );
            });
        });
    }

    #[gpui::test]
    fn chrome_tabs_run_parallel_agents_track_unread_and_close_cleanly(cx: &mut TestAppContext) {
        let (view, vc) = modal_test_view(cx, true);
        vc.update(|_window, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                assert_eq!(view.tabs.len(), 1);
                assert!(matches!(view.tabs[0], BrowserTab::NewTab { .. }));

                let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
                let claude_inst = hex_harness::HarnessInstance::new(
                    claude_id.clone(),
                    hex_harness::HarnessKind::Claude,
                    "Claude Code",
                    hex_harness::LaunchSpec::binary("claude", vec![]),
                );
                view.harness
                    .install(std::sync::Arc::new(crate::harness::claude::ClaudeAdapter::new(
                        claude_inst,
                    )));

                view.shell
                    .sidebar
                    .add_session(SessionItem::new("ses_hex_tab", "Fix compiler error"));
                view.sessions.put(
                    "ses_hex_tab".to_string(),
                    SessionState {
                        feed: MessageFeed::new(),
                        draft: "hex draft".to_string(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: "gpt-5".to_string(),
                        current_provider: "openai".to_string(),
                        mode: SessionMode::Agent,
                        planning: PlanningState::default(),
                    },
                );

                view.shell
                    .sidebar
                    .add_session(SessionItem::new("ses_claude_tab", "Audit tests"));
                view.harness
                    .record_session_on(&claude_id, "ses_claude_tab", "ses_claude_tab", true);
                view.sessions.put(
                    "ses_claude_tab".to_string(),
                    SessionState {
                        feed: MessageFeed::new(),
                        draft: "claude draft".to_string(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: "claude-sonnet".to_string(),
                        current_provider: "agent".to_string(),
                        mode: SessionMode::Agent,
                        planning: PlanningState::default(),
                    },
                );

                // Tab 0 opens HEX session, then Tab 1 opens NewTab -> Claude session.
                view.switch_session("ses_hex_tab".to_string(), cx);
                assert_eq!(view.tabs.len(), 1);
                assert_eq!(view.active_tab_index, 0);

                view.open_new_tab(cx);
                assert_eq!(view.tabs.len(), 2);
                assert_eq!(view.active_tab_index, 1);
                assert!(view.show_home);
                assert!(view.tab_sessions.contains_key("ses_hex_tab"));

                view.switch_session("ses_claude_tab".to_string(), cx);
                assert_eq!(view.tabs.len(), 2);
                assert_eq!(view.active_tab_index, 1);

                // Both turns running simultaneously across tabs; switch to tab 0.
                view.running_turns.insert("ses_hex_tab".to_string());
                view.running_turns.insert("ses_claude_tab".to_string());
                view.select_tab(0, cx);
                assert_eq!(view.active_tab_index, 0);
                assert_eq!(view.shell.active_session_id.as_deref(), Some("ses_hex_tab"));
                assert!(view.tab_sessions.contains_key("ses_claude_tab"));

                // Background tab finishes -> marks unread dot until visited.
                view.finish_turn(
                    "ses_claude_tab",
                    Ok(Ok(SessionPromptResponse {
                        session_id: "ses_claude_tab".to_string(),
                        status: "completed".to_string(),
                        content: Vec::new(),
                        task_id: None,
                        response_chars: None,
                        turn_index: None,
                    })),
                    cx,
                );
                assert!(view.unread_tabs.contains("ses_claude_tab"));

                view.cycle_tab(1, cx);
                assert_eq!(view.active_tab_index, 1);
                assert!(!view.unread_tabs.contains("ses_claude_tab"));
                assert_eq!(view.composer_text(), "claude draft");

                // Closing tab 1 returns to tab 0; closing tab 0 leaves one NewTab.
                view.close_tab(1, cx);
                assert_eq!(view.tabs.len(), 1);
                assert_eq!(view.shell.active_session_id.as_deref(), Some("ses_hex_tab"));

                view.close_tab(0, cx);
                assert_eq!(view.tabs.len(), 1);
                assert!(matches!(view.tabs[0], BrowserTab::NewTab { .. }));
                assert!(view.show_home);
            });
        });
    }
}
